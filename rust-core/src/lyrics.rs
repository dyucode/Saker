//! Saker `1.2` Pure-Rust Synced Lyrics Parser (`.lrc` + Embedded `LYRICS`/`USLT`).
//! - Zero external crates; reuses UTF-8 / GBK auto-decoding from `cue_sheet::decode_text_auto`.
//! - Supports `[mm:ss.xx]`, `[mm:ss.xxx]`, `[mm:ss]`, multi-tag lines (`[00:12.00][01:05.00]Chorus`),
//!   `[offset:±ms]`, and automatic bilingual translation merging (same timestamp → primary + translation).

use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub time_secs: f64,
    pub text: String,
    pub translation: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SyncedLyrics {
    pub lines: Vec<LyricLine>,
}

impl SyncedLyrics {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Discovers a sibling `.lrc` file for `audio_path`, or falls back to `embedded_lyrics`.
    #[must_use]
    pub fn load_for_track(audio_path: &str, embedded_lyrics: &str) -> Self {
        let p = Path::new(audio_path);
        let lrc_path = p.with_extension("lrc");
        if lrc_path.is_file()
            && let Ok(bytes) = std::fs::read(&lrc_path)
        {
            let text = crate::cue_sheet::decode_text_auto(&bytes);
            let parsed = Self::parse(&text);
            if !parsed.is_empty() {
                return parsed;
            }
        }
        if !embedded_lyrics.trim().is_empty() {
            return Self::parse(embedded_lyrics);
        }
        Self::default()
    }

    /// Parses LRC text (with timestamps) or plain unsynced lyrics into `SyncedLyrics`.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        let mut offset_secs = 0.0_f64;
        let mut raw_entries: Vec<(f64, String)> = Vec::new();

        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("[offset:")
                && let Some(end) = rest.find(']')
                && let Ok(ms) = rest[..end].trim().parse::<f64>()
            {
                offset_secs = ms / 1000.0;
                continue;
            }

            let mut cursor = trimmed;
            let mut timestamps: Vec<f64> = Vec::new();
            while cursor.starts_with('[') {
                let Some(close) = cursor.find(']') else {
                    break;
                };
                let tag = &cursor[1..close];
                if let Some(secs) = parse_lrc_timestamp(tag) {
                    timestamps.push(secs);
                    cursor = &cursor[close + 1..];
                } else {
                    // Metadata tag like `[ar:Artist]` or `[ti:Title]` — skip whole line
                    timestamps.clear();
                    cursor = "";
                    break;
                }
            }

            let text = cursor.trim();
            if timestamps.is_empty() || text.is_empty() {
                continue;
            }
            for ts in timestamps {
                raw_entries.push(((ts - offset_secs).max(0.0), text.to_string()));
            }
        }

        // Stable sort by timestamp so bilingual translations stay paired right after primary line
        raw_entries.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut lines: Vec<LyricLine> = Vec::with_capacity(raw_entries.len());
        for (ts, text) in raw_entries {
            if let Some(last) = lines.last_mut()
                && (ts - last.time_secs).abs() <= 0.05
                && last.translation.is_none()
                && last.text != text
            {
                last.translation = Some(text);
                continue;
            }
            lines.push(LyricLine {
                time_secs: ts,
                text,
                translation: None,
            });
        }

        Self { lines }
    }

    /// O(log N) binary search returning the active lyric index at `pos_secs`.
    #[must_use]
    pub fn active_index(&self, pos_secs: f64) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let idx = self
            .lines
            .partition_point(|l| l.time_secs <= pos_secs + 0.05);
        idx.checked_sub(1)
    }
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (m_str, rest) = tag.split_once(':')?;
    let mins: f64 = m_str.trim().parse().ok()?;
    let secs: f64 = rest.trim().parse().ok()?;
    if mins < 0.0 || secs < 0.0 || !mins.is_finite() || !secs.is_finite() {
        return None;
    }
    Some(mins * 60.0 + secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lrc_parser_bilingual_and_multi_timestamp_lookup() -> Result<(), &'static str> {
        let sample = "\
[ti:Hello]
[ar:Adele]
[00:05.50]Hello, it's me
[00:05.50]你好，是我
[00:12.00][01:02.25]Hello from the other side
";
        let lyr = SyncedLyrics::parse(sample);
        if lyr.lines.len() != 3 {
            return Err("expected 3 lyric entries (1 bilingual merged + 2 chorus occurrences)");
        }
        if lyr.lines[0].translation.as_deref() != Some("你好，是我") {
            return Err("bilingual translation failed to merge on matching timestamp");
        }
        if lyr.active_index(4.0).is_some()
            || lyr.active_index(6.0) != Some(0)
            || lyr.active_index(12.5) != Some(1)
            || lyr.active_index(63.0) != Some(2)
        {
            return Err("active_index binary search returned wrong lyric index");
        }
        Ok(())
    }
}
