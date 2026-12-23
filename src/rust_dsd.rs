//! Saker `1.2` Pure-Rust Native DSD Decoder (`.dsf` & `.dff` / DSDIFF).
//! - Zero external C libraries: decodes **DSD64**, **DSD128** and **DSD256** (both the 44.1 kHz
//!   family `2.8224 / 5.6448 / 11.2896 MHz` and the 48 kHz family `3.072 / 6.144 / 12.288 MHz`)
//!   1-bit PDM directly to 32-bit float stereo PCM at `88.2 kHz` / `96 kHz`.
//! - Decimation uses a **rate-scaled Kaiser-windowed FIR** (`12 × M` taps for decimation ratio `M`,
//!   `β = 9`, passband flat to ~24 kHz, ≥ 85 dB rejection of everything that would alias into the
//!   audible band), evaluated through a precomputed 8-bit byte lookup table (8 PDM bits per lookup).
//! - Unsupported layouts (DSD512+, non-standard rates, > 2 channels, DST-compressed DFF) are
//!   rejected by [`DsdStreamDecoder::probe`] / [`DsdStreamDecoder::open`] so callers can route
//!   them to the libmpv compatibility engine instead of playing them at the wrong speed / downmix.
//! - Supports exact byte-offset seeking and honours the DSF valid-sample count (no padding decode).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Balanced `0101…` PDM byte (zero DC for both LSB-first and MSB-first bit orders).
const DSD_SILENCE_BYTE: u8 = 0x55;
/// FIR taps per unit of decimation ratio (`taps = DSD_FIR_TAPS_PER_DECIM × M`).
const DSD_FIR_TAPS_PER_DECIM: usize = 12;
/// Kaiser window `β` (≈ 90 dB design stopband attenuation).
const DSD_FIR_KAISER_BETA: f64 = 9.0;
/// −6 dB cutoff relative to the PCM output rate (`0.51 × 88.2 kHz ≈ 45 kHz`).
const DSD_FIR_CUTOFF_REL_OUT: f64 = 0.51;
/// Upper bound for the DSF channel block size (spec mandates 4096 bytes).
const DSF_MAX_BLOCK_SIZE: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DsdFormat {
    /// Sony DSF: block-interleaved (`block_size` bytes L, then `block_size` bytes R), LSB-first.
    Dsf { block_size: usize },
    /// Philips DSDIFF (`.dff`): byte-interleaved (`L0, R0, L1, R1, ...`), MSB-first.
    Dff,
}

#[derive(Clone, Debug)]
pub struct DsdHeader {
    pub format: DsdFormat,
    pub dsd_sample_rate: u32,
    pub pcm_sample_rate: u32,
    pub decimation_bytes: usize,
    pub channels: u32,
    pub data_offset: u64,
    pub data_bytes: u64,
    pub duration_secs: f64,
    pub label: &'static str,
    /// Number of valid PCM frames (DSF `sample_count / M`), excluding trailing block padding.
    pub pcm_frames_total: Option<u64>,
}

/// Designs the symmetric Kaiser-windowed low-pass decimation FIR for a decimation ratio of
/// `decim_bits` PDM samples per PCM frame. Returns `12 × decim_bits` taps normalised to a DC
/// gain of `0.89` (SACD +6 dB headroom alignment).
fn design_dsd_fir(decim_bits: usize) -> Vec<f64> {
    let decim = decim_bits.max(1);
    let taps = DSD_FIR_TAPS_PER_DECIM * decim;
    // Cutoff in input cycles/sample; `h[n] = 2fc · sinc(2fc · n)` has unity DC gain.
    let two_fc = 2.0 * DSD_FIR_CUTOFF_REL_OUT / decim as f64;
    let beta = DSD_FIR_KAISER_BETA;
    let denom = bessel_i0(beta);
    let half = (taps as f64 - 1.0) * 0.5;
    let mut coeffs = vec![0.0_f64; taps];
    let mut sum = 0.0_f64;
    for (i, coeff) in coeffs.iter_mut().enumerate() {
        let offset = (i as f64) - half;
        let norm = offset / half;
        let win = if norm.abs() > 1.0 {
            0.0
        } else {
            bessel_i0(beta * (1.0 - norm * norm).max(0.0).sqrt()) / denom
        };
        let sinc_val = if offset.abs() < 1e-12 {
            1.0
        } else {
            let px = std::f64::consts::PI * two_fc * offset;
            px.sin() / px
        };
        *coeff = two_fc * sinc_val * win;
        sum += *coeff;
    }
    let norm_scale = if sum.abs() > 1e-12 { 0.89 / sum } else { 1.0 };
    for coeff in &mut coeffs {
        *coeff *= norm_scale;
    }
    coeffs
}

/// Precomputed byte-level FIR lookup table (`[byte_slot][byte_value 0..256]`) so each
/// 1-bit DSD FIR evaluation takes one table lookup per 8 PDM samples.
struct DsdByteFirLut {
    /// `lut[byte_idx][byte_val]` = weighted sum of the 8 PDM bits in `byte_val` for tap block
    /// `byte_idx` (`0` = oldest byte in the history window).
    lut: Vec<[f32; 256]>,
}

impl DsdByteFirLut {
    fn new(decim_bits: usize, lsb_first: bool) -> Self {
        let coeffs = design_dsd_fir(decim_bits);
        let lut = coeffs
            .as_chunks::<8>()
            .0
            .iter()
            .map(|taps8| {
                let mut table = [0.0_f32; 256];
                for (bval, slot) in table.iter_mut().enumerate() {
                    let mut acc = 0.0_f64;
                    for (bit, &tap) in taps8.iter().enumerate() {
                        let shift = if lsb_first { bit } else { 7 - bit };
                        let pdm = if ((bval >> shift) & 1) != 0 {
                            1.0_f64
                        } else {
                            -1.0_f64
                        };
                        acc += pdm * tap;
                    }
                    *slot = acc as f32;
                }
                table
            })
            .collect();
        Self { lut }
    }

    /// History length in bytes required by this filter.
    fn history_bytes(&self) -> usize {
        self.lut.len()
    }

    /// Evaluates the FIR over a history window (oldest byte first).
    #[inline]
    fn eval(&self, window: &[u8]) -> f32 {
        let mut acc = [0.0_f32; 4];
        for (i, (table, &b)) in self.lut.iter().zip(window).enumerate() {
            acc[i & 3] += table[usize::from(b)];
        }
        (acc[0] + acc[1]) + (acc[2] + acc[3])
    }
}

/// Mirrored ring buffer of PDM bytes: `buf[pos..pos + len]` is always the contiguous
/// history window (oldest → newest) without any per-sample `copy_within`.
struct DsdHistory {
    buf: Vec<u8>,
    pos: usize,
    len: usize,
}

impl DsdHistory {
    fn new(len: usize) -> Self {
        let len = len.max(1);
        Self {
            buf: vec![DSD_SILENCE_BYTE; len * 2],
            pos: 0,
            len,
        }
    }

    fn reset(&mut self) {
        self.buf.fill(DSD_SILENCE_BYTE);
        self.pos = 0;
    }

    #[inline]
    fn push(&mut self, b: u8) {
        self.buf[self.pos] = b;
        self.buf[self.pos + self.len] = b;
        self.pos += 1;
        if self.pos == self.len {
            self.pos = 0;
        }
    }

    #[inline]
    fn window(&self) -> &[u8] {
        &self.buf[self.pos..self.pos + self.len]
    }
}

#[inline]
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0_f64;
    let mut term = 1.0_f64;
    let q = 0.25 * x * x;
    for k in 1..=40_u32 {
        let kf = f64::from(k);
        term *= q / (kf * kf);
        sum += term;
        if term < 1e-15 * sum {
            break;
        }
    }
    sum
}

/// Pure-Rust streaming DSD64 / DSD128 / DSD256 decoder producing 32-bit float stereo PCM.
pub struct DsdStreamDecoder {
    file: File,
    pub header: DsdHeader,
    lut: DsdByteFirLut,
    hist_l: DsdHistory,
    hist_r: DsdHistory,
    byte_pos: u64,
    block_buf: Vec<u8>,
    block_cursor: usize,
    block_valid: usize,
    pcm_frames_emitted: u64,
}

impl DsdStreamDecoder {
    #[must_use]
    pub fn is_dsd_path(path: &str) -> bool {
        Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dsf") || ext.eq_ignore_ascii_case("dff"))
    }

    /// Parses and validates only the container header (a few hundred bytes of I/O).
    /// Returns `Err` for anything the native decoder cannot play correctly (DSD512+,
    /// non-standard rates, multichannel, DST compression, corrupt headers), so callers
    /// can route the file to the libmpv compatibility engine instead.
    pub fn probe(path: &str) -> Result<DsdHeader, String> {
        let mut file = File::open(path).map_err(|e| format!("Failed to open DSD file: {e}"))?;
        read_dsd_header(&mut file)
    }

    /// Convenience wrapper over [`Self::probe`] for engine routing decisions.
    #[must_use]
    pub fn is_natively_supported(path: &str) -> bool {
        Self::probe(path).is_ok()
    }

    pub fn open(path: &str) -> Result<Self, String> {
        let mut file = File::open(path).map_err(|e| format!("Failed to open DSD file: {e}"))?;
        let header = read_dsd_header(&mut file)?;

        let lsb_first = matches!(header.format, DsdFormat::Dsf { .. });
        let buf_cap = match header.format {
            DsdFormat::Dsf { block_size } => block_size.saturating_mul(header.channels as usize),
            DsdFormat::Dff => 8192,
        };
        file.seek(SeekFrom::Start(header.data_offset))
            .map_err(|e| format!("Failed to seek to DSD audio data: {e}"))?;

        let lut = DsdByteFirLut::new(header.decimation_bytes.saturating_mul(8), lsb_first);
        let hist_len = lut.history_bytes();
        Ok(Self {
            file,
            header,
            lut,
            hist_l: DsdHistory::new(hist_len),
            hist_r: DsdHistory::new(hist_len),
            byte_pos: 0,
            block_buf: vec![0_u8; buf_cap.max(4096)],
            block_cursor: 0,
            block_valid: 0,
            pcm_frames_emitted: 0,
        })
    }

    /// Seeks to `target_secs` cleanly on exact channel-block boundaries and returns landed seconds.
    pub fn seek_secs(&mut self, target_secs: f64) -> f64 {
        let clamped = target_secs.clamp(0.0, self.header.duration_secs.max(0.0));
        let bytes_per_sec_per_ch = f64::from(self.header.dsd_sample_rate) / 8.0;
        let ch = u64::from(self.header.channels.max(1));
        let target_byte_per_ch = (clamped * bytes_per_sec_per_ch).round() as u64;

        let aligned_total_byte = match self.header.format {
            DsdFormat::Dsf { block_size } => {
                let bs = (block_size as u64).max(1);
                let blk_idx = target_byte_per_ch / bs;
                blk_idx
                    .saturating_mul(bs)
                    .saturating_mul(ch)
                    .min(self.header.data_bytes)
            }
            DsdFormat::Dff => {
                let step = (self.header.decimation_bytes as u64).max(1);
                let aligned_ch = (target_byte_per_ch / step) * step;
                aligned_ch.saturating_mul(ch).min(self.header.data_bytes)
            }
        };

        if self
            .file
            .seek(SeekFrom::Start(
                self.header.data_offset.saturating_add(aligned_total_byte),
            ))
            .is_ok()
        {
            self.byte_pos = aligned_total_byte;
            self.block_cursor = 0;
            self.block_valid = 0;
            self.hist_l.reset();
            self.hist_r.reset();
            let landed_secs = (aligned_total_byte as f64 / ch as f64) / bytes_per_sec_per_ch;
            self.pcm_frames_emitted =
                (landed_secs * f64::from(self.header.pcm_sample_rate)).round() as u64;
            return landed_secs;
        }
        clamped
    }

    /// Decodes up to `max_frames` stereo PCM frames (`[l, r]`) into `out`, returning `(frames_written, start_pts_secs)`.
    /// Returns `0` frames on EOF.
    pub fn decode_pcm_chunk(&mut self, out: &mut Vec<[f32; 2]>, max_frames: usize) -> (usize, f64) {
        out.clear();
        let start_pts =
            (self.pcm_frames_emitted as f64) / f64::from(self.header.pcm_sample_rate.max(1));
        let decim = self.header.decimation_bytes.max(1);
        let ch = (self.header.channels as usize).max(1);
        // Stop at the valid-sample budget (DSF pads the final channel block with filler bytes).
        let max_frames = match self.header.pcm_frames_total {
            Some(total) => {
                let left = total.saturating_sub(self.pcm_frames_emitted);
                max_frames.min(usize::try_from(left).unwrap_or(usize::MAX))
            }
            None => max_frames,
        };

        while out.len() < max_frames {
            match self.header.format {
                DsdFormat::Dsf { block_size } => {
                    if self.block_cursor >= self.block_valid {
                        let need = block_size.saturating_mul(ch);
                        if self.byte_pos >= self.header.data_bytes
                            || need == 0
                            || need > self.block_buf.len()
                        {
                            break;
                        }
                        let rem = self.header.data_bytes - self.byte_pos;
                        if rem < need as u64 {
                            break;
                        }
                        if self.file.read_exact(&mut self.block_buf[..need]).is_err() {
                            break;
                        }
                        self.byte_pos += need as u64;
                        self.block_cursor = 0;
                        self.block_valid = block_size;
                    }

                    let avail = self.block_valid - self.block_cursor;
                    if avail < decim {
                        self.block_cursor = self.block_valid;
                        continue;
                    }
                    let l_base = self.block_cursor;
                    let r_base = if ch >= 2 {
                        block_size + self.block_cursor
                    } else {
                        self.block_cursor
                    };
                    for k in 0..decim {
                        self.hist_l.push(self.block_buf[l_base + k]);
                        self.hist_r.push(self.block_buf[r_base + k]);
                    }
                    self.block_cursor += decim;
                    let l = self.lut.eval(self.hist_l.window());
                    let r = self.lut.eval(self.hist_r.window());
                    out.push([l, r]);
                }
                DsdFormat::Dff => {
                    let frame_bytes = decim * ch;
                    if self.block_cursor + frame_bytes > self.block_valid {
                        if self.byte_pos >= self.header.data_bytes {
                            break;
                        }
                        let rem = self.header.data_bytes - self.byte_pos;
                        let want = usize::try_from(rem)
                            .unwrap_or(usize::MAX)
                            .min(self.block_buf.len());
                        let aligned = (want / frame_bytes) * frame_bytes;
                        if aligned == 0 {
                            break;
                        }
                        if self
                            .file
                            .read_exact(&mut self.block_buf[..aligned])
                            .is_err()
                        {
                            break;
                        }
                        self.byte_pos += aligned as u64;
                        self.block_cursor = 0;
                        self.block_valid = aligned;
                    }

                    let base = self.block_cursor;
                    for k in 0..decim {
                        let off = base + k * ch;
                        self.hist_l.push(self.block_buf[off]);
                        self.hist_r.push(self.block_buf[off + usize::from(ch >= 2)]);
                    }
                    self.block_cursor += frame_bytes;
                    let l = self.lut.eval(self.hist_l.window());
                    let r = self.lut.eval(self.hist_r.window());
                    out.push([l, r]);
                }
            }
        }

        self.pcm_frames_emitted += out.len() as u64;
        (out.len(), start_pts)
    }
}

fn read_dsd_header(file: &mut File) -> Result<DsdHeader, String> {
    let mut magic = [0_u8; 4];
    file.read_exact(&mut magic)
        .map_err(|e| format!("Failed to read DSD magic: {e}"))?;
    if &magic == b"DSD " {
        parse_dsf_header(file)
    } else if &magic == b"FRM8" {
        parse_dff_header(file)
    } else {
        Err("Unrecognized DSD container magic (expected DSF or FRM8/DFF)".to_string())
    }
}

/// Maps an exact DSD bit rate to `(pcm_rate, decimation_bytes, label)`. Only the rates the
/// native decimator is designed for are accepted; everything else is an explicit error so the
/// file is routed to the compatibility engine instead of playing at the wrong speed.
fn dsd_decimation_for_rate(dsd_rate: u32) -> Result<(u32, usize, &'static str), String> {
    // `pcm_rate == dsd_rate / (decimation_bytes × 8)` for every accepted rate.
    match dsd_rate {
        2_822_400 => Ok((88_200, 4, "dsd64")),
        5_644_800 => Ok((88_200, 8, "dsd128")),
        11_289_600 => Ok((88_200, 16, "dsd256")),
        3_072_000 => Ok((96_000, 4, "dsd64")),
        6_144_000 => Ok((96_000, 8, "dsd128")),
        12_288_000 => Ok((96_000, 16, "dsd256")),
        _ => Err(format!(
            "Unsupported DSD sample rate {dsd_rate} Hz (native decoder supports DSD64/128/256)"
        )),
    }
}

fn validate_dsd_channels(channels: u32) -> Result<u32, String> {
    if (1..=2).contains(&channels) {
        Ok(channels)
    } else {
        Err(format!(
            "Unsupported DSD channel count {channels} (native decoder supports mono/stereo)"
        ))
    }
}

fn parse_dsf_header(file: &mut File) -> Result<DsdHeader, String> {
    // DSF header: "DSD " (already read) + chunk_size(8) + file_size(8) + metadata_ptr(8) = 28 bytes
    let mut hdr = [0_u8; 24];
    file.read_exact(&mut hdr)
        .map_err(|e| format!("Invalid DSF header: {e}"))?;
    let dsd_chunk_size = u64::from_le_bytes([
        hdr[0], hdr[1], hdr[2], hdr[3], hdr[4], hdr[5], hdr[6], hdr[7],
    ]);
    if dsd_chunk_size < 28 {
        return Err("Corrupt DSF DSD chunk size".to_string());
    }
    if dsd_chunk_size > 28 {
        file.seek(SeekFrom::Start(dsd_chunk_size))
            .map_err(|e| format!("Failed to seek to DSF fmt chunk: {e}"))?;
    }

    // `fmt ` chunk (52 bytes)
    let mut fmt = [0_u8; 52];
    file.read_exact(&mut fmt)
        .map_err(|e| format!("Failed to read DSF fmt chunk: {e}"))?;
    if &fmt[0..4] != b"fmt " {
        return Err("Missing DSF 'fmt ' chunk".to_string());
    }
    let fmt_size = u64::from_le_bytes([
        fmt[4], fmt[5], fmt[6], fmt[7], fmt[8], fmt[9], fmt[10], fmt[11],
    ]);
    if fmt_size < 52 {
        return Err("Corrupt DSF fmt chunk size".to_string());
    }
    let format_id = u32::from_le_bytes([fmt[16], fmt[17], fmt[18], fmt[19]]);
    if format_id != 0 {
        return Err(format!(
            "Unsupported DSF format id {format_id} (expected raw DSD)"
        ));
    }
    let channels = validate_dsd_channels(u32::from_le_bytes([fmt[24], fmt[25], fmt[26], fmt[27]]))?;
    let dsd_rate = u32::from_le_bytes([fmt[28], fmt[29], fmt[30], fmt[31]]);
    let bits_per_sample = u32::from_le_bytes([fmt[32], fmt[33], fmt[34], fmt[35]]);
    if bits_per_sample != 1 {
        // `8` = MSB-first DSF variant, which this LSB-first decoder would play as noise.
        return Err(format!(
            "Unsupported DSF bits-per-sample {bits_per_sample} (expected 1 / LSB-first)"
        ));
    }
    let sample_count = u64::from_le_bytes([
        fmt[36], fmt[37], fmt[38], fmt[39], fmt[40], fmt[41], fmt[42], fmt[43],
    ]);
    let raw_block_size = u32::from_le_bytes([fmt[44], fmt[45], fmt[46], fmt[47]]) as usize;
    let block_size = if raw_block_size == 0 {
        4096
    } else {
        raw_block_size
    };
    if !(16..=DSF_MAX_BLOCK_SIZE).contains(&block_size) {
        return Err(format!("Unsupported DSF block size {block_size}"));
    }

    let data_chunk_pos = dsd_chunk_size
        .checked_add(fmt_size)
        .ok_or_else(|| "Corrupt DSF chunk sizes".to_string())?;
    file.seek(SeekFrom::Start(data_chunk_pos))
        .map_err(|e| format!("Failed to seek to DSF data chunk: {e}"))?;
    let mut data_hdr = [0_u8; 12];
    file.read_exact(&mut data_hdr)
        .map_err(|e| format!("Failed to read DSF data header: {e}"))?;
    if &data_hdr[0..4] != b"data" {
        return Err("Missing DSF 'data' chunk".to_string());
    }
    let data_chunk_size = u64::from_le_bytes([
        data_hdr[4],
        data_hdr[5],
        data_hdr[6],
        data_hdr[7],
        data_hdr[8],
        data_hdr[9],
        data_hdr[10],
        data_hdr[11],
    ]);
    let data_bytes = data_chunk_size.saturating_sub(12);
    let (pcm_rate, decim_bytes, label) = dsd_decimation_for_rate(dsd_rate)?;
    let duration_secs = if sample_count > 0 {
        (sample_count as f64) / f64::from(dsd_rate)
    } else {
        ((data_bytes / u64::from(channels)) as f64 * 8.0) / f64::from(dsd_rate)
    };
    let pcm_frames_total = (sample_count > 0).then(|| sample_count / (decim_bytes as u64 * 8));

    Ok(DsdHeader {
        format: DsdFormat::Dsf { block_size },
        dsd_sample_rate: dsd_rate,
        pcm_sample_rate: pcm_rate,
        decimation_bytes: decim_bytes,
        channels,
        data_offset: data_chunk_pos.saturating_add(12),
        data_bytes,
        duration_secs,
        label,
        pcm_frames_total,
    })
}

/// Returns the next IFF chunk position (`start + size`, padded to an even offset), or `None`
/// on overflow / non-forward progress.
fn dff_next_chunk(start: u64, size: u64) -> Option<u64> {
    start
        .checked_add(size)?
        .checked_add(size & 1)
        .filter(|&next| next >= start)
}

fn parse_dff_header(file: &mut File) -> Result<DsdHeader, String> {
    // DSDIFF: "FRM8" (read) + size(8 BE) + "DSD "(4)
    let mut top = [0_u8; 12];
    file.read_exact(&mut top)
        .map_err(|e| format!("Invalid DFF header: {e}"))?;
    if &top[8..12] != b"DSD " {
        return Err("Not a DSDIFF (DSD ) container".to_string());
    }
    let mut dsd_rate = 2_822_400_u32;
    let mut channels = 2_u32;
    let mut data_offset = 0_u64;
    let mut data_bytes = 0_u64;
    let mut compressed = false;

    // Walk top-level big-endian IFF chunks (PROP -> FS/CHNL/CMPR, and DSD)
    for _ in 0..64 {
        let mut ch_hdr = [0_u8; 12];
        if file.read_exact(&mut ch_hdr).is_err() {
            break;
        }
        let cid = &ch_hdr[0..4];
        let csize = u64::from_be_bytes([
            ch_hdr[4], ch_hdr[5], ch_hdr[6], ch_hdr[7], ch_hdr[8], ch_hdr[9], ch_hdr[10],
            ch_hdr[11],
        ]);
        let Ok(payload_start) = file.stream_position() else {
            break;
        };
        if cid == b"PROP" && csize >= 4 {
            let mut prop_type = [0_u8; 4];
            if file.read_exact(&mut prop_type).is_ok() && &prop_type == b"SND " {
                let end_prop = payload_start.saturating_add(csize);
                // Bounded walk: every iteration must move strictly forward.
                for _ in 0..256 {
                    let Ok(pos) = file.stream_position() else {
                        break;
                    };
                    if pos.saturating_add(12) > end_prop {
                        break;
                    }
                    let mut sub = [0_u8; 12];
                    if file.read_exact(&mut sub).is_err() {
                        break;
                    }
                    let scid = &sub[0..4];
                    let ssize = u64::from_be_bytes([
                        sub[4], sub[5], sub[6], sub[7], sub[8], sub[9], sub[10], sub[11],
                    ]);
                    let s_start = pos + 12;
                    if scid == b"FS  " && ssize >= 4 {
                        let mut b = [0_u8; 4];
                        if file.read_exact(&mut b).is_ok() {
                            dsd_rate = u32::from_be_bytes(b);
                        }
                    } else if scid == b"CHNL" && ssize >= 2 {
                        let mut b = [0_u8; 2];
                        if file.read_exact(&mut b).is_ok() {
                            channels = u32::from(u16::from_be_bytes(b));
                        }
                    } else if scid == b"CMPR" && ssize >= 4 {
                        let mut b = [0_u8; 4];
                        if file.read_exact(&mut b).is_ok() && &b != b"DSD " {
                            compressed = true;
                        }
                    }
                    let Some(next_sub) = dff_next_chunk(s_start, ssize) else {
                        break;
                    };
                    if file.seek(SeekFrom::Start(next_sub)).is_err() {
                        break;
                    }
                }
            }
        } else if cid == b"DSD " {
            data_offset = payload_start;
            data_bytes = csize;
            break;
        } else if cid == b"DST " {
            compressed = true;
            break;
        }
        let Some(next_pos) = dff_next_chunk(payload_start, csize) else {
            break;
        };
        if file.seek(SeekFrom::Start(next_pos)).is_err() {
            break;
        }
    }

    if compressed {
        return Err("DST-compressed DFF is not supported by the native DSD decoder".to_string());
    }
    if data_offset == 0 || data_bytes == 0 {
        return Err("DFF file missing uncompressed 'DSD ' audio data chunk".to_string());
    }
    let channels = validate_dsd_channels(channels)?;
    let (pcm_rate, decim_bytes, label) = dsd_decimation_for_rate(dsd_rate)?;
    let duration_secs = ((data_bytes / u64::from(channels)) as f64 * 8.0) / f64::from(dsd_rate);
    Ok(DsdHeader {
        format: DsdFormat::Dff,
        dsd_sample_rate: dsd_rate,
        pcm_sample_rate: pcm_rate,
        decimation_bytes: decim_bytes,
        channels,
        data_offset,
        data_bytes,
        duration_secs,
        label,
        pcm_frames_total: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DsfSpec {
        channels: u32,
        rate: u32,
        sample_count: u64,
        block_size: usize,
        blocks: usize,
    }

    fn build_dsf(spec: &DsfSpec, fill: &dyn Fn(usize) -> u8) -> Vec<u8> {
        let data_bytes = (spec.block_size * spec.channels as usize * spec.blocks) as u64;
        let mut buf = Vec::with_capacity(28 + 52 + 12 + data_bytes as usize);
        // DSD chunk (28 bytes)
        buf.extend_from_slice(b"DSD ");
        buf.extend_from_slice(&28_u64.to_le_bytes());
        buf.extend_from_slice(&(92 + data_bytes).to_le_bytes());
        buf.extend_from_slice(&0_u64.to_le_bytes());
        // fmt chunk (52 bytes)
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&52_u64.to_le_bytes());
        buf.extend_from_slice(&1_u32.to_le_bytes()); // format version
        buf.extend_from_slice(&0_u32.to_le_bytes()); // format id (raw DSD)
        buf.extend_from_slice(&2_u32.to_le_bytes()); // channel type
        buf.extend_from_slice(&spec.channels.to_le_bytes()); // channel num
        buf.extend_from_slice(&spec.rate.to_le_bytes());
        buf.extend_from_slice(&1_u32.to_le_bytes()); // bits per sample
        buf.extend_from_slice(&spec.sample_count.to_le_bytes());
        buf.extend_from_slice(&(spec.block_size as u32).to_le_bytes());
        buf.extend_from_slice(&0_u32.to_le_bytes()); // reserved
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&(12 + data_bytes).to_le_bytes());
        for i in 0..data_bytes as usize {
            buf.push(fill(i));
        }
        buf
    }

    fn write_tmp(name: &str, bytes: &[u8]) -> Result<std::path::PathBuf, &'static str> {
        let tmp = std::env::temp_dir().join(name);
        std::fs::write(&tmp, bytes).map_err(|_| "failed to write synthetic DSD file")?;
        Ok(tmp)
    }

    #[test]
    fn test_dsd64_dsf_parser_and_fir_decimation() -> Result<(), &'static str> {
        let block_size = 4096_usize;
        let spec = DsfSpec {
            channels: 2,
            rate: 2_822_400,
            sample_count: block_size as u64 * 8,
            block_size,
            blocks: 1,
        };
        // L = all 1s (+DC), R = alternating 0x55 (0 DC silence)
        let bytes = build_dsf(&spec, &|i| if i < block_size { 0xFF } else { 0x55 });
        let tmp = write_tmp("saker_test_dsd64.dsf", &bytes)?;
        let dec = DsdStreamDecoder::open(&tmp.to_string_lossy());
        let _ = std::fs::remove_file(&tmp);
        let mut dec = dec.map_err(|_| "DsdStreamDecoder::open failed")?;

        if dec.header.pcm_sample_rate != 88_200 || dec.header.label != "dsd64" {
            return Err("unexpected DSD64 PCM sample rate or label");
        }
        let mut out = Vec::new();
        let (n, _) = dec.decode_pcm_chunk(&mut out, 1024);
        if n < 64 {
            return Err("DSD64 decoder produced too few PCM frames");
        }
        // Steady-state L (0xFF = all +1) must be ~+0.89, R (0x55 = 50% duty) must be ~0.0!
        let steady = out[n - 1];
        if (steady[0] - 0.89).abs() > 0.01 || steady[1].abs() > 0.01 {
            return Err("DSD64 FIR decimation DC/silence accuracy mismatch");
        }
        Ok(())
    }

    /// Magnitude response (dB relative to DC) of `h` at `freq_hz` for input rate `fs_in`.
    fn response_db(h: &[f64], freq_hz: f64, fs_in: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * freq_hz / fs_in;
        let (mut re, mut im, mut dc) = (0.0_f64, 0.0_f64, 0.0_f64);
        for (n, &c) in h.iter().enumerate() {
            let ph = w * n as f64;
            re += c * ph.cos();
            im -= c * ph.sin();
            dc += c;
        }
        20.0 * ((re * re + im * im).sqrt() / dc.abs()).max(1e-300).log10()
    }

    #[test]
    fn test_dsd_fir_frequency_response_all_rates() -> Result<(), String> {
        for &rate in &[
            2_822_400_u32,
            5_644_800,
            11_289_600,
            3_072_000,
            6_144_000,
            12_288_000,
        ] {
            let (pcm, decim_bytes, _) = dsd_decimation_for_rate(rate)?;
            if u64::from(pcm) * decim_bytes as u64 * 8 != u64::from(rate) {
                return Err(format!("PCM rate {pcm} inconsistent with DSD rate {rate}"));
            }
            let h = design_dsd_fir(decim_bytes * 8);
            let fs_in = f64::from(rate);
            let fs_out = f64::from(pcm);
            // Audible passband: flat within 0.2 dB up to 20 kHz.
            for f in [100.0, 1_000.0, 10_000.0, 20_000.0] {
                let db = response_db(&h, f, fs_in);
                if db.abs() > 0.2 {
                    return Err(format!("rate {rate}: passband {f} Hz = {db:.2} dB"));
                }
            }
            // Everything that aliases into 0..20 kHz after decimation must be rejected.
            let stop_start = fs_out - 20_000.0;
            let mut f = stop_start;
            while f < fs_in * 0.5 {
                let db = response_db(&h, f, fs_in);
                if db > -80.0 {
                    return Err(format!("rate {rate}: alias band {f:.0} Hz only {db:.1} dB"));
                }
                f += 997.0;
            }
            // Codex reference point: 78.2 kHz aliases to ~10 kHz at 88.2 kHz output.
            let db = response_db(&h, 78_200.0, fs_in);
            if db > -80.0 {
                return Err(format!("rate {rate}: 78.2 kHz only {db:.1} dB"));
            }
        }
        Ok(())
    }

    #[test]
    fn test_byte_lut_matches_direct_convolution() -> Result<(), String> {
        for &(decim_bits, lsb_first) in &[(32_usize, true), (64, false), (128, true)] {
            let h = design_dsd_fir(decim_bits);
            let lut = DsdByteFirLut::new(decim_bits, lsb_first);
            let mut state = 0x1234_5678_u32;
            let window: Vec<u8> = (0..lut.history_bytes())
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state >> 24) as u8
                })
                .collect();
            let mut direct = 0.0_f64;
            for (byte_idx, &b) in window.iter().enumerate() {
                for bit in 0..8 {
                    let shift = if lsb_first { bit } else { 7 - bit };
                    let pdm = if (b >> shift) & 1 != 0 { 1.0 } else { -1.0 };
                    direct += pdm * h[byte_idx * 8 + bit];
                }
            }
            let fast = f64::from(lut.eval(&window));
            if (fast - direct).abs() > 1e-4 {
                return Err(format!("LUT mismatch {fast} vs {direct}"));
            }
        }
        Ok(())
    }

    #[test]
    fn test_unsupported_dsd_layouts_are_rejected() -> Result<(), &'static str> {
        let cases = [
            ("saker_test_dsd512.dsf", 2_u32, 22_579_200_u32),
            ("saker_test_dsd_odd.dsf", 2, 4_000_000),
            ("saker_test_dsd_5ch.dsf", 6, 2_822_400),
            ("saker_test_dsd_0ch.dsf", 0, 2_822_400),
        ];
        for (name, channels, rate) in cases {
            let spec = DsfSpec {
                channels,
                rate,
                sample_count: 4096 * 8,
                block_size: 4096,
                blocks: 1,
            };
            let bytes = build_dsf(&spec, &|_| 0x55);
            let tmp = write_tmp(name, &bytes)?;
            let probe = DsdStreamDecoder::probe(&tmp.to_string_lossy());
            let open = DsdStreamDecoder::open(&tmp.to_string_lossy());
            let _ = std::fs::remove_file(&tmp);
            if probe.is_ok() || open.is_ok() {
                return Err("unsupported DSD layout was accepted by the native decoder");
            }
        }
        Ok(())
    }

    #[test]
    fn test_dsf_padding_is_not_decoded() -> Result<(), &'static str> {
        // 1.5 blocks of valid samples inside 2 physical blocks per channel.
        let block_size = 4096_usize;
        let valid_bytes_per_ch = block_size + block_size / 2;
        let spec = DsfSpec {
            channels: 2,
            rate: 2_822_400,
            sample_count: valid_bytes_per_ch as u64 * 8,
            block_size,
            blocks: 2,
        };
        let bytes = build_dsf(&spec, &|_| 0x55);
        let tmp = write_tmp("saker_test_dsd_padding.dsf", &bytes)?;
        let dec = DsdStreamDecoder::open(&tmp.to_string_lossy());
        let _ = std::fs::remove_file(&tmp);
        let mut dec = dec.map_err(|_| "DsdStreamDecoder::open failed")?;
        let mut out = Vec::new();
        let mut total = 0_usize;
        loop {
            let (n, _) = dec.decode_pcm_chunk(&mut out, 512);
            if n == 0 {
                break;
            }
            total += n;
        }
        if total != valid_bytes_per_ch / 4 {
            return Err("DSF decoder emitted padding frames beyond sample_count");
        }
        Ok(())
    }

    #[test]
    fn test_dff_malformed_prop_does_not_loop() -> Result<(), &'static str> {
        // PROP/SND with a sub-chunk whose size wraps the offset back to the start.
        let mut buf = Vec::new();
        buf.extend_from_slice(b"FRM8");
        buf.extend_from_slice(&1000_u64.to_be_bytes());
        buf.extend_from_slice(b"DSD ");
        buf.extend_from_slice(b"PROP");
        buf.extend_from_slice(&40_u64.to_be_bytes());
        buf.extend_from_slice(b"SND ");
        buf.extend_from_slice(b"XXXX");
        buf.extend_from_slice(&(u64::MAX - 20).to_be_bytes());
        buf.extend(std::iter::repeat_n(0_u8, 64));
        let tmp = write_tmp("saker_test_dff_loop.dff", &buf)?;
        let probe = DsdStreamDecoder::probe(&tmp.to_string_lossy());
        let _ = std::fs::remove_file(&tmp);
        if probe.is_ok() {
            return Err("malformed DFF without audio data was accepted");
        }
        Ok(())
    }
}
