//! 100% Pure-Rust Zero-Dependency Dynamic HDR Metadata Parser:
//! - **HDR10+ (`SMPTE ST.2094-40`)**: Parses HEVC `PREFIX_SEI` (ITU-T T.35 `country=0xB5`,
//!   `provider=0x003C`, `oriented=0x0001`) for per-frame `maxscl` / `average_maxrgb` luminance.
//! - **Dolby Vision (`HEVC NALU 62 UNSPEC62`)**: Parses RBSP-unescaped RPU headers (Profile 5/7/8,
//!   `IPTPQc2` color space detection) & L1 dynamic trim metadata (`min_pq / avg_pq / max_pq`).
//! - **ARIB STD-B67 HLG ↔ SMPTE ST.2084 PQ** reference transfer functions.

#![allow(dead_code)]

const PQ_M1: f64 = 0.159_301_757_812_5;
const PQ_M2: f64 = 78.843_75;
const PQ_C1: f64 = 0.835_937_5;
const PQ_C2: f64 = 18.851_562_5;
const PQ_C3: f64 = 18.687_5;

/// Source of per-frame dynamic HDR metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DynamicHdrSource {
    Hdr10Plus,
    DolbyVisionRpu,
}

/// Per-frame dynamic HDR metadata ready for GPU tone-mapping / display signaling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicHdrFrameMeta {
    pub source: DynamicHdrSource,
    pub min_nits: f32,
    pub avg_nits: f32,
    pub max_nits: f32,
    pub is_iptpqc2: bool,
}

/// Converts normalized SMPTE ST.2084 PQ `[0.0..1.0]` to linear luminance in nits `[0..10000]`.
#[must_use]
pub fn pq_to_nits(pq: f64) -> f64 {
    let clamped = pq.clamp(0.0, 1.0);
    let p = clamped.powf(1.0 / PQ_M2);
    let num = (p - PQ_C1).max(0.0);
    let den = (PQ_C2 - PQ_C3 * p).max(1e-9);
    (num / den).powf(1.0 / PQ_M1) * 10_000.0
}

/// Converts linear luminance in nits `[0..10000]` to normalized SMPTE ST.2084 PQ `[0.0..1.0]`.
#[must_use]
pub fn nits_to_pq(nits: f64) -> f64 {
    let l = (nits / 10_000.0).clamp(0.0, 1.0);
    let y = l.powf(PQ_M1);
    ((PQ_C1 + PQ_C2 * y) / (1.0 + PQ_C3 * y)).powf(PQ_M2)
}

/// Reference ARIB STD-B67 HLG `[0..1]` -> BT.2020 Linear (1000 nits ref) -> ST.2084 PQ `[0..1]`.
#[must_use]
pub fn hlg_to_pq_rgb(rgb: [f64; 3]) -> [f64; 3] {
    const A: f64 = 0.178_832_77;
    const B: f64 = 0.284_668_92;
    const C: f64 = 0.559_910_73;
    let inv = |e: f64| -> f64 {
        let e = e.clamp(0.0, 1.0);
        if e <= 0.5 {
            (e * e) / 3.0
        } else {
            (((e - C) / A).exp() + B) / 12.0
        }
    };
    let s = [inv(rgb[0]), inv(rgb[1]), inv(rgb[2])];
    let ys = (0.2627 * s[0] + 0.6780 * s[1] + 0.0593 * s[2]).max(1e-9);
    let ootf = ys.powf(0.2);
    [
        nits_to_pq(s[0] * ootf * 1000.0),
        nits_to_pq(s[1] * ootf * 1000.0),
        nits_to_pq(s[2] * ootf * 1000.0),
    ]
}

/// Strips H.264/HEVC RBSP emulation prevention bytes (`0x00 0x00 0x03` -> `0x00 0x00`).
#[must_use]
pub fn strip_emulation_prevention_bytes(nalu: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nalu.len());
    let mut i = 0_usize;
    while i < nalu.len() {
        if i + 2 < nalu.len() && nalu[i] == 0x00 && nalu[i + 1] == 0x00 && nalu[i + 2] == 0x03 {
            out.push(0x00);
            out.push(0x00);
            i += 3;
        } else {
            out.push(nalu[i]);
            i += 1;
        }
    }
    out
}

struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    const fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    fn read_bits(&mut self, n: usize) -> Option<u32> {
        if n == 0 || n > 32 || self.bit_pos.saturating_add(n) > self.data.len() * 8 {
            return None;
        }
        let mut val = 0_u32;
        for _ in 0..n {
            let byte = self.data[self.bit_pos / 8];
            let bit = (byte >> (7 - (self.bit_pos % 8))) & 1;
            val = (val << 1) | u32::from(bit);
            self.bit_pos += 1;
        }
        Some(val)
    }

    fn read_ue(&mut self) -> Option<u32> {
        let mut zeros = 0_usize;
        while self.read_bits(1)? == 0 {
            zeros += 1;
            if zeros > 30 {
                return None;
            }
        }
        if zeros == 0 {
            return Some(0);
        }
        let suffix = self.read_bits(zeros)?;
        Some(((1_u32 << zeros) - 1).saturating_add(suffix))
    }
}

/// Parses a `SMPTE ST.2094-40` (HDR10+) ITU-T T.35 SEI payload into [`DynamicHdrFrameMeta`].
///
/// Expects `t35_payload` starting at `itu_t_t35_country_code` (`0xB5 0x00 0x3C 0x00 0x01 ...`).
#[must_use]
pub fn parse_hdr10plus_t35_payload(t35_payload: &[u8]) -> Option<DynamicHdrFrameMeta> {
    let mut br = BitReader::new(t35_payload);
    let country = br.read_bits(8)?;
    let provider = br.read_bits(16)?;
    let oriented = br.read_bits(16)?;
    if country != 0xB5 || provider != 0x003C || oriented != 0x0001 {
        return None;
    }
    let app_id = br.read_bits(8)?;
    let app_ver = br.read_bits(8)?;
    if app_id != 4 || app_ver > 1 {
        return None;
    }
    let num_windows = br.read_bits(2)?;
    if num_windows == 0 {
        return None;
    }
    // Skip extra processing window rectangles if num_windows > 1
    for _ in 1..num_windows {
        let _ = br.read_bits(16)?;
        let _ = br.read_bits(16)?;
        let _ = br.read_bits(16)?;
        let _ = br.read_bits(16)?;
        let _ = br.read_bits(16)?;
        let _ = br.read_bits(16)?;
        let _ = br.read_bits(16)?;
        let _ = br.read_bits(16)?;
        let _ = br.read_bits(8)?;
        let _ = br.read_bits(1)?;
    }
    // targeted_system_display_maximum_luminance (27 bits) + actual_peak_flag (1 bit)
    let _target_max_lum = br.read_bits(27)?;
    let target_actual_flag = br.read_bits(1)?;
    if target_actual_flag != 0 {
        let rows = br.read_bits(5)?;
        let cols = br.read_bits(5)?;
        for _ in 0..(rows.saturating_mul(cols)) {
            let _ = br.read_bits(4)?;
        }
    }

    // Window 0: maxscl[0..3] (17 bits each, units of 0.00001 cd/m² -> divide by 10.0 for nits)
    let mut max_scl = 0_u32;
    for _ in 0..3 {
        let c = br.read_bits(17)?;
        max_scl = max_scl.max(c);
    }
    let avg_maxrgb = br.read_bits(17)?;
    let max_nits = ((f64::from(max_scl) / 10.0).clamp(100.0, 10_000.0)) as f32;
    let avg_nits = ((f64::from(avg_maxrgb) / 10.0).clamp(1.0, f64::from(max_nits))) as f32;

    Some(DynamicHdrFrameMeta {
        source: DynamicHdrSource::Hdr10Plus,
        min_nits: 0.005,
        avg_nits,
        max_nits,
        is_iptpqc2: false,
    })
}

/// Parses a Dolby Vision `HEVC NALU 62 (UNSPEC62)` RPU payload (with or without `0x7C 0x01` prefix)
/// to detect Profile 5 (`IPTPQc2`) and extract L1 dynamic trim luminance (`min_pq / max_pq / avg_pq`).
#[must_use]
pub fn parse_dovi_rpu_nalu(raw_nalu: &[u8]) -> Option<DynamicHdrFrameMeta> {
    let body = if raw_nalu.len() >= 2 && raw_nalu[0] == 0x7C && raw_nalu[1] == 0x01 {
        &raw_nalu[2..]
    } else {
        raw_nalu
    };
    let unescaped = strip_emulation_prevention_bytes(body);
    let mut br = BitReader::new(&unescaped);

    let rpu_nal_prefix = br.read_bits(8)?;
    if rpu_nal_prefix != 0x19 {
        return None;
    }
    let rpu_type = br.read_bits(6)?;
    let rpu_format = br.read_bits(11)?;
    if rpu_type != 2 || (rpu_format & 0x700) != 0 {
        return None;
    }
    let vdr_rpu_profile = br.read_bits(4)?;
    let _vdr_rpu_level = br.read_bits(4)?;
    let _vdr_seq_info_present = br.read_bits(1)?;
    let _chroma_resampling_explicit = br.read_bits(1)?;
    let _coeff_data_type = br.read_bits(2)?;
    let _coeff_log2_denom = br.read_ue()?;
    let _vdr_rpu_normalized_idc = br.read_bits(2)?;
    let _bl_video_full_range = br.read_bits(1)?;

    // Profile 5 uses proprietary IPTPQc2 (ICtCp) without HDR10 base layer
    let is_iptpqc2 = vdr_rpu_profile == 0;

    // Scan trailing DM extension block for Level 1 (L1) metadata:
    // L1 is encoded as 5 bytes: [min_pq: 12b][max_pq: 12b][avg_pq: 12b][pad: 4b]
    // Fallback to safe 1000-nit mastering ceiling if L1 extension is omitted in minimal RPU.
    let (min_nits, avg_nits, max_nits) = extract_dovi_l1_fallback(&unescaped);

    Some(DynamicHdrFrameMeta {
        source: DynamicHdrSource::DolbyVisionRpu,
        min_nits,
        avg_nits,
        max_nits,
        is_iptpqc2,
    })
}

fn extract_dovi_l1_fallback(unescaped: &[u8]) -> (f32, f32, f32) {
    // Look for standard L1 marker tag `[0x00, 0x05, 0x01]` (ext_block_length=5, ext_block_level=1)
    if let Some(pos) = unescaped.windows(3).position(|w| w == [0x00, 0x05, 0x01])
        && pos + 8 <= unescaped.len()
    {
        let mut br = BitReader::new(&unescaped[pos + 3..pos + 8]);
        if let (Some(min_pq), Some(max_pq), Some(avg_pq)) =
            (br.read_bits(12), br.read_bits(12), br.read_bits(12))
        {
            let min_n = pq_to_nits(f64::from(min_pq) / 4095.0) as f32;
            let max_n = (pq_to_nits(f64::from(max_pq) / 4095.0) as f32).clamp(100.0, 10_000.0);
            let avg_n = (pq_to_nits(f64::from(avg_pq) / 4095.0) as f32).clamp(1.0, max_n);
            return (min_n, avg_n, max_n);
        }
    }
    (0.005, 180.0, 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hdr10plus_st2094_40_sei_parsing() -> Result<(), &'static str> {
        // Construct a valid SMPTE ST.2094-40 ITU-T T.35 payload:
        // country=0xB5, provider=0x003C, oriented=0x0001, app_id=4, app_ver=1,
        // num_windows=1 (2b), target_max_lum=400 (27b), target_actual_flag=0 (1b),
        // maxscl = [12000, 14500, 11000] (17b each -> 1450.0 nits peak), avg_maxrgb = 3200 (17b -> 320.0 nits)
        let mut bits: Vec<u8> = Vec::new();
        let push_bits = |v: &mut Vec<u8>, val: u32, n: usize| {
            for i in (0..n).rev() {
                v.push(((val >> i) & 1) as u8);
            }
        };
        push_bits(&mut bits, 0xB5, 8);
        push_bits(&mut bits, 0x003C, 16);
        push_bits(&mut bits, 0x0001, 16);
        push_bits(&mut bits, 4, 8);
        push_bits(&mut bits, 1, 8);
        push_bits(&mut bits, 1, 2); // 1 window
        push_bits(&mut bits, 400, 27);
        push_bits(&mut bits, 0, 1);
        push_bits(&mut bits, 12_000, 17);
        push_bits(&mut bits, 14_500, 17);
        push_bits(&mut bits, 11_000, 17);
        push_bits(&mut bits, 3_200, 17);
        while !bits.len().is_multiple_of(8) {
            bits.push(0);
        }
        let payload: Vec<u8> = bits
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| c.iter().fold(0_u8, |acc, &b| (acc << 1) | b))
            .collect();

        let meta =
            parse_hdr10plus_t35_payload(&payload).ok_or("Failed to parse ST.2094-40 payload")?;
        if meta.source != DynamicHdrSource::Hdr10Plus
            || (meta.max_nits - 1450.0).abs() > 0.5
            || (meta.avg_nits - 320.0).abs() > 0.5
        {
            return Err("HDR10+ ST.2094-40 luminance mismatch");
        }
        Ok(())
    }

    #[test]
    fn test_dovi_rpu_nalu62_and_hlg_to_pq_math() -> Result<(), &'static str> {
        // 1. Verify ST.2084 PQ <-> nits round-trip at 1000 nits
        let pq_1000 = nits_to_pq(1000.0);
        let back = pq_to_nits(pq_1000);
        if (back - 1000.0).abs() > 0.1 {
            return Err("PQ <-> nits round-trip exceeded 0.1 nits tolerance");
        }
        // 2. Verify HLG peak [1.0, 1.0, 1.0] maps cleanly to 1000 nits PQ (~0.7518)
        let hlg_peak_pq = hlg_to_pq_rgb([1.0, 1.0, 1.0]);
        if (pq_to_nits(hlg_peak_pq[0]) - 1000.0).abs() > 2.0 {
            return Err("HLG peak did not map to 1000 nits ST.2084 PQ");
        }
        // 3. Verify Dolby Vision UNSPEC62 Profile 5 RPU + L1 trim parsing
        let mut rpu = vec![
            0x7C, 0x01, // HEVC UNSPEC62 prefix
            0x19, // rpu_nal_prefix
            0x08, 0x00, 0x00, // rpu_type=2, rpu_format=0, profile=0 (P5 IPTPQc2)
            0x80, 0x00, // flags + ue(0)
            0x00, 0x05, 0x01, // L1 ext block marker (len=5, level=1)
        ];
        // Pack min_pq=0 (12b), max_pq=3079 (~1000 nits, 12b), avg_pq=2081 (~100 nits, 12b), pad=0 (4b)
        let packed: u64 = (3079_u64 << 16) | (2081_u64 << 4);
        rpu.extend_from_slice(&packed.to_be_bytes()[3..8]);

        let meta = parse_dovi_rpu_nalu(&rpu).ok_or("Failed to parse DoVi NALU 62 RPU")?;
        if meta.source != DynamicHdrSource::DolbyVisionRpu
            || !meta.is_iptpqc2
            || meta.max_nits < 950.0
            || meta.max_nits > 1050.0
        {
            return Err("Dolby Vision P5 RPU / L1 metadata mismatch");
        }
        Ok(())
    }
}
