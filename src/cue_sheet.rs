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
    pub audio_path: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CueSheet {
    pub album_title: String,
    pub album_performer: String,
    pub audio_path: PathBuf,
    pub tracks: Vec<CueTrack>,
}

impl CueSheet {
    /// Returns `true` when tracks reference more than one distinct backing audio file
    /// (e.g. EAC 1-file-per-track `.cue` rips rather than a single-image CD rip).
    #[must_use]
    pub fn is_multi_file(&self) -> bool {
        let Some(first) = self.tracks.first() else {
            return false;
        };
        let first_s = first.audio_path.to_string_lossy();
        self.tracks.iter().skip(1).any(|t| {
            !t.audio_path
                .to_string_lossy()
                .eq_ignore_ascii_case(&first_s)
        })
    }

    /// Returns the ordered deduplicated audio file list for multi-file `.cue` playlists.
    #[must_use]
    pub fn distinct_track_files(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::with_capacity(self.tracks.len());
        for t in &self.tracks {
            let p = t.audio_path.to_string_lossy().into_owned();
            if !p.is_empty() && !out.last().is_some_and(|prev| prev.eq_ignore_ascii_case(&p)) {
                out.push(p);
            }
        }
        out
    }
}

/// Decodes raw text bytes using UTF-8 first, falling back to Windows ANSI/GBK (`CP936`) so
/// legacy Chinese `.cue` and `.lrc` files render crisply without external crates.
#[must_use]
pub fn decode_text_auto(bytes: &[u8]) -> String {
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(utf8) = std::str::from_utf8(stripped) {
        return utf8.to_string();
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Globalization::MultiByteToWideChar;
        // Try GBK (936) first for CJK audio/lyrics rips, then system ACP (0)
        for cp in [936_u32, 0_u32] {
            // SAFETY: Read-only Win32 codepage conversion into a freshly allocated UTF-16 Vec.
            let needed = unsafe {
                MultiByteToWideChar(
                    cp,
                    0,
                    stripped.as_ptr(),
                    stripped.len() as i32,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if needed > 0 {
                let mut wide = vec![0_u16; needed as usize];
                // SAFETY: `wide` has exact capacity `needed`.
                let written = unsafe {
                    MultiByteToWideChar(
                        cp,
                        0,
                        stripped.as_ptr(),
                        stripped.len() as i32,
                        wide.as_mut_ptr(),
                        needed,
                    )
                };
                if written > 0 {
                    return String::from_utf16_lossy(&wide[..written as usize]);
                }
            }
        }
    }
    String::from_utf8_lossy(stripped).into_owned()
}

/// Parses a `.cue` file from disk and resolves its companion lossless audio file.
pub fn parse_cue_file(cue_path: &Path) -> Result<CueSheet, String> {
    let bytes = std::fs::read(cue_path).map_err(|e| format!("Failed to read CUE sheet: {e}"))?;
    let text = decode_text_auto(&bytes);
    let base_dir = cue_path.parent().unwrap_or_else(|| Path::new("."));
    parse_cue_str(&text, base_dir, cue_path)
}

#[inline]
fn strip_ascii_prefix_nocase<'a>(s: &'a str, prefix_ascii: &str) -> Option<&'a str> {
    let head = s.get(..prefix_ascii.len())?;
    head.eq_ignore_ascii_case(prefix_ascii)
        .then(|| &s[prefix_ascii.len()..])
}

/// Parses `.cue` text relative to `base_dir`.
pub fn parse_cue_str(text: &str, base_dir: &Path, cue_path: &Path) -> Result<CueSheet, String> {
    let mut album_title = String::new();
    let mut album_performer = String::new();
    let mut first_file_ref = String::new();
    let mut current_file_ref = String::new();
    let mut tracks: Vec<(CueTrack, String)> = Vec::new();
    let mut cur_track: Option<(CueTrack, String)> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || strip_ascii_prefix_nocase(line, "REM ").is_some() {
            continue;
        }
        if let Some(rest) = strip_ascii_prefix_nocase(line, "FILE ") {
            if let Some(quoted) = extract_quoted_or_first_arg(rest) {
                if first_file_ref.is_empty() {
                    first_file_ref.clone_from(&quoted);
                }
                current_file_ref = quoted;
            }
        } else if let Some(rest) = strip_ascii_prefix_nocase(line, "TRACK ") {
            if let Some(t) = cur_track.take() {
                tracks.push(t);
            }
            let num = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or((tracks.len() + 1) as u32);
            cur_track = Some((
                CueTrack {
                    number: num,
                    title: String::new(),
                    performer: String::new(),
                    start_secs: 0.0,
                    audio_path: PathBuf::new(),
                },
                current_file_ref.clone(),
            ));
        } else if let Some(rest) = strip_ascii_prefix_nocase(line, "TITLE ") {
            if let Some(val) = extract_quoted_or_rest(rest) {
                if let Some((ref mut t, _)) = cur_track {
                    t.title = val;
                } else if album_title.is_empty() {
                    album_title = val;
                }
            }
        } else if let Some(rest) = strip_ascii_prefix_nocase(line, "PERFORMER ") {
            if let Some(val) = extract_quoted_or_rest(rest) {
                if let Some((ref mut t, _)) = cur_track {
                    t.performer = val;
                } else if album_performer.is_empty() {
                    album_performer = val;
                }
            }
        } else if let Some(rest) = strip_ascii_prefix_nocase(line, "INDEX 01 ")
            && let Some((ref mut t, _)) = cur_track
            && let Some(secs) = parse_cue_timestamp(rest.trim())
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

    let primary_audio_path = resolve_cue_audio_path(base_dir, &first_file_ref, cue_path);
    let mut resolved_tracks = Vec::with_capacity(tracks.len());
    // Fill missing track performers from album performer, default empty titles, and resolve per-track FILE
    for (mut t, fref) in tracks {
        if t.performer.is_empty() {
            t.performer.clone_from(&album_performer);
        }
        if t.title.is_empty() {
            t.title = format!("Track {:02}", t.number);
        }
        t.audio_path = if fref.is_empty() || fref.eq_ignore_ascii_case(&first_file_ref) {
            primary_audio_path.clone()
        } else {
            resolve_cue_audio_path(base_dir, &fref, cue_path)
        };
        resolved_tracks.push(t);
    }

    let audio_path = resolved_tracks
        .first()
        .map_or_else(|| primary_audio_path.clone(), |t| t.audio_path.clone());
    Ok(CueSheet {
        album_title,
        album_performer,
        audio_path,
        tracks: resolved_tracks,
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
        if sheet.is_multi_file() {
            return Err("single-image CUE sheet wrongly flagged as multi-file");
        }
        Ok(())
    }

    #[test]
    fn test_multi_file_cue_sheet_per_track_paths() -> Result<(), &'static str> {
        let sample = r#"
PERFORMER "宇多田ヒカル"
TITLE "First Love"
FILE "01 - Automatic.flac" WAVE
  TRACK 01 AUDIO
    TITLE "Automatic"
    INDEX 01 00:00:00
FILE "02 - First Love.flac" WAVE
  TRACK 02 AUDIO
    TITLE "First Love"
    INDEX 01 00:00:00
"#;
        let sheet = parse_cue_str(sample, Path::new("album_dir"), Path::new("album.cue"))
            .map_err(|_| "multi-file CUE parse failed")?;
        if !sheet.is_multi_file() || sheet.distinct_track_files().len() != 2 {
            return Err("multi-file CUE sheet did not preserve distinct per-track audio paths");
        }
        Ok(())
    }
}
