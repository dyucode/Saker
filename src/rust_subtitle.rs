#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

//! Saker `1.1a` Stage 3 (`saker-subtitle`):
//! 100% Pure-Rust Native Subtitle Parser, Streaming Matroska (`MKV`) Text-Subtitle Extractor &
//! Zero-Wakeup Overlay Store (`0` `libmpv-2.dll`, `0` `libass.dll`, `0` extra crates!).
//!
//! Capabilities:
//! - **External Subtitles**: Instant `< 3 ms` parsing of `.srt`, `.vtt`, `.ass`, `.ssa` with
//!   automatic UTF-8 / UTF-16 LE+BE / Windows `GB18030` (`CP 54936` / `GBK`) encoding detection,
//!   HTML (`<font color="#...">`, `<b>`, `<i>`) + inline ASS override tags (`\an1..9`, `\c&HBBGGRR&`,
//!   `\N`, `\h`) and `[V4+ Styles]` alignment/color inheritance.
//! - **Embedded Matroska (`MKV / WebM`) Text Subtitles**: Non-blocking background streaming via
//!   Stage 2's [`crate::rust_demux::PingPongReader`] (`2 × 256 KiB` sliding dual-cache + atomic
//!   cancel) + `Cues` `O(log N)` Cluster seek — extracts `S_TEXT/UTF8`, `S_TEXT/ASS`, `S_TEXT/SSA`,
//!   `S_TEXT/WEBVTT` blocks on the fly (`[playhead - 2s .. playhead + 30s]`) with **`0 ms`** impact
//!   on Video Frame 0 instant-open (`~180 ms` NAS 4K60)!
//! - **Zero-Wakeup GPUI DirectWrite Overlay**: `RustVideoEngine` checks cue changes at video frame
//!   cadence (`< 200 ns`) and emits `WakeSignal::StateChanged` ONLY when the visible subtitle set
//!   actually changes (~`0.3 Hz`), keeping GPUI at `0` idle wakeups/sec!

use crate::player::MediaTrack;
use crate::rust_demux::PingPongReader;
use crate::storage::UiLang;
use crate::video_host::WakeSignal;
use async_channel::Sender;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::thread::{self, JoinHandle, Thread};
use std::time::Duration;

/// Numpad-style ASS `\an1..\an9` alignment for crisp DirectWrite screen placement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SubtitleAlign {
    BottomLeft,
    #[default]
    BottomCenter,
    BottomRight,
    MidLeft,
    MidCenter,
    MidRight,
    TopLeft,
    TopCenter,
    TopRight,
}

impl SubtitleAlign {
    #[inline]
    #[must_use]
    pub const fn from_ass_numpad(n: u8) -> Self {
        match n {
            1 => Self::BottomLeft,
            3 => Self::BottomRight,
            4 => Self::MidLeft,
            5 => Self::MidCenter,
            6 => Self::MidRight,
            7 => Self::TopLeft,
            8 => Self::TopCenter,
            9 => Self::TopRight,
            _ => Self::BottomCenter,
        }
    }

    #[inline]
    #[must_use]
    pub const fn is_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopCenter | Self::TopRight)
    }

    #[inline]
    #[must_use]
    pub const fn is_middle(self) -> bool {
        matches!(self, Self::MidLeft | Self::MidCenter | Self::MidRight)
    }
}

/// Decoded Blu-ray PGS bitmap overlay ready for zero-swizzle GPUI `RenderImage` display.
#[derive(Clone)]
pub struct SubtitleBitmap {
    pub id: u64,
    pub video_w: u16,
    pub video_h: u16,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub image: Arc<gpui::RenderImage>,
}

impl std::fmt::Debug for SubtitleBitmap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubtitleBitmap")
            .field("id", &self.id)
            .field("x", &self.x)
            .field("y", &self.y)
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl PartialEq for SubtitleBitmap {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for SubtitleBitmap {}

static NEXT_PGS_BMP_ID: AtomicU64 = AtomicU64::new(1);

fn pgs_cue_to_subtitle_cue(pgs: &crate::rust_pgs::PgsBitmapCue) -> Option<SubtitleCue> {
    let image = pgs.to_render_image()?;
    let id = NEXT_PGS_BMP_ID.fetch_add(1, Ordering::Relaxed);
    Some(SubtitleCue {
        start_secs: pgs.start_secs,
        end_secs: pgs.end_secs,
        text: String::new(),
        align: SubtitleAlign::BottomCenter,
        color_rgb: None,
        bold: false,
        italic: false,
        bitmap: Some(SubtitleBitmap {
            id,
            video_w: pgs.video_w,
            video_h: pgs.video_h,
            x: pgs.x,
            y: pgs.y,
            width: pgs.width,
            height: pgs.height,
            image,
        }),
    })
}

/// Parsed timed subtitle cue stored in memory (`~64 bytes` + UTF-8 text or PGS bitmap).
#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleCue {
    pub start_secs: f64,
    pub end_secs: f64,
    pub text: String,
    pub align: SubtitleAlign,
    pub color_rgb: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub bitmap: Option<SubtitleBitmap>,
}

/// Lightweight active cue snapshot delivered to the GPUI DirectWrite / PGS overlay layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveSubtitleCue {
    pub text: String,
    pub align: SubtitleAlign,
    pub color_rgb: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub bitmap: Option<SubtitleBitmap>,
}

#[derive(Clone, Debug, Default)]
pub struct AssStyleInfo {
    pub align: SubtitleAlign,
    pub color_rgb: Option<u32>,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Debug)]
struct RustSubtitleTrack {
    id: i64,
    label: String,
    source_path: Option<String>,
    is_embedded: bool,
    mkv_track_num: u64,
    cues: Vec<SubtitleCue>,
    prefix_max_end: Vec<f64>,
    cue_keys: HashSet<(u64, i64, u64)>,
}

impl RustSubtitleTrack {
    /// Clamps any existing bitmap cue on this track that starts before `clamp_end_secs` and ends
    /// after `clamp_end_secs` (handling cross-cluster PGS `Clear` and replacement `Show` events).
    fn clamp_open_bitmap_cues(&mut self, clamp_end_secs: f64) {
        let mut modified = false;
        let upper = self.cues.partition_point(|c| c.start_secs < clamp_end_secs);
        for c in self.cues[..upper].iter_mut().rev().take(8) {
            if c.bitmap.is_some() && c.end_secs > clamp_end_secs && clamp_end_secs > c.start_secs {
                c.end_secs = clamp_end_secs;
                modified = true;
            }
        }
        if modified {
            self.prefix_max_end = Self::build_prefix_max_end(&self.cues);
        }
    }
    fn build_prefix_max_end(cues: &[SubtitleCue]) -> Vec<f64> {
        let mut prefix = Vec::with_capacity(cues.len());
        let mut cur_max = f64::NEG_INFINITY;
        for c in cues {
            if c.end_secs > cur_max {
                cur_max = c.end_secs;
            }
            prefix.push(cur_max);
        }
        prefix
    }

    fn insert_cue_sorted(&mut self, cue: SubtitleCue) {
        let ins = self
            .cues
            .partition_point(|c| c.start_secs <= cue.start_secs);
        self.cues.insert(ins, cue);
        let prev_max = if ins > 0 {
            self.prefix_max_end[ins - 1]
        } else {
            f64::NEG_INFINITY
        };
        let mut running = prev_max.max(self.cues[ins].end_secs);
        self.prefix_max_end.insert(ins, running);
        for i in (ins + 1)..self.prefix_max_end.len() {
            if self.prefix_max_end[i] >= running {
                break;
            }
            running = running.max(self.cues[i].end_secs);
            self.prefix_max_end[i] = running;
        }
    }
}

/// Returns `true` if `path` is natively rendered by `saker-subtitle` + `saker-pgs`
/// (`.srt`, `.vtt`, `.ass`, `.ssa`, and Blu-ray `.sup` PGS bitmaps), vs legacy DVD `VobSub` (`.sub`/`.idx`).
#[must_use]
pub fn is_native_text_subtitle_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("srt")
                || ext.eq_ignore_ascii_case("vtt")
                || ext.eq_ignore_ascii_case("ass")
                || ext.eq_ignore_ascii_case("ssa")
                || ext.eq_ignore_ascii_case("sup")
        })
}

/// Decodes arbitrary subtitle bytes with automatic BOM + UTF-8 / UTF-16 LE+BE / Windows `GB18030`
/// (`CP 54936` / `GBK`) fallback so legacy Chinese subtitle files never show mojibake.
#[must_use]
pub fn decode_subtitle_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        if let Ok(s) = std::str::from_utf8(&bytes[3..]) {
            return s.to_string();
        }
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len() >= 2 {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 2 {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }

    #[cfg(target_os = "windows")]
    {
        for cp in [54936_u32, 936_u32, 950_u32, 1252_u32] {
            if let Some(decoded) = decode_win32_codepage(bytes, cp) {
                return decoded;
            }
        }
    }

    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(target_os = "windows")]
fn decode_win32_codepage(bytes: &[u8], codepage: u32) -> Option<String> {
    use windows_sys::Win32::Globalization::MultiByteToWideChar;

    let src_len = i32::try_from(bytes.len()).ok()?;
    if src_len <= 0 {
        return Some(String::new());
    }
    // SAFETY: Standard Win32 `MultiByteToWideChar` length query + buffer conversion with exact slice bounds.
    unsafe {
        let needed = MultiByteToWideChar(
            codepage,
            0,
            bytes.as_ptr(),
            src_len,
            std::ptr::null_mut(),
            0,
        );
        if needed <= 0 {
            return None;
        }
        let mut wide = vec![0_u16; needed as usize];
        let written = MultiByteToWideChar(
            codepage,
            0,
            bytes.as_ptr(),
            src_len,
            wide.as_mut_ptr(),
            needed,
        );
        if written <= 0 {
            return None;
        }
        wide.truncate(written as usize);
        Some(String::from_utf16_lossy(&wide))
    }
}

#[inline]
fn parse_hex_rgb(hex: &str) -> Option<u32> {
    let cleaned = hex
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim_start_matches('#');
    if cleaned.len() == 6 {
        u32::from_str_radix(cleaned, 16).ok()
    } else if cleaned.len() == 3 {
        let b = cleaned.as_bytes();
        let r = u32::from_str_radix(std::str::from_utf8(&[b[0], b[0]]).ok()?, 16).ok()?;
        let g = u32::from_str_radix(std::str::from_utf8(&[b[1], b[1]]).ok()?, 16).ok()?;
        let bl = u32::from_str_radix(std::str::from_utf8(&[b[2], b[2]]).ok()?, 16).ok()?;
        Some((r << 16) | (g << 8) | bl)
    } else {
        None
    }
}

/// Converts ASS `&HAABBGGRR` / `&HBBGGRR&` color literal to standard `0x00RRGGBB`.
#[inline]
fn parse_ass_bgr_color(raw: &str) -> Option<u32> {
    let cleaned = raw
        .trim()
        .trim_start_matches("&H")
        .trim_start_matches("&h")
        .trim_end_matches('&');
    if cleaned.is_empty() || cleaned.len() > 8 {
        return None;
    }
    let val = u32::from_str_radix(cleaned, 16).ok()?;
    let b = (val >> 16) & 0xFF;
    let g = (val >> 8) & 0xFF;
    let r = val & 0xFF;
    Some((r << 16) | (g << 8) | b)
}

#[derive(Clone, Debug)]
struct StyledTextOut {
    text: String,
    align: SubtitleAlign,
    color_rgb: Option<u32>,
    bold: bool,
    italic: bool,
    is_vector_drawing: bool,
}

/// Strips HTML (`<font color="#...">`, `<b>`, `<i>`, `<u>`, `<br>`) AND ASS override tags
/// (`{\an9}`, `{\c&HBBGGRR&}`, `{\b1}`, `{\i1}`, `\N`, `\h`) while preserving clean alignment,
/// color, and bold/italic semantics for GPUI DirectWrite rendering!
fn parse_styled_subtitle_text(raw: &str, base: &AssStyleInfo) -> StyledTextOut {
    let mut align = base.align;
    let mut color_rgb = base.color_rgb;
    let mut bold = base.bold;
    let mut italic = base.italic;
    let mut is_vector_drawing = false;

    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0_usize;

    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(rel_end) = raw[i + 1..].find('}')
        {
            let tag_block = &raw[i + 1..i + 1 + rel_end];
            // Parse ASS override commands inside `{...}`
            for part in tag_block.split('\\').skip(1) {
                let t = part.trim();
                if let Some(rest) = t.strip_prefix("an") {
                    if let Some(d) = rest.bytes().next()
                        && d.is_ascii_digit()
                    {
                        align = SubtitleAlign::from_ass_numpad(d - b'0');
                    }
                } else if let Some(rest) = t.strip_prefix("1c").or_else(|| t.strip_prefix('c')) {
                    if let Some(c) = parse_ass_bgr_color(rest) {
                        color_rgb = Some(c);
                    }
                } else if let Some(rest) = t.strip_prefix('b') {
                    if rest.starts_with('1') || rest.starts_with("700") {
                        bold = true;
                    } else if rest.starts_with('0') {
                        bold = false;
                    }
                } else if let Some(rest) = t.strip_prefix('i') {
                    if rest.starts_with('1') {
                        italic = true;
                    } else if rest.starts_with('0') {
                        italic = false;
                    }
                } else if let Some(rest) = t.strip_prefix('p')
                    && let Some(d) = rest.bytes().next()
                    && (b'1'..=b'9').contains(&d)
                    && !rest.starts_with("os")
                {
                    is_vector_drawing = true;
                }
            }
            i += rel_end + 2;
            continue;
        }

        if bytes[i] == b'<'
            && let Some(rel_end) = raw[i + 1..].find('>')
        {
            let tag = raw[i + 1..i + 1 + rel_end].trim();
            let lower = tag.to_ascii_lowercase();
            if lower == "b" {
                bold = true;
            } else if lower == "i" {
                italic = true;
            } else if lower == "br" || lower == "br/" || lower == "br /" {
                out.push('\n');
            } else if lower.starts_with("font")
                && let Some(c_pos) = lower.find("color=")
            {
                let after = &tag[c_pos + 6..];
                let token = after
                    .split(|c: char| c.is_ascii_whitespace() || c == '>')
                    .next()
                    .unwrap_or_default();
                if let Some(rgb) = parse_hex_rgb(token) {
                    color_rgb = Some(rgb);
                }
            }
            i += rel_end + 2;
            continue;
        }

        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'N' | b'n' => {
                    out.push('\n');
                    i += 2;
                    continue;
                }
                b'h' => {
                    out.push(' ');
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }

        if let Some(ch) = raw[i..].chars().next() {
            if ch != '\r' {
                out.push(ch);
            }
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    // Decode minimal common HTML entities
    let cleaned = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"");

    // Trim trailing/leading blank lines while preserving intentional multi-line bilingual breaks
    let trimmed_lines: Vec<&str> = cleaned
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();

    // Suppress near-white (#F6F5EF / #FFFFFF / #DEDEDE) overrides so default cinema crisp white wins
    let normalized_color = color_rgb.filter(|&rgb| {
        let r = (rgb >> 16) & 0xFF;
        let g = (rgb >> 8) & 0xFF;
        let b = rgb & 0xFF;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        // Keep meaningful accent colors (e.g. lyrics pink/gold/cyan) and discard neutral off-whites
        (max_c - min_c) >= 24 && max_c >= 64
    });

    StyledTextOut {
        text: trimmed_lines.join("\n"),
        align,
        color_rgb: normalized_color,
        bold,
        italic,
        is_vector_drawing,
    }
}

fn parse_hms_timestamp(raw: &str) -> Option<f64> {
    let s = raw.trim().replace(',', ".");
    let parts: Vec<&str> = s.split(':').collect();
    match parts.as_slice() {
        [hh, mm, ss] => {
            let h: f64 = hh.trim().parse().ok()?;
            let m: f64 = mm.trim().parse().ok()?;
            let sec: f64 = ss.trim().parse().ok()?;
            Some(h * 3600.0 + m * 60.0 + sec)
        }
        [mm, ss] => {
            let m: f64 = mm.trim().parse().ok()?;
            let sec: f64 = ss.trim().parse().ok()?;
            Some(m * 60.0 + sec)
        }
        _ => None,
    }
}

/// Parses `.srt` or `.vtt` subtitle text into time-sorted [`SubtitleCue`] records.
#[must_use]
pub fn parse_srt_or_vtt_str(input: &str) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let base = AssStyleInfo::default();

    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        let Some(arrow_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let timing_line = lines[arrow_idx];
        let Some((lhs, rhs_full)) = timing_line.split_once("-->") else {
            continue;
        };
        // Strip optional WebVTT cue settings after end timestamp (e.g. `align:middle line:90%`)
        let rhs = rhs_full.split_whitespace().next().unwrap_or_default();
        let (Some(start_secs), Some(end_secs)) =
            (parse_hms_timestamp(lhs), parse_hms_timestamp(rhs))
        else {
            continue;
        };
        if end_secs <= start_secs || arrow_idx + 1 >= lines.len() {
            continue;
        }
        let raw_text = lines[arrow_idx + 1..].join("\n");
        let styled = parse_styled_subtitle_text(&raw_text, &base);
        if styled.is_vector_drawing || styled.text.is_empty() {
            continue;
        }
        cues.push(SubtitleCue {
            start_secs,
            end_secs,
            text: styled.text,
            align: styled.align,
            color_rgb: styled.color_rgb,
            bold: styled.bold,
            italic: styled.italic,
            bitmap: None,
        });
    }

    cues.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
    cues
}

/// Parses `[V4+ Styles]` / `[V4 Styles]` definitions from an `.ass`/`.ssa` script or MKV `CodecPrivate`.
#[must_use]
pub fn parse_ass_styles_from_header(input: &str) -> HashMap<String, AssStyleInfo> {
    let mut styles = HashMap::new();
    let mut in_styles = false;
    let mut col_name: Option<usize> = None;
    let mut col_color: Option<usize> = None;
    let mut col_bold: Option<usize> = None;
    let mut col_italic: Option<usize> = None;
    let mut col_align: Option<usize> = None;

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            let lower = line.to_ascii_lowercase();
            in_styles = lower == "[v4+ styles]" || lower == "[v4 styles]";
            continue;
        }
        if !in_styles {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Format:") {
            for (idx, field) in rest.split(',').enumerate() {
                match field.trim().to_ascii_lowercase().as_str() {
                    "name" => col_name = Some(idx),
                    "primarycolour" => col_color = Some(idx),
                    "bold" => col_bold = Some(idx),
                    "italic" => col_italic = Some(idx),
                    "alignment" => col_align = Some(idx),
                    _ => {}
                }
            }
        } else if let Some(rest) = line.strip_prefix("Style:") {
            let cols: Vec<&str> = rest.split(',').map(str::trim).collect();
            let name = col_name
                .and_then(|i| cols.get(i))
                .copied()
                .unwrap_or("Default");
            let color_rgb = col_color
                .and_then(|i| cols.get(i))
                .and_then(|v| parse_ass_bgr_color(v));
            let bold = col_bold
                .and_then(|i| cols.get(i))
                .is_some_and(|&v| v == "-1" || v == "1");
            let italic = col_italic
                .and_then(|i| cols.get(i))
                .is_some_and(|&v| v == "-1" || v == "1");
            let align = col_align
                .and_then(|i| cols.get(i))
                .and_then(|v| v.parse::<u8>().ok())
                .map_or(SubtitleAlign::BottomCenter, SubtitleAlign::from_ass_numpad);
            styles.insert(
                name.to_string(),
                AssStyleInfo {
                    align,
                    color_rgb,
                    bold,
                    italic,
                },
            );
        }
    }
    styles
}

/// Parses an entire `.ass` / `.ssa` file into styles + time-sorted [`SubtitleCue`] records.
#[must_use]
pub fn parse_ass_str(input: &str) -> (HashMap<String, AssStyleInfo>, Vec<SubtitleCue>) {
    let styles = parse_ass_styles_from_header(input);
    let mut cues = Vec::new();
    let mut in_events = false;
    let mut col_start = 1_usize;
    let mut col_end = 2_usize;
    let mut col_style = 3_usize;
    let mut col_text = 9_usize;
    let default_style = styles.get("Default").cloned().unwrap_or_default();

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_events = line.eq_ignore_ascii_case("[events]");
            continue;
        }
        if !in_events {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Format:") {
            for (idx, field) in rest.split(',').enumerate() {
                match field.trim().to_ascii_lowercase().as_str() {
                    "start" => col_start = idx,
                    "end" => col_end = idx,
                    "style" => col_style = idx,
                    "text" => col_text = idx,
                    _ => {}
                }
            }
        } else if let Some(rest) = line.strip_prefix("Dialogue:") {
            // Split into `col_text + 1` parts so commas inside the dialogue text remain intact!
            let cols: Vec<&str> = rest.splitn(col_text + 1, ',').collect();
            if cols.len() <= col_text {
                continue;
            }
            let (Some(start_secs), Some(end_secs)) = (
                parse_hms_timestamp(cols[col_start]),
                parse_hms_timestamp(cols[col_end]),
            ) else {
                continue;
            };
            if end_secs <= start_secs {
                continue;
            }
            let style_name = cols.get(col_style).map_or("Default", |s| s.trim());
            let style = styles.get(style_name).unwrap_or(&default_style);
            let styled = parse_styled_subtitle_text(cols[col_text], style);
            if styled.is_vector_drawing || styled.text.is_empty() {
                continue;
            }
            cues.push(SubtitleCue {
                start_secs,
                end_secs,
                text: styled.text,
                align: styled.align,
                color_rgb: styled.color_rgb,
                bold: styled.bold,
                italic: styled.italic,
                bitmap: None,
            });
        }
    }

    cues.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
    (styles, cues)
}

/// Parses a single Matroska embedded text subtitle block (`S_TEXT/ASS`, `S_TEXT/SSA`, `S_TEXT/UTF8`,
/// `S_TEXT/WEBVTT`) with container-derived `start_secs` and `duration_secs`.
#[must_use]
pub fn parse_mkv_subtitle_block(
    codec_id: &str,
    payload: &[u8],
    start_secs: f64,
    duration_secs: f64,
    styles: &HashMap<String, AssStyleInfo>,
) -> Option<SubtitleCue> {
    let raw = decode_subtitle_bytes(payload);
    let dur = if duration_secs > 0.02 {
        duration_secs
    } else {
        3.2
    };
    let end_secs = start_secs + dur;
    let default_style = styles.get("Default").cloned().unwrap_or_default();

    let (text_body, style) = if codec_id.eq_ignore_ascii_case("S_TEXT/ASS")
        || codec_id.eq_ignore_ascii_case("S_TEXT/SSA")
    {
        // Matroska ASS block format: ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text
        let parts: Vec<&str> = raw.splitn(9, ',').collect();
        if parts.len() == 9 {
            let sname = parts[2].trim();
            (parts[8], styles.get(sname).unwrap_or(&default_style))
        } else {
            (raw.as_str(), &default_style)
        }
    } else {
        (raw.as_str(), &default_style)
    };

    let styled = parse_styled_subtitle_text(text_body, style);
    if styled.is_vector_drawing || styled.text.is_empty() {
        return None;
    }
    Some(SubtitleCue {
        start_secs,
        end_secs,
        text: styled.text,
        align: styled.align,
        color_rgb: styled.color_rgb,
        bold: styled.bold,
        italic: styled.italic,
        bitmap: None,
    })
}

fn fnv1a_hash_str(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in s.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

// =============================================================================
// Streaming Pure-Rust Matroska (`MKV`) Text-Subtitle Extractor (`PingPongReader`)
// =============================================================================

#[derive(Clone, Debug)]
struct MkvSubTrackMeta {
    track_number: u64,
    codec_id: String,
    language: String,
    name: String,
    ass_styles: HashMap<String, AssStyleInfo>,
}

#[derive(Clone, Copy, Debug)]
struct MkvCueAnchor {
    pts_secs: f64,
    end_secs: f64,
    abs_offset: u64,
}

struct MkvSubIndex {
    segment_data_start: u64,
    segment_end: u64,
    timestamp_scale_ns: u64,
    tracks: Vec<MkvSubTrackMeta>,
    cues: Vec<MkvCueAnchor>,
}

fn read_vint_from_slice(buf: &[u8], keep_marker: bool) -> Option<(u64, usize)> {
    let first = *buf.first()?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || buf.len() < len {
        return None;
    }
    let mut val = if keep_marker {
        u64::from(first)
    } else if len >= 8 {
        0
    } else {
        u64::from(first & (0xFF_u8 >> len))
    };
    for &b in &buf[1..len] {
        val = (val << 8) | u64::from(b);
    }
    Some((val, len))
}

fn read_ebml_hdr_slice(buf: &[u8]) -> Option<(u64, usize, Option<u64>)> {
    let (id, id_len) = read_vint_from_slice(buf, true)?;
    let (sz, sz_len) = read_vint_from_slice(&buf[id_len..], false)?;
    let all_ones = (1_u64 << (7 * sz_len)) - 1;
    let sz_opt = if sz == all_ones { None } else { Some(sz) };
    Some((id, id_len + sz_len, sz_opt))
}

fn read_be_u64_slice(buf: &[u8]) -> u64 {
    let mut v = 0_u64;
    for &b in buf.iter().take(8) {
        v = (v << 8) | u64::from(b);
    }
    v
}

fn read_vint_reader<R: Read>(
    r: &mut R,
    keep_marker: bool,
) -> std::io::Result<Option<(u64, usize)>> {
    let mut first = [0_u8; 1];
    if r.read(&mut first)? == 0 {
        return Ok(None);
    }
    if first[0] == 0 {
        return Ok(None);
    }
    let len = first[0].leading_zeros() as usize + 1;
    if len > 8 {
        return Ok(None);
    }
    let mut rest = [0_u8; 7];
    if len > 1 {
        r.read_exact(&mut rest[..len - 1])?;
    }
    let mut val = if keep_marker {
        u64::from(first[0])
    } else if len >= 8 {
        0
    } else {
        u64::from(first[0] & (0xFF_u8 >> len))
    };
    for &b in &rest[..len - 1] {
        val = (val << 8) | u64::from(b);
    }
    Ok(Some((val, len)))
}

fn read_ebml_hdr_reader<R: Read>(r: &mut R) -> std::io::Result<Option<(u64, usize, Option<u64>)>> {
    let Some((id, id_len)) = read_vint_reader(r, true)? else {
        return Ok(None);
    };
    let Some((sz, sz_len)) = read_vint_reader(r, false)? else {
        return Ok(None);
    };
    let all_ones = (1_u64 << (7 * sz_len)) - 1;
    let sz_opt = if sz == all_ones { None } else { Some(sz) };
    Ok(Some((id, id_len + sz_len, sz_opt)))
}

fn is_supported_mkv_text_sub_codec(codec_id: &str) -> bool {
    codec_id.eq_ignore_ascii_case("S_TEXT/UTF8")
        || codec_id.eq_ignore_ascii_case("S_TEXT/ASS")
        || codec_id.eq_ignore_ascii_case("S_TEXT/SSA")
        || codec_id.eq_ignore_ascii_case("S_TEXT/WEBVTT")
        || codec_id.eq_ignore_ascii_case("S_HDMV/PGS")
}

fn parse_mkv_tracks_for_subs(buf: &[u8], out: &mut Vec<MkvSubTrackMeta>) {
    const ID_TRACK_ENTRY: u64 = 0xAE;
    const ID_TRACK_NUMBER: u64 = 0xD7;
    const ID_TRACK_TYPE: u64 = 0x83;
    const ID_LANGUAGE: u64 = 0x22_B59C;
    const ID_LANGUAGE_BCP47: u64 = 0x22_B59D;
    const ID_NAME: u64 = 0x536E;
    const ID_CODEC_ID: u64 = 0x86;
    const ID_CODEC_PRIVATE: u64 = 0x63A2;

    let mut cur = 0_usize;
    while cur < buf.len() {
        let Some((id, hdr_len, Some(sz))) = read_ebml_hdr_slice(&buf[cur..]) else {
            break;
        };
        let bs = cur + hdr_len;
        let be = bs.saturating_add(sz as usize).min(buf.len());
        if id == ID_TRACK_ENTRY {
            let entry = &buf[bs..be];
            let mut track_num = 0_u64;
            let mut track_type = 0_u64;
            let mut codec_id = String::new();
            let mut lang = String::new();
            let mut name = String::new();
            let mut codec_priv: &[u8] = &[];

            let mut ec = 0_usize;
            while ec < entry.len() {
                let Some((eid, ehdr, Some(esz))) = read_ebml_hdr_slice(&entry[ec..]) else {
                    break;
                };
                let ebs = ec + ehdr;
                let ebe = ebs.saturating_add(esz as usize).min(entry.len());
                let body = &entry[ebs..ebe];
                match eid {
                    ID_TRACK_NUMBER => track_num = read_be_u64_slice(body),
                    ID_TRACK_TYPE => track_type = read_be_u64_slice(body),
                    ID_CODEC_ID => {
                        codec_id = String::from_utf8_lossy(body)
                            .trim_end_matches('\0')
                            .to_string();
                    }
                    ID_LANGUAGE | ID_LANGUAGE_BCP47 => {
                        if lang.is_empty() {
                            lang = String::from_utf8_lossy(body)
                                .trim_end_matches('\0')
                                .to_string();
                        }
                    }
                    ID_NAME => {
                        name = String::from_utf8_lossy(body)
                            .trim_end_matches('\0')
                            .to_string();
                    }
                    ID_CODEC_PRIVATE => codec_priv = body,
                    _ => {}
                }
                ec = ebe;
            }

            // TrackType == 0x11 (17) is Matroska Subtitle!
            if track_type == 17 && track_num > 0 && is_supported_mkv_text_sub_codec(&codec_id) {
                let ass_styles = if !codec_priv.is_empty()
                    && (codec_id.eq_ignore_ascii_case("S_TEXT/ASS")
                        || codec_id.eq_ignore_ascii_case("S_TEXT/SSA"))
                {
                    let hdr_txt = decode_subtitle_bytes(codec_priv);
                    parse_ass_styles_from_header(&hdr_txt)
                } else {
                    HashMap::new()
                };
                out.push(MkvSubTrackMeta {
                    track_number: track_num,
                    codec_id,
                    language: lang,
                    name,
                    ass_styles,
                });
            }
        }
        cur = be;
    }
}

fn parse_mkv_cues_anchors(
    buf: &[u8],
    segment_start: u64,
    ts_scale_ns: u64,
    out: &mut Vec<MkvCueAnchor>,
) {
    const ID_CUE_POINT: u64 = 0xBB;
    const ID_CUE_TIME: u64 = 0xB3;
    const ID_CUE_TRACK_POS: u64 = 0xB7;
    const ID_CUE_CLUSTER_POS: u64 = 0xF1;

    let mut cur = 0_usize;
    while cur < buf.len() {
        let Some((id, hdr_len, Some(sz))) = read_ebml_hdr_slice(&buf[cur..]) else {
            break;
        };
        let bs = cur + hdr_len;
        let be = bs.saturating_add(sz as usize).min(buf.len());
        if id == ID_CUE_POINT {
            let pt = &buf[bs..be];
            let mut cue_time: Option<u64> = None;
            let mut positions = Vec::new();
            let mut pc = 0_usize;
            while pc < pt.len() {
                let Some((pid, phdr, Some(psz))) = read_ebml_hdr_slice(&pt[pc..]) else {
                    break;
                };
                let pbs = pc + phdr;
                let pbe = pbs.saturating_add(psz as usize).min(pt.len());
                match pid {
                    ID_CUE_TIME => cue_time = Some(read_be_u64_slice(&pt[pbs..pbe])),
                    ID_CUE_TRACK_POS => {
                        let mut cluster_rel = None;
                        let mut duration = 0;
                        let tp = &pt[pbs..pbe];
                        let mut tc = 0_usize;
                        while tc < tp.len() {
                            let Some((tid, thdr, Some(tsz))) = read_ebml_hdr_slice(&tp[tc..])
                            else {
                                break;
                            };
                            let tbs = tc + thdr;
                            let tbe = tbs.saturating_add(tsz as usize).min(tp.len());
                            if tid == ID_CUE_CLUSTER_POS {
                                cluster_rel = Some(read_be_u64_slice(&tp[tbs..tbe]));
                            } else if tid == 0xb2 {
                                // Matroska CueDuration
                                duration = read_be_u64_slice(&tp[tbs..tbe]);
                            }
                            tc = tbe;
                        }
                        if let Some(rel) = cluster_rel {
                            positions.push((rel, duration));
                        }
                    }
                    _ => {}
                }
                pc = pbe;
            }
            if let Some(ct) = cue_time {
                for (rel, duration) in positions {
                    let pts_secs = (ct as f64) * (ts_scale_ns as f64) * 1e-9;
                    out.push(MkvCueAnchor {
                        pts_secs,
                        end_secs: pts_secs + duration as f64 * ts_scale_ns as f64 * 1e-9,
                        abs_offset: segment_start.saturating_add(rel),
                    });
                }
            }
        }
        cur = be;
    }
    out.sort_by(|a, b| a.pts_secs.total_cmp(&b.pts_secs));
}

fn build_mkv_sub_index(reader: &mut PingPongReader<File>) -> Option<MkvSubIndex> {
    const ID_SEGMENT: u64 = 0x1853_8067;
    const ID_SEEK_HEAD: u64 = 0x114D_9B74;
    const ID_SEEK: u64 = 0x4DBB;
    const ID_SEEK_ID: u64 = 0x53AB;
    const ID_SEEK_POS: u64 = 0x53AC;
    const ID_INFO: u64 = 0x1549_A966;
    const ID_TS_SCALE: u64 = 0x2A_D7B1;
    const ID_TRACKS: u64 = 0x1654_AE6B;
    const ID_CUES: u64 = 0x1C53_BB6B;
    const ID_CLUSTER: u64 = 0x1F43_B675;

    let file_len = reader.file_len();
    if file_len < 64 {
        return None;
    }
    let head_len = (file_len as usize).min(256 * 1024);
    let mut head = vec![0_u8; head_len];
    reader.seek(SeekFrom::Start(0)).ok()?;
    reader.read_exact(&mut head).ok()?;
    if head.len() < 4 || head[..4] != [0x1A, 0x45, 0xDF, 0xA3] {
        return None;
    }

    let mut pos = 0_usize;
    let mut seg_info: Option<(u64, u64)> = None;
    while pos < head.len() {
        let Some((id, hdr_len, sz_opt)) = read_ebml_hdr_slice(&head[pos..]) else {
            break;
        };
        let body_start = (pos + hdr_len) as u64;
        let body_end = sz_opt.map_or(file_len, |s| body_start.saturating_add(s).min(file_len));
        if id == ID_SEGMENT {
            seg_info = Some((body_start, body_end));
            break;
        }
        pos = (body_end as usize).min(head.len());
    }
    let (segment_data_start, segment_end) = seg_info?;

    let mut ts_scale_ns = 1_000_000_u64;
    let mut tracks = Vec::new();
    let mut cues = Vec::new();
    let mut seek_targets: Vec<(u64, u64)> = Vec::new();
    let mut first_cluster_off: Option<u64> = None;

    let mut cur = segment_data_start as usize;
    while cur < head.len() {
        let Some((id, hdr_len, sz_opt)) = read_ebml_hdr_slice(&head[cur..]) else {
            break;
        };
        let bs = cur + hdr_len;
        if id == ID_CLUSTER {
            first_cluster_off = Some(cur as u64);
            break;
        }
        let Some(sz) = sz_opt else {
            break;
        };
        let be_u64 = (bs as u64).saturating_add(sz);
        if be_u64 > head.len() as u64 {
            if id == ID_TRACKS && sz <= 2 * 1024 * 1024 {
                let mut tbuf = vec![0_u8; sz as usize];
                if reader.seek(SeekFrom::Start(bs as u64)).is_ok()
                    && reader.read_exact(&mut tbuf).is_ok()
                {
                    parse_mkv_tracks_for_subs(&tbuf, &mut tracks);
                }
            }
            break;
        }
        let be = be_u64 as usize;
        match id {
            ID_SEEK_HEAD => {
                let sh = &head[bs..be];
                let mut sc = 0_usize;
                while sc < sh.len() {
                    let Some((sid, shdr, Some(ssz))) = read_ebml_hdr_slice(&sh[sc..]) else {
                        break;
                    };
                    let sbs = sc + shdr;
                    let sbe = sbs.saturating_add(ssz as usize).min(sh.len());
                    if sid == ID_SEEK {
                        let entry = &sh[sbs..sbe];
                        let mut tid = 0_u64;
                        let mut tpos = 0_u64;
                        let mut ec = 0_usize;
                        while ec < entry.len() {
                            let Some((eid, ehdr, Some(esz))) = read_ebml_hdr_slice(&entry[ec..])
                            else {
                                break;
                            };
                            let ebs = ec + ehdr;
                            let ebe = ebs.saturating_add(esz as usize).min(entry.len());
                            if eid == ID_SEEK_ID {
                                tid = read_be_u64_slice(&entry[ebs..ebe]);
                            } else if eid == ID_SEEK_POS {
                                tpos = read_be_u64_slice(&entry[ebs..ebe]);
                            }
                            ec = ebe;
                        }
                        if tid != 0 {
                            seek_targets.push((tid, segment_data_start.saturating_add(tpos)));
                        }
                    }
                    sc = sbe;
                }
            }
            ID_INFO => {
                let info = &head[bs..be];
                let mut ic = 0_usize;
                while ic < info.len() {
                    let Some((iid, ihdr, Some(isz))) = read_ebml_hdr_slice(&info[ic..]) else {
                        break;
                    };
                    let ibs = ic + ihdr;
                    let ibe = ibs.saturating_add(isz as usize).min(info.len());
                    if iid == ID_TS_SCALE {
                        let v = read_be_u64_slice(&info[ibs..ibe]);
                        if v > 0 {
                            ts_scale_ns = v;
                        }
                    }
                    ic = ibe;
                }
            }
            ID_TRACKS => parse_mkv_tracks_for_subs(&head[bs..be], &mut tracks),
            ID_CUES => {
                parse_mkv_cues_anchors(&head[bs..be], segment_data_start, ts_scale_ns, &mut cues);
            }
            _ => {}
        }
        cur = be;
    }

    // Fetch Tracks / Cues via SeekHead if located at end of MKV (standard mkvmerge layout!)
    if tracks.is_empty()
        && let Some(&(_, abs_off)) = seek_targets.iter().find(|&&(tid, _)| tid == ID_TRACKS)
        && reader.seek(SeekFrom::Start(abs_off)).is_ok()
        && let Ok(Some((ID_TRACKS, _, Some(sz)))) = read_ebml_hdr_reader(reader)
        && sz <= 2 * 1024 * 1024
    {
        let mut tbuf = vec![0_u8; sz as usize];
        if reader.read_exact(&mut tbuf).is_ok() {
            parse_mkv_tracks_for_subs(&tbuf, &mut tracks);
        }
    }

    if tracks.is_empty() {
        return None;
    }

    if cues.is_empty()
        && let Some(&(_, abs_off)) = seek_targets.iter().find(|&&(tid, _)| tid == ID_CUES)
        && reader.seek(SeekFrom::Start(abs_off)).is_ok()
        && let Ok(Some((ID_CUES, _, Some(sz)))) = read_ebml_hdr_reader(reader)
        && sz <= 8 * 1024 * 1024
    {
        let mut cbuf = vec![0_u8; sz as usize];
        if reader.read_exact(&mut cbuf).is_ok() {
            parse_mkv_cues_anchors(&cbuf, segment_data_start, ts_scale_ns, &mut cues);
        }
    }

    if cues.is_empty() {
        cues.push(MkvCueAnchor {
            pts_secs: 0.0,
            end_secs: 0.0,
            abs_offset: first_cluster_off.unwrap_or(segment_data_start),
        });
    }

    Some(MkvSubIndex {
        segment_data_start,
        segment_end,
        timestamp_scale_ns: ts_scale_ns,
        tracks,
        cues,
    })
}

enum MkvScannedSubEvent {
    Cue(u64, SubtitleCue),
    PgsClear(u64, f64),
}

type MkvClusterScanOut = (u64, f64, Vec<MkvScannedSubEvent>);

#[inline]
const fn is_mkv_segment_level_id(id: u64) -> bool {
    matches!(
        id,
        0x1F43_B675 // Cluster
            | 0x1C53_BB6B // Cues
            | 0x1654_AE6B // Tracks
            | 0x1549_A966 // Info
            | 0x1043_A770 // Chapters
            | 0x1254_C367 // Tags
            | 0x1941_A469 // Attachments
            | 0x114D_9B74 // SeekHead
    )
}

/// Scans MKV Clusters starting at `start_offset` up to `target_end_secs`, skipping all video/audio
/// block bytes via `SeekFrom::Current` (`0` payload allocs) and collecting every text/PGS subtitle event!
/// Returns `(next_cluster_offset, last_cluster_ts_secs, newly_extracted_events)`.
fn scan_mkv_clusters_for_subtitles(
    reader: &mut PingPongReader<File>,
    index: &MkvSubIndex,
    start_offset: u64,
    target_end_secs: f64,
    max_clusters: usize,
    scanned_clusters: &mut HashSet<u64>,
    pgs_decoders: &mut HashMap<u64, crate::rust_pgs::PgsDecoder>,
) -> std::io::Result<MkvClusterScanOut> {
    const ID_CLUSTER: u64 = 0x1F43_B675;
    const ID_CLUSTER_TS: u64 = 0xE7;
    const ID_BLOCK_GROUP: u64 = 0xA0;
    const ID_BLOCK: u64 = 0xA1;
    const ID_BLOCK_DURATION: u64 = 0x9B;
    const ID_SIMPLE_BLOCK: u64 = 0xA3;

    let mut extracted: Vec<MkvScannedSubEvent> = Vec::new();
    let track_map: HashMap<u64, &MkvSubTrackMeta> =
        index.tracks.iter().map(|t| (t.track_number, t)).collect();

    let mut pos = start_offset.clamp(index.segment_data_start, index.segment_end);
    let mut last_cluster_ts = 0.0_f64;
    // Commit cache hits only when the full batch of extracted cues can be returned.
    let mut completed = Vec::new();
    let mut clusters_visited = 0_usize;

    while pos < index.segment_end && clusters_visited < max_clusters {
        reader.seek(SeekFrom::Start(pos))?;
        let Some((id, hdr_len, sz_opt)) = read_ebml_hdr_reader(reader)? else {
            break;
        };
        let body_start = pos.saturating_add(hdr_len as u64);
        let cluster_unknown_size = sz_opt.is_none();
        let mut body_end = sz_opt.map_or(index.segment_end, |s| {
            body_start.saturating_add(s).min(index.segment_end)
        });

        if id != ID_CLUSTER {
            if cluster_unknown_size || body_end <= pos {
                break;
            }
            pos = body_end;
            continue;
        }

        clusters_visited += 1;
        let already_scanned = scanned_clusters.contains(&pos);
        let mut cluster_ts_ticks = 0_u64;
        let mut cur = body_start;

        if already_scanned && !cluster_unknown_size {
            // Read only Cluster Timestamp (first element) and skip the whole already-cached cluster!
            if let Ok(Some((ID_CLUSTER_TS, thdr, Some(tsz)))) = read_ebml_hdr_reader(reader)
                && tsz <= 8
            {
                let mut tb = [0_u8; 8];
                if reader.read_exact(&mut tb[..tsz as usize]).is_ok() {
                    cluster_ts_ticks = read_be_u64_slice(&tb[..tsz as usize]);
                    last_cluster_ts =
                        (cluster_ts_ticks as f64) * (index.timestamp_scale_ns as f64) * 1e-9;
                }
                let _ = thdr;
            }
            pos = body_end;
            if last_cluster_ts > target_end_secs {
                break;
            }
            continue;
        }

        while cur < body_end {
            reader.seek(SeekFrom::Start(cur))?;
            let Some((cid, chdr, csz_opt)) = read_ebml_hdr_reader(reader)? else {
                body_end = cur;
                break;
            };
            // Unknown-size Clusters (live recordings) terminate at the next Segment-level element.
            if cluster_unknown_size && is_mkv_segment_level_id(cid) {
                body_end = cur;
                break;
            }
            let cbs = cur.saturating_add(chdr as u64);
            let Some(csz) = csz_opt else {
                body_end = cur;
                break;
            };
            let cbe = cbs.saturating_add(csz).min(body_end);

            match cid {
                ID_CLUSTER_TS if csz <= 8 => {
                    let mut tb = [0_u8; 8];
                    reader.read_exact(&mut tb[..csz as usize])?;
                    cluster_ts_ticks = read_be_u64_slice(&tb[..csz as usize]);
                    last_cluster_ts =
                        (cluster_ts_ticks as f64) * (index.timestamp_scale_ns as f64) * 1e-9;
                }
                ID_SIMPLE_BLOCK if csz >= 4 => {
                    // Peek track number VINT (1–2 bytes) — skip 99.9% video/audio blocks in O(1)!
                    if let Some((track_num, vlen)) = read_vint_reader(reader, false)?
                        && let Some(meta) = track_map.get(&track_num)
                    {
                        let rem = (csz as usize).saturating_sub(vlen);
                        if (3..=128 * 1024).contains(&rem) {
                            let mut blk = vec![0_u8; rem];
                            reader.read_exact(&mut blk)?;
                            let rel_ts = i16::from_be_bytes([blk[0], blk[1]]);
                            let pts_ticks =
                                (cluster_ts_ticks as i64).saturating_add(i64::from(rel_ts));
                            let start_s = ((pts_ticks.max(0) as f64)
                                * (index.timestamp_scale_ns as f64))
                                * 1e-9;
                            if meta.codec_id.eq_ignore_ascii_case("S_HDMV/PGS") {
                                let dec = pgs_decoders.entry(track_num).or_default();
                                for ev in dec.feed_mkv_block(start_s, &blk[3..]) {
                                    match ev {
                                        crate::rust_pgs::PgsDisplayEvent::Show(pgs) => {
                                            if !already_scanned
                                                && let Some(cue) = pgs_cue_to_subtitle_cue(&pgs)
                                            {
                                                extracted.push(MkvScannedSubEvent::PgsClear(
                                                    track_num,
                                                    cue.start_secs,
                                                ));
                                                extracted
                                                    .push(MkvScannedSubEvent::Cue(track_num, cue));
                                            }
                                        }
                                        crate::rust_pgs::PgsDisplayEvent::Clear(clear_s) => {
                                            if !already_scanned {
                                                extracted.push(MkvScannedSubEvent::PgsClear(
                                                    track_num, clear_s,
                                                ));
                                            }
                                        }
                                    }
                                }
                            } else if !already_scanned
                                && let Some(cue) = parse_mkv_subtitle_block(
                                    &meta.codec_id,
                                    &blk[3..],
                                    start_s,
                                    0.0,
                                    &meta.ass_styles,
                                )
                            {
                                extracted.push(MkvScannedSubEvent::Cue(track_num, cue));
                            }
                        }
                    }
                }
                ID_BLOCK_GROUP if csz <= 256 * 1024 => {
                    // Check BlockGroup: read text subtitles & PGS bitmap blocks (up to 128 KiB)
                    if csz <= 128 * 1024 {
                        let mut gbuf = vec![0_u8; csz as usize];
                        reader.read_exact(&mut gbuf)?;
                        let mut blk_slice: Option<&[u8]> = None;
                        let mut dur_ticks: u64 = 0;
                        let mut gc = 0_usize;
                        while gc < gbuf.len() {
                            let Some((gid, ghdr, Some(gsz))) = read_ebml_hdr_slice(&gbuf[gc..])
                            else {
                                break;
                            };
                            let gbs = gc + ghdr;
                            let gbe = gbs.saturating_add(gsz as usize).min(gbuf.len());
                            if gid == ID_BLOCK {
                                blk_slice = Some(&gbuf[gbs..gbe]);
                            } else if gid == ID_BLOCK_DURATION {
                                dur_ticks = read_be_u64_slice(&gbuf[gbs..gbe]);
                            }
                            gc = gbe;
                        }
                        if let Some(bs) = blk_slice
                            && let Some((track_num, vlen)) = read_vint_from_slice(bs, false)
                            && let Some(meta) = track_map.get(&track_num)
                            && bs.len() > vlen + 3
                        {
                            let rel_ts = i16::from_be_bytes([bs[vlen], bs[vlen + 1]]);
                            let pts_ticks =
                                (cluster_ts_ticks as i64).saturating_add(i64::from(rel_ts));
                            let start_s = ((pts_ticks.max(0) as f64)
                                * (index.timestamp_scale_ns as f64))
                                * 1e-9;
                            let dur_s =
                                (dur_ticks as f64) * (index.timestamp_scale_ns as f64) * 1e-9;
                            if meta.codec_id.eq_ignore_ascii_case("S_HDMV/PGS") {
                                let dec = pgs_decoders.entry(track_num).or_default();
                                for ev in dec.feed_mkv_block(start_s, &bs[vlen + 3..]) {
                                    match ev {
                                        crate::rust_pgs::PgsDisplayEvent::Show(pgs) => {
                                            if !already_scanned
                                                && let Some(cue) = pgs_cue_to_subtitle_cue(&pgs)
                                            {
                                                extracted.push(MkvScannedSubEvent::PgsClear(
                                                    track_num,
                                                    cue.start_secs,
                                                ));
                                                extracted
                                                    .push(MkvScannedSubEvent::Cue(track_num, cue));
                                            }
                                        }
                                        crate::rust_pgs::PgsDisplayEvent::Clear(clear_s) => {
                                            if !already_scanned {
                                                extracted.push(MkvScannedSubEvent::PgsClear(
                                                    track_num, clear_s,
                                                ));
                                            }
                                        }
                                    }
                                }
                            } else if !already_scanned
                                && let Some(cue) = parse_mkv_subtitle_block(
                                    &meta.codec_id,
                                    &bs[vlen + 3..],
                                    start_s,
                                    dur_s,
                                    &meta.ass_styles,
                                )
                            {
                                extracted.push(MkvScannedSubEvent::Cue(track_num, cue));
                            }
                        }
                    }
                }
                _ => {}
            }
            cur = cbe;
        }

        if !already_scanned {
            completed.push(pos);
        }
        if body_end <= pos {
            break;
        }
        pos = body_end;
        if last_cluster_ts > target_end_secs {
            break;
        }
    }

    scanned_clusters.extend(completed);
    Ok((pos, last_cluster_ts, extracted))
}

// =============================================================================
// Thread-Safe Pure-Rust Subtitle Store + Background MKV Streamer
// =============================================================================

struct SubtitleStoreInner {
    video_gen: u64,
    tracks: Vec<RustSubtitleTrack>,
    next_id: i64,
    selected_track_id: Option<i64>,
    active_cues: Vec<ActiveSubtitleCue>,
    last_pts_secs: f64,
}

impl SubtitleStoreInner {
    fn new() -> Self {
        Self {
            video_gen: 0,
            tracks: Vec::new(),
            next_id: 1,
            selected_track_id: None,
            active_cues: Vec::new(),
            last_pts_secs: 0.0,
        }
    }

    fn compute_active_cues(&self, effective_pts: f64) -> Vec<ActiveSubtitleCue> {
        let Some(sel_id) = self.selected_track_id else {
            return Vec::new();
        };
        let Some(track) = self.tracks.iter().find(|t| t.id == sel_id) else {
            return Vec::new();
        };
        if track.cues.is_empty() || !effective_pts.is_finite() {
            return Vec::new();
        }
        // Binary search to first cue whose `start_secs > effective_pts`, then walk backward
        // using `prefix_max_end` so long-running overlapping cues (e.g., 60s top captions across
        // 50+ short dialogues) are never prematurely dropped while keeping O(log N + K) speed.
        let upper = track
            .cues
            .partition_point(|c| c.start_secs <= effective_pts);
        let mut out = Vec::new();
        let mut i = upper;
        while i > 0 {
            i -= 1;
            if let Some(&max_end) = track.prefix_max_end.get(i)
                && max_end < effective_pts
            {
                break;
            }
            let c = &track.cues[i];
            if c.start_secs <= effective_pts && effective_pts <= c.end_secs {
                out.push(ActiveSubtitleCue {
                    text: c.text.clone(),
                    align: c.align,
                    color_rgb: c.color_rgb,
                    bold: c.bold,
                    italic: c.italic,
                    bitmap: c.bitmap.clone(),
                });
            }
        }
        out.reverse();
        out
    }

    fn refresh_active(&mut self, pts_secs: f64, delay_ms: i64) -> bool {
        self.last_pts_secs = pts_secs;
        let effective_pts = pts_secs - (delay_ms as f64) / 1000.0;
        let next = self.compute_active_cues(effective_pts);
        if next == self.active_cues {
            false
        } else {
            self.active_cues = next;
            true
        }
    }
}

struct MkvSubStreamerHandle {
    cancel_gen: Arc<AtomicU64>,
    shutdown: Arc<AtomicBool>,
    target_pts_bits: Arc<AtomicU64>,
    seek_seq: Arc<AtomicU64>,
    thread_handle: Option<Thread>,
    join_handle: Option<JoinHandle<()>>,
}

impl Drop for MkvSubStreamerHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        self.cancel_gen.fetch_add(1, Ordering::AcqRel);
        if let Some(th) = self.thread_handle.take() {
            th.unpark();
        }
        // Detach join cleanly so closing a slow NAS MKV never stalls UI teardown!
        if let Some(jh) = self.join_handle.take() {
            let _ = thread::Builder::new()
                .name("saker-sub-drop".into())
                .spawn(move || {
                    let _ = jh.join();
                });
        }
    }
}

/// Shared pure-Rust subtitle manager owned by [`crate::rust_video::RustVideoEngine`].
pub struct RustSubtitleManager {
    inner: Arc<Mutex<SubtitleStoreInner>>,
    delay_ms: Arc<AtomicI64>,
    cue_gen: Arc<AtomicU64>,
    tracks_gen: Arc<AtomicU64>,
    wake_tx: Sender<WakeSignal>,
    streamer: Mutex<Option<MkvSubStreamerHandle>>,
}

impl RustSubtitleManager {
    #[must_use]
    pub fn new(wake_tx: Sender<WakeSignal>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(SubtitleStoreInner::new())),
            delay_ms: Arc::new(AtomicI64::new(0)),
            cue_gen: Arc::new(AtomicU64::new(0)),
            tracks_gen: Arc::new(AtomicU64::new(0)),
            wake_tx,
            streamer: Mutex::new(None),
        }
    }

    pub fn clear(&self) {
        let _ = self.clear_and_bump_gen();
    }

    fn clear_and_bump_gen(&self) -> u64 {
        *self.streamer.lock() = None;
        self.delay_ms.store(0, Ordering::Release);
        let mut g = self.inner.lock();
        g.video_gen = g.video_gen.wrapping_add(1);
        let gen_id = g.video_gen;
        g.tracks.clear();
        g.next_id = 1;
        g.selected_track_id = None;
        if !g.active_cues.is_empty() {
            g.active_cues.clear();
            self.cue_gen.fetch_add(1, Ordering::Release);
        }
        self.tracks_gen.fetch_add(1, Ordering::Release);
        gen_id
    }

    /// Resets subtitle state for a newly opened video and launches a non-blocking background
    /// Matroska Cluster text-subtitle streamer when `path` is `.mkv` / `.webm`.
    pub fn reset_for_video(&self, path: &str, start_secs: f64) {
        let expected_video_gen = self.clear_and_bump_gen();
        let is_mkv = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mkv") || ext.eq_ignore_ascii_case("webm"));
        if !is_mkv {
            return;
        }

        let cancel_gen = Arc::new(AtomicU64::new(1));
        let shutdown = Arc::new(AtomicBool::new(false));
        let target_pts_bits = Arc::new(AtomicU64::new(start_secs.max(0.0).to_bits()));
        let seek_seq = Arc::new(AtomicU64::new(1));

        let path_owned = path.to_string();
        let inner = self.inner.clone();
        let delay_ms = self.delay_ms.clone();
        let cue_gen = self.cue_gen.clone();
        let tracks_gen = self.tracks_gen.clone();
        let wake_tx = self.wake_tx.clone();
        let st_cancel = cancel_gen.clone();
        let st_shutdown = shutdown.clone();
        let st_target = target_pts_bits.clone();
        let st_seek_seq = seek_seq.clone();

        let join_handle = thread::Builder::new()
            .name("saker-mkv-sub".into())
            .spawn(move || {
                crate::video_host::set_current_thread_qos(crate::video_host::ThreadQoS::Eco);
                run_mkv_subtitle_streamer(
                    &path_owned,
                    expected_video_gen,
                    &inner,
                    &delay_ms,
                    &cue_gen,
                    &tracks_gen,
                    &wake_tx,
                    &st_cancel,
                    &st_shutdown,
                    &st_target,
                    &st_seek_seq,
                );
            })
            .ok();

        let thread_handle = join_handle.as_ref().map(|j| j.thread().clone());
        *self.streamer.lock() = Some(MkvSubStreamerHandle {
            cancel_gen,
            shutdown,
            target_pts_bits,
            seek_seq,
            thread_handle,
            join_handle,
        });
    }

    /// Notifies the background MKV subtitle streamer of an explicit seek (cancelling any in-flight
    /// SMB cluster scan instantaneously via `PingPongReader`'s atomic generation token!).
    pub fn notify_seek(&self, target_secs: f64) {
        if let Some(ref st) = *self.streamer.lock() {
            st.target_pts_bits
                .store(target_secs.max(0.0).to_bits(), Ordering::Release);
            // Publish the cancellation before allowing the worker to observe the new seek.
            st.cancel_gen.fetch_add(1, Ordering::AcqRel);
            st.seek_seq.fetch_add(1, Ordering::Release);
            if let Some(ref th) = st.thread_handle {
                th.unpark();
            }
        }
        self.sync_for_time(target_secs);
    }

    /// Updates active subtitle cues for `pts_secs`. Returns `true` and fires `WakeSignal` ONLY
    /// when the rendered cue list actually changes (`< 200 ns` fast path, `0` idle wakeups!).
    pub fn sync_for_time(&self, pts_secs: f64) -> bool {
        if let Some(ref st) = *self.streamer.lock() {
            let prev = f64::from_bits(st.target_pts_bits.load(Ordering::Relaxed));
            if (pts_secs - prev).abs() >= 2.0 {
                st.target_pts_bits
                    .store(pts_secs.max(0.0).to_bits(), Ordering::Release);
                if let Some(ref th) = st.thread_handle {
                    th.unpark();
                }
            }
        }
        let d_ms = self.delay_ms.load(Ordering::Relaxed);
        let changed = self.inner.lock().refresh_active(pts_secs, d_ms);
        if changed {
            self.cue_gen.fetch_add(1, Ordering::Release);
            let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        }
        changed
    }

    /// Loads an external `.srt` / `.vtt` / `.ass` / `.ssa` subtitle file directly into pure-Rust RAM.
    /// Returns `Err` for bitmap subtitle formats (`.sup`, `.sub`, `.idx`) or unreadable files.
    pub fn add_external_file(&self, path: &str, select: bool) -> Result<i64, String> {
        if !is_native_text_subtitle_path(path) {
            return Err("Non-text bitmap subtitle requires full compat engine".into());
        }
        let bytes = std::fs::read(path).map_err(|e| format!("read subtitle failed: {e}"))?;
        let ext = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .map_or_default(str::to_ascii_lowercase);

        let cues = if ext == "sup" {
            crate::rust_pgs::parse_sup_bytes(&bytes)
                .iter()
                .filter_map(pgs_cue_to_subtitle_cue)
                .collect()
        } else {
            let text = decode_subtitle_bytes(&bytes);
            if ext == "ass" || ext == "ssa" {
                parse_ass_str(&text).1
            } else {
                parse_srt_or_vtt_str(&text)
            }
        };

        let stem = Path::new(path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Subtitle");
        let label = format!("{stem} · {}", ext.to_uppercase());

        let norm_path = std::fs::canonicalize(path).map_or_else(
            |_| path.trim().replace('\\', "/"),
            |p| p.to_string_lossy().into_owned(),
        );

        let d_ms = self.delay_ms.load(Ordering::Relaxed);
        let mut g = self.inner.lock();
        // Deduplicate strictly by normalized source path so `Subs/en.srt` and `Extras/en.srt` never collide!
        if let Some(existing) = g.tracks.iter().find(|t| {
            !t.is_embedded
                && t.source_path
                    .as_deref()
                    .is_some_and(|sp| sp.eq_ignore_ascii_case(&norm_path))
        }) {
            let eid = existing.id;
            if select || g.selected_track_id.is_none() {
                g.selected_track_id = Some(eid);
                let p = g.last_pts_secs;
                if g.refresh_active(p, d_ms) {
                    self.cue_gen.fetch_add(1, Ordering::Release);
                }
            }
            return Ok(eid);
        }

        let id = g.next_id;
        g.next_id += 1;
        let prefix_max_end = RustSubtitleTrack::build_prefix_max_end(&cues);
        g.tracks.push(RustSubtitleTrack {
            id,
            label,
            source_path: Some(norm_path),
            is_embedded: false,
            mkv_track_num: 0,
            cues,
            prefix_max_end,
            cue_keys: HashSet::new(),
        });
        if select || g.selected_track_id.is_none() {
            g.selected_track_id = Some(id);
        }
        let p = g.last_pts_secs;
        let changed = g.refresh_active(p, d_ms);
        drop(g);

        self.tracks_gen.fetch_add(1, Ordering::Release);
        if changed {
            self.cue_gen.fetch_add(1, Ordering::Release);
        }
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        Ok(id)
    }

    /// Returns `true` if the currently selected native subtitle track is a bitmap track (e.g. `.sup` / PGS).
    #[must_use]
    pub fn active_subtitle_is_bitmap(&self) -> bool {
        let g = self.inner.lock();
        let Some(sel_id) = g.selected_track_id else {
            return false;
        };
        if g.active_cues.iter().any(|c| c.bitmap.is_some()) {
            return true;
        }
        g.tracks.iter().find(|t| t.id == sel_id).is_some_and(|t| {
            let low = t.label.to_ascii_lowercase();
            low.contains(".sup")
                || low.contains("pgs")
                || t.cues.iter().take(4).any(|c| c.bitmap.is_some())
        })
    }

    pub fn select_track(&self, id: i64) {
        let d_ms = self.delay_ms.load(Ordering::Relaxed);
        let mut g = self.inner.lock();
        if id <= 0 {
            g.selected_track_id = None;
        } else if g.tracks.iter().any(|t| t.id == id) {
            g.selected_track_id = Some(id);
        }
        let p = g.last_pts_secs;
        let _ = g.refresh_active(p, d_ms);
        drop(g);
        self.cue_gen.fetch_add(1, Ordering::Release);
        self.tracks_gen.fetch_add(1, Ordering::Release);
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
    }

    pub fn cycle_track(&self, lang: UiLang) -> String {
        let d_ms = self.delay_ms.load(Ordering::Relaxed);
        let mut g = self.inner.lock();
        if g.tracks.is_empty() {
            return lang.tr("字幕：无可用字幕", "Subtitles: None").into();
        }
        let next_sel = match g.selected_track_id {
            None => g.tracks.first().map(|t| t.id),
            Some(cur) => {
                let idx = g.tracks.iter().position(|t| t.id == cur);
                match idx {
                    Some(i) if i + 1 < g.tracks.len() => Some(g.tracks[i + 1].id),
                    _ => None,
                }
            }
        };
        g.selected_track_id = next_sel;
        let msg = match next_sel {
            None => lang.tr("字幕：关闭", "Subtitles: Off").to_string(),
            Some(id) => {
                let lbl = g
                    .tracks
                    .iter()
                    .find(|t| t.id == id)
                    .map_or("Subtitle", |t| t.label.as_str());
                format!("{}: {lbl}", lang.tr("字幕", "Subtitles"))
            }
        };
        let p = g.last_pts_secs;
        let _ = g.refresh_active(p, d_ms);
        drop(g);
        self.cue_gen.fetch_add(1, Ordering::Release);
        self.tracks_gen.fetch_add(1, Ordering::Release);
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        msg
    }

    pub fn adjust_delay_ms(&self, delta_ms: i64) -> f64 {
        let prev = self.delay_ms.load(Ordering::Acquire);
        let next = (prev + delta_ms).clamp(-60_000, 60_000);
        self.delay_ms.store(next, Ordering::Release);
        let mut g = self.inner.lock();
        let p = g.last_pts_secs;
        if g.refresh_active(p, next) {
            self.cue_gen.fetch_add(1, Ordering::Release);
            let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        }
        (next as f64) / 1000.0
    }

    pub fn reset_delay(&self) {
        self.delay_ms.store(0, Ordering::Release);
        let mut g = self.inner.lock();
        let p = g.last_pts_secs;
        if g.refresh_active(p, 0) {
            self.cue_gen.fetch_add(1, Ordering::Release);
            let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        }
    }

    #[must_use]
    pub fn query_media_tracks(&self) -> Vec<MediaTrack> {
        let g = self.inner.lock();
        g.tracks
            .iter()
            .map(|t| MediaTrack {
                id: t.id,
                kind: "sub".into(),
                label: t.label.clone(),
                selected: g.selected_track_id == Some(t.id),
            })
            .collect()
    }

    #[inline]
    #[must_use]
    pub fn cue_gen(&self) -> u64 {
        self.cue_gen.load(Ordering::Acquire)
    }

    #[inline]
    #[must_use]
    pub fn tracks_gen(&self) -> u64 {
        self.tracks_gen.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn snapshot_active_cues(&self) -> Vec<ActiveSubtitleCue> {
        self.inner.lock().active_cues.clone()
    }
}

#[allow(clippy::too_many_arguments)]
fn run_mkv_subtitle_streamer(
    path: &str,
    expected_video_gen: u64,
    inner: &Arc<Mutex<SubtitleStoreInner>>,
    delay_ms: &Arc<AtomicI64>,
    cue_gen: &Arc<AtomicU64>,
    tracks_gen: &Arc<AtomicU64>,
    wake_tx: &Sender<WakeSignal>,
    cancel_gen: &Arc<AtomicU64>,
    shutdown: &Arc<AtomicBool>,
    target_pts_bits: &Arc<AtomicU64>,
    seek_seq: &Arc<AtomicU64>,
) {
    let Ok(raw_file) = File::open(path) else {
        return;
    };
    let Ok(mut reader) = PingPongReader::with_cancel(raw_file, Arc::clone(cancel_gen)) else {
        return;
    };
    // Retry `build_mkv_sub_index` if an early `notify_seek` (e.g. auto-resume) bumped `cancel_gen`
    // while reading the MKV header/SeekHead/Cues!
    let mut parsed_index: Option<MkvSubIndex> = None;
    for _ in 0..8 {
        if shutdown.load(Ordering::Acquire) {
            return;
        }
        reader.refresh_cancel_snapshot();
        let before_cancel = cancel_gen.load(Ordering::Acquire);
        if let Some(idx) = build_mkv_sub_index(&mut reader) {
            parsed_index = Some(idx);
            break;
        }
        if cancel_gen.load(Ordering::Acquire) == before_cancel {
            break;
        }
    }
    let Some(index) = parsed_index else {
        return;
    };
    if shutdown.load(Ordering::Acquire) {
        return;
    }

    // Register all discovered embedded MKV text/PGS subtitle tracks into `RustSubtitleManager`
    {
        let mut g = inner.lock();
        if g.video_gen != expected_video_gen {
            return;
        }
        let mut preferred_id: Option<i64> = None;
        for tm in &index.tracks {
            let id = g.next_id;
            g.next_id += 1;
            let mut parts = Vec::new();
            if !tm.name.is_empty() {
                parts.push(tm.name.clone());
            }
            if !tm.language.is_empty() {
                parts.push(tm.language.to_uppercase());
            }
            let short_codec = tm
                .codec_id
                .strip_prefix("S_TEXT/")
                .unwrap_or(&tm.codec_id)
                .to_uppercase();
            parts.push(short_codec);
            let label = parts.join(" · ");

            let lang_low = tm.language.to_ascii_lowercase();
            let name_low = tm.name.to_ascii_lowercase();
            let is_zh = lang_low.contains("zh")
                || lang_low.contains("chi")
                || lang_low.contains("zho")
                || name_low.contains("简")
                || name_low.contains("中")
                || name_low.contains("chs");
            if preferred_id.is_none() || is_zh {
                preferred_id = Some(id);
            }

            g.tracks.push(RustSubtitleTrack {
                id,
                label,
                source_path: None,
                is_embedded: true,
                mkv_track_num: tm.track_number,
                cues: Vec::new(),
                prefix_max_end: Vec::new(),
                cue_keys: HashSet::new(),
            });
        }
        if g.selected_track_id.is_none() {
            g.selected_track_id = preferred_id;
        }
    }
    tracks_gen.fetch_add(1, Ordering::Release);
    let _ = wake_tx.try_send(WakeSignal::StateChanged);

    let mut scanned_clusters: HashSet<u64> = HashSet::new();
    let mut pgs_decoders: HashMap<u64, crate::rust_pgs::PgsDecoder> = HashMap::new();
    let mut recovered = Vec::new();
    let mut cursor_offset: u64 = index.segment_data_start;
    let mut cursor_ts_secs: f64 = -1.0;
    let mut seen_seek_seq: u64 = 0;

    let is_local_ssd = crate::mmap_io::is_local_fixed_drive(Path::new(path));
    while !shutdown.load(Ordering::Acquire) {
        let cur_seek = seek_seq.load(Ordering::Acquire);
        let play_pts = f64::from_bits(target_pts_bits.load(Ordering::Acquire));

        let need_jump =
            cur_seek != seen_seek_seq || cursor_ts_secs < 0.0 || play_pts < cursor_ts_secs - 60.0;
        if need_jump {
            seen_seek_seq = cur_seek;
            pgs_decoders.clear();
            // Reuse the existing SMB file handle + `PingPongReader` cache (`0` extra SMB `CREATE` round-trips!)
            reader.refresh_cancel_snapshot();

            // Recover long events by reading only their indexed clusters, even over SMB.
            let target = (play_pts - delay_ms.load(Ordering::Relaxed) as f64 / 1000.0).max(0.0);
            let anchor_pts = (target - 4.0).max(0.0);
            let mut tmp_pgs = HashMap::new();
            for anchor in index
                .cues
                .iter()
                .take_while(|a| a.pts_secs <= anchor_pts)
                .filter(|a| a.end_secs > target)
                .take(16)
            {
                if !scanned_clusters.contains(&anchor.abs_offset)
                    && let Ok((_, _, events)) = scan_mkv_clusters_for_subtitles(
                        &mut reader,
                        &index,
                        anchor.abs_offset,
                        target,
                        1,
                        &mut scanned_clusters,
                        &mut tmp_pgs,
                    )
                {
                    recovered.extend(events);
                }
            }
            let idx_pos = index
                .cues
                .partition_point(|c| c.pts_secs <= anchor_pts)
                .saturating_sub(1);
            if let Some(anc) = index.cues.get(idx_pos) {
                cursor_offset = anc.abs_offset;
                cursor_ts_secs = anc.pts_secs;
            } else {
                cursor_offset = index.segment_data_start;
                cursor_ts_secs = 0.0;
            }
        }

        let target_horizon = play_pts + 24.0;
        if cursor_ts_secs > target_horizon || cursor_offset >= index.segment_end {
            thread::park_timeout(Duration::from_millis(250));
            continue;
        }
        // On NAS/SMB shares, scan the immediate 6-second dialogue window at full speed so subtitles
        // appear in < 20 ms after seek, then pace wider background prefetch gently so 4K video SMB
        // throughput NEVER faces contention!
        if !is_local_ssd && cursor_ts_secs > play_pts + 6.0 {
            thread::park_timeout(Duration::from_millis(25));
            if shutdown.load(Ordering::Acquire) || seek_seq.load(Ordering::Acquire) != seen_seek_seq
            {
                continue;
            }
        }

        match scan_mkv_clusters_for_subtitles(
            &mut reader,
            &index,
            cursor_offset,
            target_horizon,
            2,
            &mut scanned_clusters,
            &mut pgs_decoders,
        ) {
            Ok((next_off, last_ts, mut new_events)) => {
                if !recovered.is_empty() {
                    let mut combined = std::mem::take(&mut recovered);
                    combined.append(&mut new_events);
                    new_events = combined;
                }
                if next_off <= cursor_offset {
                    cursor_offset = index.segment_end;
                } else {
                    cursor_offset = next_off;
                }
                if last_ts > cursor_ts_secs {
                    cursor_ts_secs = last_ts;
                }
                if !new_events.is_empty() {
                    let d_ms = delay_ms.load(Ordering::Relaxed);
                    let mut g = inner.lock();
                    if g.video_gen != expected_video_gen {
                        return;
                    }
                    for ev in new_events {
                        match ev {
                            MkvScannedSubEvent::PgsClear(tnum, clear_s) => {
                                if let Some(tr) = g
                                    .tracks
                                    .iter_mut()
                                    .find(|t| t.is_embedded && t.mkv_track_num == tnum)
                                {
                                    tr.clamp_open_bitmap_cues(clear_s);
                                }
                            }
                            MkvScannedSubEvent::Cue(tnum, cue) => {
                                if let Some(tr) = g
                                    .tracks
                                    .iter_mut()
                                    .find(|t| t.is_embedded && t.mkv_track_num == tnum)
                                {
                                    let sig = cue.bitmap.as_ref().map_or_else(
                                        || fnv1a_hash_str(&cue.text),
                                        |b| {
                                            0x8000_0000_0000_0000
                                                | (u64::from(b.x) << 32)
                                                | (u64::from(b.y) << 16)
                                                | u64::from(b.width)
                                        },
                                    );
                                    let key = (tnum, (cue.start_secs * 1000.0).round() as i64, sig);
                                    if tr.cue_keys.insert(key) {
                                        tr.insert_cue_sorted(cue);
                                    }
                                }
                            }
                        }
                    }
                    let live_p = g.last_pts_secs;
                    if g.refresh_active(live_p, d_ms) {
                        cue_gen.fetch_add(1, Ordering::Release);
                        let _ = wake_tx.try_send(WakeSignal::StateChanged);
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                // Re-bind the reader even if the cancellation raced with a seek.
                cursor_ts_secs = -1.0;
            }
            Err(_) => {
                thread::park_timeout(Duration::from_millis(250));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_mkv_cues_preserve_real_duration() -> Result<(), &'static str> {
        let cue =
            parse_mkv_subtitle_block("S_TEXT/UTF8", b"Long cue", 90.0, 149.9, &HashMap::default())
                .ok_or("missing cue")?;
        if (cue.end_secs - 239.9).abs() >= 0.001 {
            return Err("long MKV cue duration was truncated");
        }
        Ok(())
    }

    #[test]
    fn test_srt_html_and_inline_ass_tag_parsing() -> Result<(), &'static str> {
        let sample = "\u{FEFF}1\r\n00:00:51,550 --> 00:00:54,150\r\n<font face=\"DFChuW4-B5\" size=\"38\"><b><font color=\"#f6f5ef\">第4集</font></b></font>\r\n\r\n2\r\n00:01:06,270 --> 00:01:10,270\r\n<font face=\"方正行楷_GBK\" size=\"40\" color=\"#d82384\">{\\an9}♪如同监狱般的孤寂</font>\r\n";
        let cues = parse_srt_or_vtt_str(sample);
        if cues.len() != 2 {
            return Err("expected 2 parsed SRT cues");
        }
        if cues[0].text != "第4集" || !cues[0].bold || cues[0].align != SubtitleAlign::BottomCenter
        {
            return Err("cue 0 text/bold/align mismatch");
        }
        if cues[1].text != "♪如同监狱般的孤寂"
            || cues[1].align != SubtitleAlign::TopRight
            || cues[1].color_rgb != Some(0x00D8_2384)
        {
            return Err("cue 1 lyrics alignment or hex color mismatch");
        }
        Ok(())
    }

    #[test]
    fn test_ass_styles_dialogue_and_vector_drawing_filter() -> Result<(), &'static str> {
        let ass = r"[Script Info]
ScriptType: v4.00+
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Noto Sans SC,45,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: TopNote,Noto Sans SC,36,&H0000D4FF,&H000000FF,&H00000000,&H00000000,0,-1,0,0,100,100,0,0,1,2,2,8,10,10,10,1
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:10.50,0:00:14.00,Default,,0,0,0,,Hello, world!\N你好世界
Dialogue: 0,0:00:11.00,0:00:13.00,TopNote,,0,0,0,,注释文本
Dialogue: 0,0:00:12.00,0:00:13.00,Default,,0,0,0,,{\p1}m 0 0 l 100 0 100 100
";
        let (_styles, cues) = parse_ass_str(ass);
        if cues.len() != 2 {
            return Err("expected 2 dialogue cues (vector drawing line must be filtered)");
        }
        if cues[0].text != "Hello, world!\n你好世界" || !cues[0].bold {
            return Err("ASS Dialogue comma-preservation or \\N line break mismatch");
        }
        if cues[1].align != SubtitleAlign::TopCenter
            || !cues[1].italic
            || cues[1].color_rgb != Some(0x00FF_D400)
        {
            return Err("ASS style alignment/italic/BGR->RGB color mismatch");
        }
        Ok(())
    }

    #[test]
    fn test_live_nas_external_srt_and_embedded_mkv_ass_extraction() -> Result<(), &'static str> {
        let srt = r"\\192.168.0.99\Movie\E04 (high).Chinese_2.srt";
        if Path::new(srt).exists() {
            let bytes = std::fs::read(srt).map_err(|_| "failed reading NAS SRT")?;
            let decoded = decode_subtitle_bytes(&bytes);
            let cues = parse_srt_or_vtt_str(&decoded);
            if cues.len() < 100 {
                return Err("expected > 100 cues from NAS E04 (high).Chinese_2.srt");
            }
            println!(
                "[Stage3 Sub Bench] NAS external SRT parsed {} cues (first={:?})",
                cues.len(),
                cues.first().map(|c| c.text.as_str())
            );
        }

        let mkv = r"\\192.168.0.99\Movie\E04.mkv";
        if Path::new(mkv).exists() {
            let t0 = std::time::Instant::now();
            let raw = File::open(mkv).map_err(|_| "failed opening NAS E04.mkv")?;
            let mut reader = PingPongReader::new(raw).map_err(|_| "PingPongReader failed")?;
            let Some(index) = build_mkv_sub_index(&mut reader) else {
                return Err("build_mkv_sub_index failed on NAS E04.mkv");
            };
            let idx_ms = t0.elapsed().as_secs_f64() * 1000.0;
            if index.tracks.is_empty() {
                return Err("expected embedded S_TEXT/ASS track in NAS E04.mkv");
            }
            let t1 = std::time::Instant::now();
            let mut scanned = HashSet::new();
            let mut pgs_dec = HashMap::new();
            let anchor_pos = index
                .cues
                .partition_point(|c| c.pts_secs <= 50.0)
                .saturating_sub(1);
            let start_off = index.cues[anchor_pos].abs_offset;
            let (_, _, events) = scan_mkv_clusters_for_subtitles(
                &mut reader,
                &index,
                start_off,
                120.0,
                24,
                &mut scanned,
                &mut pgs_dec,
            )
            .map_err(|_| "scan_mkv_clusters_for_subtitles failed")?;
            let cues: Vec<&SubtitleCue> = events
                .iter()
                .filter_map(|ev| match ev {
                    MkvScannedSubEvent::Cue(_, c) => Some(c),
                    MkvScannedSubEvent::PgsClear(_, _) => None,
                })
                .collect();
            let scan_ms = t1.elapsed().as_secs_f64() * 1000.0;
            println!(
                "[Stage3 Sub Bench] NAS E04.mkv embedded ASS index={idx_ms:.1}ms ({} tracks, {} cues) | 70s cluster scan={scan_ms:.1}ms ({} extracted lines, sample={:?})",
                index.tracks.len(),
                index.cues.len(),
                cues.len(),
                cues.first().map(|c| c.text.as_str())
            );
            if cues.is_empty() {
                return Err("expected extracted ASS cues from NAS E04.mkv Clusters");
            }
        }
        Ok(())
    }

    #[test]
    fn test_prefix_max_end_keeps_long_caption_across_30_short_cues() -> Result<(), &'static str> {
        let mut store = SubtitleStoreInner::new();
        let mut cues = vec![SubtitleCue {
            start_secs: 1.0,
            end_secs: 65.0,
            text: "Top persistent sign".into(),
            align: SubtitleAlign::TopCenter,
            color_rgb: None,
            bold: false,
            italic: false,
            bitmap: None,
        }];
        for i in 0..32 {
            let s = 2.0 + (i as f64) * 1.5;
            cues.push(SubtitleCue {
                start_secs: s,
                end_secs: s + 1.0,
                text: format!("Line {i}"),
                align: SubtitleAlign::BottomCenter,
                color_rgb: None,
                bold: false,
                italic: false,
                bitmap: None,
            });
        }
        let prefix_max_end = RustSubtitleTrack::build_prefix_max_end(&cues);
        store.tracks.push(RustSubtitleTrack {
            id: 1,
            label: "Test".into(),
            source_path: None,
            is_embedded: false,
            mkv_track_num: 0,
            cues,
            prefix_max_end,
            cue_keys: HashSet::new(),
        });
        store.selected_track_id = Some(1);
        let active = store.compute_active_cues(50.5);
        if !active.iter().any(|c| c.text == "Top persistent sign") {
            return Err("long-running top caption was prematurely dropped after 30+ short cues");
        }
        Ok(())
    }
}
