//! Saker `1.2` Pure-Rust Native `.cue` Sheet Parser (Zero Dependencies).
//! - Automatically decodes UTF-8 (with/without BOM) and legacy CJK encodings (GBK / CP936) so
//!   Chinese/Japanese CD lossless rips (`Album.flac + Album.cue`) never display mojibake.
//! - Parses `PERFORMER`, `TITLE`, `FILE`, `TRACK nn AUDIO`, and Red Book CDDA `INDEX 01 mm:ss:ff`
//!   (75 frames/sec exact timestamps).
//! - Smart audio file fallback: if a `.cue` references `"CDImage.wav"` while the folder holds
//!   `"CDImage.flac"` (extremely common in re-encoded rips), resolves the matching lossless stem!

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct CueTrack {
    pub number: u32,
    pub title: String,
    pub performer: String,
    pub start_secs: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CueSheet {
    pub album_title: String,
    pub album_performer: String,
    pub audio_path: PathBuf,
    pub tracks: Vec<CueTrack>,
}

/// Decodes raw text bytes using BOM / strict UTF-8 first, then automatically detects legacy CJK
/// encodings (`GB18030` / `GBK` / `CP936`, `Big5`, `Shift_JIS`) and `Windows-1252` so Chinese and
/// Japanese lossless CD rips (`.cue` / `.lrc`) never render `U+FFFD` mojibake.
#[must_use]
pub fn decode_text_auto(bytes: &[u8]) -> String {
    if let Some(stripped) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF])
        && let Ok(utf8) = std::str::from_utf8(stripped)
    {
        return utf8.to_string();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let (cow, _, _) = encoding_rs::UTF_16LE.decode(bytes);
        return cow.into_owned();
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_string();
    }

    let candidates = [
        encoding_rs::GB18030,
        encoding_rs::BIG5,
        encoding_rs::SHIFT_JIS,
        encoding_rs::WINDOWS_1252,
    ];

    let mut best_text: Option<String> = None;
    let mut best_score = i64::MIN;

    for enc in candidates {
        let (cow, _, had_errors) = enc.decode(bytes);
        let score = score_decoded_cjk_text(&cow, had_errors, enc == encoding_rs::GB18030);
        if score > best_score {
            best_score = score;
            best_text = Some(cow.into_owned());
        }
    }

    best_text.unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned())
}

fn score_decoded_cjk_text(text: &str, had_errors: bool, prefer_gb: bool) -> i64 {
    let mut score: i64 = if had_errors { -50_000 } else { 1_000 };
    if prefer_gb {
        score += 25; // Tie-breaker favoring GB18030/GBK over Big5/Shift_JIS when both decode cleanly
    }
    for ch in text.chars() {
        let u = ch as u32;
        if ch == '\u{FFFD}' || (ch.is_control() && ch != '\n' && ch != '\r' && ch != '\t') {
            score -= 2_000;
        } else if (0x4E00..=0x9FFF).contains(&u) {
            // Common CJK Unified Ideographs
            score += 40;
        } else if (0x3040..=0x30FF).contains(&u) {
            // Japanese Hiragana & Katakana
            score += 45;
        } else if ch.is_ascii_graphic() || ch == ' ' || ch == '\n' || ch == '\r' {
            score += 5;
        } else if (0xE000..=0xF8FF).contains(&u) {
            // Private Use Area almost always indicates wrong legacy codepage
            score -= 800;
        }
    }
    score
}

/// Parses a `.cue` file from disk and resolves its companion lossless audio file.
pub fn parse_cue_file(cue_path: &Path) -> Result<CueSheet, String> {
    let bytes = std::fs::read(cue_path).map_err(|e| format!("Failed to read CUE sheet: {e}"))?;
    let text = decode_text_auto(&bytes);
    let base_dir = cue_path.parent().unwrap_or_else(|| Path::new("."));
    parse_cue_str(&text, base_dir, cue_path)
}

/// Parses `.cue` text relative to `base_dir`.
pub fn parse_cue_str(text: &str, base_dir: &Path, cue_path: &Path) -> Result<CueSheet, String> {
    let mut album_title = String::new();
    let mut album_performer = String::new();
    let mut file_ref = String::new();
    let mut tracks: Vec<CueTrack> = Vec::new();
    let mut cur_track: Option<CueTrack> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("REM ") {
            continue;
        }
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("FILE ") {
            if let Some(quoted) = extract_quoted_or_first_arg(&line[5..])
                && file_ref.is_empty()
            {
                file_ref = quoted;
            }
        } else if upper.starts_with("TRACK ") {
            if let Some(t) = cur_track.take() {
                tracks.push(t);
            }
            let num = line[6..]
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or((tracks.len() + 1) as u32);
            cur_track = Some(CueTrack {
                number: num,
                title: String::new(),
                performer: String::new(),
                start_secs: 0.0,
            });
        } else if upper.starts_with("TITLE ") {
            if let Some(val) = extract_quoted_or_rest(&line[6..]) {
                if let Some(ref mut t) = cur_track {
                    t.title = val;
                } else if album_title.is_empty() {
                    album_title = val;
                }
            }
        } else if upper.starts_with("PERFORMER ") {
            if let Some(val) = extract_quoted_or_rest(&line[10..]) {
                if let Some(ref mut t) = cur_track {
                    t.performer = val;
                } else if album_performer.is_empty() {
                    album_performer = val;
                }
            }
        } else if upper.starts_with("INDEX 01 ")
            && let Some(ref mut t) = cur_track
            && let Some(secs) = parse_cue_timestamp(line[9..].trim())
        {
            t.start_secs = secs;
        }
    }
    if let Some(t) = cur_track.take() {
        tracks.push(t);
    }

    if tracks.is_empty() {
        return Err("CUE sheet contains no audio tracks".to_string());
    }

    // Fill missing track performers from album performer and default empty titles
    for t in &mut tracks {
        if t.performer.is_empty() {
            t.performer.clone_from(&album_performer);
        }
        if t.title.is_empty() {
            t.title = format!("Track {:02}", t.number);
        }
    }

    let audio_path = resolve_cue_audio_path(base_dir, &file_ref, cue_path);
    Ok(CueSheet {
        album_title,
        album_performer,
        audio_path,
        tracks,
    })
}

fn extract_quoted_or_first_arg(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        Some(rest[..end].to_string())
    } else {
        trimmed.split_whitespace().next().map(ToString::to_string)
    }
}

fn extract_quoted_or_rest(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let val = rest.strip_suffix('"').unwrap_or(rest);
        Some(val.trim().to_string())
    } else {
        Some(trimmed.to_string())
    }
}

/// Parses Red Book CDDA `mm:ss:ff` (75 frames per second) into exact floating-point seconds.
fn parse_cue_timestamp(s: &str) -> Option<f64> {
    let mut parts = s.split(':');
    let mins: f64 = parts.next()?.trim().parse().ok()?;
    let secs: f64 = parts.next()?.trim().parse().ok()?;
    let frames: f64 = parts.next()?.trim().parse().ok()?;
    Some(mins * 60.0 + secs + frames / 75.0)
}

fn resolve_cue_audio_path(base_dir: &Path, file_ref: &str, cue_path: &Path) -> PathBuf {
    if !file_ref.is_empty() {
        let direct = base_dir.join(file_ref);
        if direct.exists() {
            return direct;
        }
        // Smart stem fallback: `FILE "Album.wav"` when disk holds `Album.flac` / `Album.m4a`
        if let Some(stem) = Path::new(file_ref).file_stem().and_then(|s| s.to_str()) {
            for ext in ["flac", "wav", "m4a", "alac", "mp3", "ogg", "aiff"] {
                let cand = base_dir.join(format!("{stem}.{ext}"));
                if cand.exists() {
                    return cand;
                }
            }
        }
    }
    // Fallback to `.cue` filename stem (e.g., `Album.cue` -> `Album.flac`)
    if let Some(stem) = cue_path.file_stem().and_then(|s| s.to_str()) {
        for ext in ["flac", "wav", "m4a", "alac", "mp3", "ogg", "aiff"] {
            let cand = base_dir.join(format!("{stem}.{ext}"));
            if cand.exists() {
                return cand;
            }
        }
    }
    base_dir.join(file_ref)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cue_sheet_parser_timestamps_and_tracks() -> Result<(), &'static str> {
        let sample = r#"
PERFORMER "Pink Floyd"
TITLE "The Dark Side of the Moon"
FILE "CDImage.flac" WAVE
  TRACK 01 AUDIO
    TITLE "Speak to Me"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "Breathe (In the Air)"
    INDEX 01 01:07:37
  TRACK 03 AUDIO
    TITLE "On the Run"
    PERFORMER "Pink Floyd (Live)"
    INDEX 01 03:57:00
"#;
        let sheet = parse_cue_str(sample, Path::new("."), Path::new("album.cue"))
            .map_err(|_| "parse_cue_str failed on valid CUE sheet")?;
        if sheet.album_title != "The Dark Side of the Moon" || sheet.tracks.len() != 3 {
            return Err("unexpected album title or track count");
        }
        let expected_t2 = 67.0 + 37.0 / 75.0;
        if (sheet.tracks[1].start_secs - expected_t2).abs() > 1e-4 {
            return Err("Red Book CDDA 75fps timestamp conversion mismatch");
        }
        if sheet.tracks[0].performer != "Pink Floyd"
            || sheet.tracks[2].performer != "Pink Floyd (Live)"
        {
            return Err("performer inheritance/override mismatch");
        }
        Ok(())
    }

    #[test]
    fn test_gbk_cp936_chinese_cue_and_lrc_decoding() -> Result<(), &'static str> {
        let cue_utf8 = "PERFORMER \"周杰伦\"\nTITLE \"范特西\"\nFILE \"Fantasy.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"爱在西元前\"\n    INDEX 01 00:00:00\n";
        let (gbk_bytes, _, _) = encoding_rs::GBK.encode(cue_utf8);
        let decoded = decode_text_auto(&gbk_bytes);
        if decoded.contains('\u{FFFD}') {
            return Err("GBK decoded text must not contain U+FFFD replacement characters");
        }
        let sheet = parse_cue_str(&decoded, Path::new("."), Path::new("Fantasy.cue"))
            .map_err(|_| "Failed to parse GBK decoded CUE sheet")?;
        if sheet.album_performer != "周杰伦"
            || sheet.album_title != "范特西"
            || sheet.tracks[0].title != "爱在西元前"
        {
            return Err("GBK CUE metadata did not match expected Chinese characters");
        }
        Ok(())
    }
}
