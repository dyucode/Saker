//! 100% Pure-Rust Zero-Dependency Blu-ray HDMV PGS (`S_HDMV/PGS` & `.sup`) Bitmap Subtitle Decoder.
//!
//! Architecture:
//! - Parses all 5 Blu-ray PGS segment types (`PCS 0x16`, `WDS 0x17`, `PDS 0x14`, `ODS 0x15` with
//!   multi-segment fragmentation, and `END 0x80`).
//! - Decodes PGS RLE palette indices directly into **BT.709 BGRA8 (`DXGI_FORMAT_B8G8R8A8_UNORM`)**,
//!   matching GPUI's native `RenderImage` / D3D11 & Metal texture layout with **0 channel swizzling**.
//! - Supports BOTH standalone Blu-ray `.sup` files (`"PG"` 10-byte header framing) AND streaming
//!   Matroska (`MKV`) `S_HDMV/PGS` blocks (`[type: u8][len: u16 BE][payload]`).

#![allow(dead_code)]

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::sync::Arc;

const SEG_PDS: u8 = 0x14;
const SEG_ODS: u8 = 0x15;
const SEG_PCS: u8 = 0x16;
const SEG_WDS: u8 = 0x17;
const SEG_END: u8 = 0x80;

const MAX_PGS_DIM: usize = 4096;
const MAX_PGS_PIXELS: usize = 3840 * 2160;

/// Decoded Blu-ray PGS bitmap subtitle cue in native BGRA8 layout.
#[derive(Clone, Debug)]
pub struct PgsBitmapCue {
    pub start_secs: f64,
    pub end_secs: f64,
    pub video_w: u16,
    pub video_h: u16,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    /// Native BGRA8 (`[B, G, R, A]`) pixel buffer (`width * height * 4` bytes) for zero-swizzle GPUI upload.
    pub bgra: Vec<u8>,
}

impl PgsBitmapCue {
    /// Wraps this PGS BGRA8 bitmap into a GPUI `RenderImage` with zero channel swizzling.
    #[must_use]
    pub fn to_render_image(&self) -> Option<Arc<RenderImage>> {
        let w = u32::from(self.width);
        let h = u32::from(self.height);
        if w == 0 || h == 0 || self.bgra.len() != (w as usize) * (h as usize) * 4 {
            return None;
        }
        let rgba_img = RgbaImage::from_raw(w, h, self.bgra.clone())?;
        let mut frames = SmallVec::with_capacity(1);
        frames.push(Frame::new(rgba_img));
        Some(Arc::new(RenderImage::new(frames)))
    }
}

/// Streaming event emitted on `END (0x80)` of a Blu-ray PGS display set.
#[derive(Clone, Debug)]
pub enum PgsDisplayEvent {
    /// Display a new bitmap cue starting at `start_secs` (end time resolved on next display set).
    Show(PgsBitmapCue),
    /// Clear the currently displayed bitmap cue at `clear_secs`.
    Clear(f64),
}

#[derive(Clone, Copy, Debug)]
struct PgsCompObject {
    object_id: u16,
    x: u16,
    y: u16,
}

#[derive(Clone, Debug, Default)]
struct PgsComposition {
    video_w: u16,
    video_h: u16,
    palette_id: u8,
    objects: Vec<PgsCompObject>,
}

#[derive(Clone, Debug, Default)]
struct PgsObjectBuf {
    width: u16,
    height: u16,
    expected_len: usize,
    rle_data: Vec<u8>,
}

/// Converts Blu-ray HDMV BT.709 `(Y, Cr, Cb, Alpha)` into native BGRA8 (`[B, G, R, A]`).
#[inline]
#[must_use]
fn ycrcb_bt709_to_bgra(y: u8, cr: u8, cb: u8, alpha: u8) -> [u8; 4] {
    if alpha == 0 {
        return [0, 0, 0, 0];
    }
    let yf = 1.164_383_6_f32 * (f32::from(y) - 16.0);
    let crf = f32::from(cr) - 128.0;
    let cbf = f32::from(cb) - 128.0;
    let r = (yf + 1.792_741_1_f32 * crf).round().clamp(0.0, 255.0) as u8;
    let g = (yf - 0.213_248_6_f32 * cbf - 0.532_909_3_f32 * crf)
        .round()
        .clamp(0.0, 255.0) as u8;
    let b = (yf + 2.112_401_8_f32 * cbf).round().clamp(0.0, 255.0) as u8;
    [b, g, r, alpha]
}

/// Decodes PGS RLE-compressed palette indices into a `width * height * 4` BGRA8 buffer.
fn decode_pgs_rle_bgra(
    rle: &[u8],
    width: usize,
    height: usize,
    palette: &[[u8; 4]; 256],
) -> Option<Vec<u8>> {
    if width == 0
        || height == 0
        || width > MAX_PGS_DIM
        || height > MAX_PGS_DIM
        || width.saturating_mul(height) > MAX_PGS_PIXELS
    {
        return None;
    }
    let mut out = vec![0_u8; width * height * 4];
    let mut x = 0_usize;
    let mut y = 0_usize;
    let mut i = 0_usize;

    while i < rle.len() && y < height {
        let b0 = rle[i];
        i += 1;
        if b0 != 0 {
            if x < width {
                let dst = (y * width + x) * 4;
                out[dst..dst + 4].copy_from_slice(&palette[usize::from(b0)]);
                x += 1;
            }
            continue;
        }
        if i >= rle.len() {
            break;
        }
        let b1 = rle[i];
        i += 1;
        if b1 == 0 {
            // End of scanline
            x = 0;
            y += 1;
            continue;
        }
        let flag = b1 & 0xC0;
        let (run_len, color_idx): (usize, u8) = match flag {
            0x00 => (usize::from(b1 & 0x3F), 0),
            0x40 => {
                if i >= rle.len() {
                    break;
                }
                let b2 = rle[i];
                i += 1;
                ((usize::from(b1 & 0x3F) << 8) | usize::from(b2), 0)
            }
            0x80 => {
                if i >= rle.len() {
                    break;
                }
                let color = rle[i];
                i += 1;
                (usize::from(b1 & 0x3F), color)
            }
            _ => {
                if i + 1 >= rle.len() {
                    break;
                }
                let b2 = rle[i];
                let color = rle[i + 1];
                i += 2;
                ((usize::from(b1 & 0x3F) << 8) | usize::from(b2), color)
            }
        };

        let px = palette[usize::from(color_idx)];
        let draw_n = run_len.min(width.saturating_sub(x));
        if px[3] != 0 && draw_n > 0 {
            let mut dst = (y * width + x) * 4;
            for _ in 0..draw_n {
                out[dst..dst + 4].copy_from_slice(&px);
                dst += 4;
            }
        }
        x = (x + run_len).min(width);
    }

    Some(out)
}

/// Stateful pure-Rust Blu-ray PGS Display Set decoder.
#[derive(Default)]
pub struct PgsDecoder {
    palettes: HashMap<u8, [[u8; 4]; 256]>,
    objects: HashMap<u16, PgsObjectBuf>,
    composition: Option<PgsComposition>,
}

impl PgsDecoder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.palettes.clear();
        self.objects.clear();
        self.composition = None;
    }

    /// Feeds one raw PGS segment (`seg_type` + `payload`) belonging to display set at `pts_secs`.
    pub fn feed_segment(
        &mut self,
        pts_secs: f64,
        seg_type: u8,
        payload: &[u8],
    ) -> Option<PgsDisplayEvent> {
        match seg_type {
            SEG_PCS => {
                self.parse_pcs(payload);
                None
            }
            SEG_PDS => {
                self.parse_pds(payload);
                None
            }
            SEG_ODS => {
                self.parse_ods(payload);
                None
            }
            SEG_END => self.commit_display_set(pts_secs),
            _ => None,
        }
    }

    /// Feeds a Matroska `S_HDMV/PGS` block containing 1 or more `[type: u8][len: u16 BE][payload]` segments.
    pub fn feed_mkv_block(&mut self, pts_secs: f64, block: &[u8]) -> Vec<PgsDisplayEvent> {
        let mut events = Vec::new();
        let mut pos = 0_usize;
        while pos + 3 <= block.len() {
            let seg_type = block[pos];
            let seg_len = usize::from(u16::from_be_bytes([block[pos + 1], block[pos + 2]]));
            pos += 3;
            if pos + seg_len > block.len() {
                break;
            }
            if let Some(ev) = self.feed_segment(pts_secs, seg_type, &block[pos..pos + seg_len]) {
                events.push(ev);
            }
            pos += seg_len;
        }
        events
    }

    fn parse_pcs(&mut self, p: &[u8]) {
        if p.len() < 11 {
            return;
        }
        let video_w = u16::from_be_bytes([p[0], p[1]]);
        let video_h = u16::from_be_bytes([p[2], p[3]]);
        let comp_state = p[7];
        let palette_id = p[9];
        let num_objects = usize::from(p[10]);

        // Epoch Start (0x80) resets cached palettes and object buffers cleanly
        if comp_state == 0x80 {
            self.palettes.clear();
            self.objects.clear();
        }

        let mut objects = Vec::with_capacity(num_objects.min(8));
        let mut pos = 11_usize;
        for _ in 0..num_objects {
            if pos + 8 > p.len() {
                break;
            }
            let object_id = u16::from_be_bytes([p[pos], p[pos + 1]]);
            let cropped_flag = p[pos + 3];
            let x = u16::from_be_bytes([p[pos + 4], p[pos + 5]]);
            let y = u16::from_be_bytes([p[pos + 6], p[pos + 7]]);
            pos += 8;
            if (cropped_flag & 0x40) != 0 {
                pos = pos.saturating_add(8);
            }
            objects.push(PgsCompObject { object_id, x, y });
        }

        self.composition = Some(PgsComposition {
            video_w,
            video_h,
            palette_id,
            objects,
        });
    }

    fn parse_pds(&mut self, p: &[u8]) {
        if p.len() < 2 {
            return;
        }
        let palette_id = p[0];
        let entry = self.palettes.entry(palette_id).or_insert([[0_u8; 4]; 256]);
        let mut pos = 2_usize;
        while pos + 5 <= p.len() {
            let idx = usize::from(p[pos]);
            entry[idx] = ycrcb_bt709_to_bgra(p[pos + 1], p[pos + 2], p[pos + 3], p[pos + 4]);
            pos += 5;
        }
    }

    fn parse_ods(&mut self, p: &[u8]) {
        if p.len() < 4 {
            return;
        }
        let object_id = u16::from_be_bytes([p[0], p[1]]);
        let seq_flag = p[3];
        let is_first = (seq_flag & 0x80) != 0;

        if is_first {
            if p.len() < 11 {
                return;
            }
            let data_len =
                ((usize::from(p[4]) << 16) | (usize::from(p[5]) << 8) | usize::from(p[6]))
                    .saturating_sub(4);
            let width = u16::from_be_bytes([p[7], p[8]]);
            let height = u16::from_be_bytes([p[9], p[10]]);
            let mut buf = Vec::with_capacity(data_len.min(2 * 1024 * 1024));
            buf.extend_from_slice(&p[11..]);
            self.objects.insert(
                object_id,
                PgsObjectBuf {
                    width,
                    height,
                    expected_len: data_len,
                    rle_data: buf,
                },
            );
        } else if let Some(obj) = self.objects.get_mut(&object_id)
            && obj.rle_data.len().saturating_add(p.len() - 4) <= 4 * 1024 * 1024
        {
            obj.rle_data.extend_from_slice(&p[4..]);
        }
    }

    fn commit_display_set(&mut self, pts_secs: f64) -> Option<PgsDisplayEvent> {
        let comp = self.composition.take()?;
        if comp.objects.is_empty() {
            return Some(PgsDisplayEvent::Clear(pts_secs));
        }
        let palette = self.palettes.get(&comp.palette_id)?;

        // Composite single or dual PGS objects into a tight bounding box
        let mut resolved: Vec<(&PgsCompObject, &PgsObjectBuf)> = Vec::new();
        for co in &comp.objects {
            if let Some(obj) = self.objects.get(&co.object_id)
                && obj.width > 0
                && obj.height > 0
            {
                resolved.push((co, obj));
            }
        }
        if resolved.is_empty() {
            return Some(PgsDisplayEvent::Clear(pts_secs));
        }

        if resolved.len() == 1 {
            let (co, obj) = resolved[0];
            let bgra = decode_pgs_rle_bgra(
                &obj.rle_data,
                usize::from(obj.width),
                usize::from(obj.height),
                palette,
            )?;
            return Some(PgsDisplayEvent::Show(PgsBitmapCue {
                start_secs: pts_secs,
                end_secs: pts_secs + 6.0,
                video_w: comp.video_w.max(1),
                video_h: comp.video_h.max(1),
                x: co.x,
                y: co.y,
                width: obj.width,
                height: obj.height,
                bgra,
            }));
        }

        // Multi-object composition (e.g., bilingual top + bottom PGS lines)
        let mut min_x = u16::MAX;
        let mut min_y = u16::MAX;
        let mut max_x = 0_u32;
        let mut max_y = 0_u32;
        for (co, obj) in &resolved {
            min_x = min_x.min(co.x);
            min_y = min_y.min(co.y);
            max_x = max_x.max(u32::from(co.x) + u32::from(obj.width));
            max_y = max_y.max(u32::from(co.y) + u32::from(obj.height));
        }
        let cw = max_x.saturating_sub(u32::from(min_x)) as usize;
        let ch = max_y.saturating_sub(u32::from(min_y)) as usize;
        if cw == 0 || ch == 0 || cw > MAX_PGS_DIM || ch > MAX_PGS_DIM || cw * ch > MAX_PGS_PIXELS {
            return None;
        }
        let mut canvas = vec![0_u8; cw * ch * 4];
        for (co, obj) in &resolved {
            let ow = usize::from(obj.width);
            let oh = usize::from(obj.height);
            let Some(sub_bgra) = decode_pgs_rle_bgra(&obj.rle_data, ow, oh, palette) else {
                continue;
            };
            let ox = usize::from(co.x.saturating_sub(min_x));
            let oy = usize::from(co.y.saturating_sub(min_y));
            for row in 0..oh {
                let src_row = row * ow * 4;
                let dst_row = ((oy + row) * cw + ox) * 4;
                for col in 0..ow {
                    let s = src_row + col * 4;
                    if sub_bgra[s + 3] != 0 {
                        let d = dst_row + col * 4;
                        canvas[d..d + 4].copy_from_slice(&sub_bgra[s..s + 4]);
                    }
                }
            }
        }

        Some(PgsDisplayEvent::Show(PgsBitmapCue {
            start_secs: pts_secs,
            end_secs: pts_secs + 6.0,
            video_w: comp.video_w.max(1),
            video_h: comp.video_h.max(1),
            x: min_x,
            y: min_y,
            width: cw as u16,
            height: ch as u16,
            bgra: canvas,
        }))
    }
}

/// Parses an entire standalone Blu-ray `.sup` file (`"PG"` 10-byte framed PGS segments) into timed cues.
#[must_use]
pub fn parse_sup_bytes(data: &[u8]) -> Vec<PgsBitmapCue> {
    let mut dec = PgsDecoder::new();
    let mut cues: Vec<PgsBitmapCue> = Vec::new();
    let mut pos = 0_usize;

    while pos + 13 <= data.len() {
        if &data[pos..pos + 2] != b"PG" {
            pos += 1;
            continue;
        }
        let pts_90k =
            u32::from_be_bytes([data[pos + 2], data[pos + 3], data[pos + 4], data[pos + 5]]);
        let seg_type = data[pos + 10];
        let seg_len = usize::from(u16::from_be_bytes([data[pos + 11], data[pos + 12]]));
        pos += 13;
        if pos + seg_len > data.len() {
            break;
        }
        let pts_secs = f64::from(pts_90k) / 90_000.0;
        if let Some(ev) = dec.feed_segment(pts_secs, seg_type, &data[pos..pos + seg_len]) {
            match ev {
                PgsDisplayEvent::Show(cue) => {
                    if let Some(prev) = cues.last_mut()
                        && prev.end_secs > cue.start_secs
                    {
                        prev.end_secs = cue.start_secs;
                    }
                    cues.push(cue);
                }
                PgsDisplayEvent::Clear(clear_secs) => {
                    if let Some(prev) = cues.last_mut()
                        && clear_secs > prev.start_secs
                    {
                        prev.end_secs = clear_secs;
                    }
                }
            }
        }
        pos += seg_len;
    }

    cues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_sup_seg(pts_secs: f64, seg_type: u8, payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(13 + payload.len());
        let pts_90k = (pts_secs * 90_000.0).round() as u32;
        v.extend_from_slice(b"PG");
        v.extend_from_slice(&pts_90k.to_be_bytes());
        v.extend_from_slice(&0_u32.to_be_bytes());
        v.push(seg_type);
        v.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn test_pgs_rle_decode_bt709_bgra_and_multi_segment_ods() -> Result<(), &'static str> {
        let mut dec = PgsDecoder::new();

        // 1. PCS: 1920x1080, Epoch Start (0x80), palette 0, 1 object (id=1 at x=640, y=900)
        let mut pcs = Vec::new();
        pcs.extend_from_slice(&1920_u16.to_be_bytes());
        pcs.extend_from_slice(&1080_u16.to_be_bytes());
        pcs.push(0x10); // frame rate
        pcs.extend_from_slice(&1_u16.to_be_bytes()); // comp_num
        pcs.push(0x80); // Epoch Start
        pcs.push(0x00); // palette update flag
        pcs.push(0x00); // palette id
        pcs.push(0x01); // 1 composition object
        pcs.extend_from_slice(&1_u16.to_be_bytes()); // object_id = 1
        pcs.push(0x00); // window_id
        pcs.push(0x00); // not cropped
        pcs.extend_from_slice(&640_u16.to_be_bytes()); // x
        pcs.extend_from_slice(&900_u16.to_be_bytes()); // y

        // 2. PDS: palette 0, entry 1 = pure white (Y=235, Cr=128, Cb=128, A=255)
        let pds = [0x00, 0x00, 0x01, 235, 128, 128, 255];

        // 3. Fragmented 2-part ODS (4x2 bitmap):
        //    Row 0: 2 transparent (0x00 0x02) + 2 white (0x00 0x82 0x01) + EOL (0x00 0x00)
        //    Row 1: 4 white (0x01 0x01 0x01 0x01) + EOL (0x00 0x00)
        let rle_part1 = [0x00, 0x02, 0x00, 0x82, 0x01, 0x00, 0x00];
        let rle_part2 = [0x01, 0x01, 0x01, 0x01, 0x00, 0x00];
        let total_data_len = 4 + rle_part1.len() + rle_part2.len();

        let mut ods1 = Vec::new();
        ods1.extend_from_slice(&1_u16.to_be_bytes()); // object_id
        ods1.push(0x00); // version
        ods1.push(0x80); // First-in-sequence
        ods1.push(((total_data_len >> 16) & 0xFF) as u8);
        ods1.push(((total_data_len >> 8) & 0xFF) as u8);
        ods1.push((total_data_len & 0xFF) as u8);
        ods1.extend_from_slice(&4_u16.to_be_bytes()); // width = 4
        ods1.extend_from_slice(&2_u16.to_be_bytes()); // height = 2
        ods1.extend_from_slice(&rle_part1);

        let mut ods2 = Vec::new();
        ods2.extend_from_slice(&1_u16.to_be_bytes());
        ods2.push(0x00);
        ods2.push(0x40); // Last-in-sequence
        ods2.extend_from_slice(&rle_part2);

        let _ = dec.feed_segment(12.5, SEG_PCS, &pcs);
        let _ = dec.feed_segment(12.5, SEG_PDS, &pds);
        let _ = dec.feed_segment(12.5, SEG_ODS, &ods1);
        let _ = dec.feed_segment(12.5, SEG_ODS, &ods2);
        let Some(PgsDisplayEvent::Show(cue)) = dec.feed_segment(12.5, SEG_END, &[]) else {
            return Err("Expected PgsDisplayEvent::Show on END segment");
        };

        if cue.width != 4 || cue.height != 2 || cue.x != 640 || cue.y != 900 {
            return Err("Decoded PGS geometry mismatch");
        }
        // Pixel (0,0) must be transparent; pixel (2,0) must be opaque white BGRA [255,255,255,255]
        if cue.bgra[3] != 0 || cue.bgra[2 * 4..2 * 4 + 4] != [255, 255, 255, 255] {
            return Err("Decoded PGS BT.709 BGRA pixel mismatch");
        }
        if cue.to_render_image().is_none() {
            return Err("Failed to construct zero-swizzle GPUI RenderImage from PGS cue");
        }

        // Verify .sup binary parser end-to-end (Show at 1.0s, Clear at 3.5s)
        let mut sup = Vec::new();
        sup.extend_from_slice(&build_sup_seg(1.0, SEG_PCS, &pcs));
        sup.extend_from_slice(&build_sup_seg(1.0, SEG_PDS, &pds));
        sup.extend_from_slice(&build_sup_seg(1.0, SEG_ODS, &ods1));
        sup.extend_from_slice(&build_sup_seg(1.0, SEG_ODS, &ods2));
        sup.extend_from_slice(&build_sup_seg(1.0, SEG_END, &[]));
        // Clear display set at 3.5s (num_objects = 0)
        let mut clear_pcs = vec![0_u8; 11];
        clear_pcs[0..2].copy_from_slice(&1920_u16.to_be_bytes());
        clear_pcs[2..4].copy_from_slice(&1080_u16.to_be_bytes());
        sup.extend_from_slice(&build_sup_seg(3.5, SEG_PCS, &clear_pcs));
        sup.extend_from_slice(&build_sup_seg(3.5, SEG_END, &[]));

        let cues = parse_sup_bytes(&sup);
        if cues.len() != 1
            || (cues[0].start_secs - 1.0).abs() > 0.01
            || (cues[0].end_secs - 3.5).abs() > 0.01
        {
            return Err("SUP binary stream timing mismatch");
        }
        Ok(())
    }
}
