//! Lightweight, zero-bloat persistence for Saker (`%LOCALAPPDATA%\Saker\`).
//! Stores recent playback history (with auto-resume timestamps) and minimal engine preferences.
//! Brand palette is locked strictly to Saker Darkroom Optical (`BRAND_DESIGN_SYSTEM.md`).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_HISTORY_ENTRIES: usize = 16;

pub const AUDIO_EXTS: &[&str] = &[
    "mp3", "flac", "wav", "aac", "ogg", "opus", "m4a", "alac", "ape", "wma", "aiff", "dsf",
];

#[must_use]
pub fn is_audio_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| AUDIO_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UiLang {
    #[default]
    ZhCn,
    En,
}

impl UiLang {
    /// Zero-allocation compile-time / 1-cycle static string selector.
    #[inline]
    #[must_use]
    pub const fn tr(self, zh: &'static str, en: &'static str) -> &'static str {
        match self {
            Self::ZhCn => zh,
            Self::En => en,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SakerConfig {
    pub language: UiLang,
    pub hq_mode: bool,
    pub audio_exclusive: bool,
    pub display_resample: bool,
    pub auto_resume: bool,
    pub auto_folder_playlist: bool,
}

impl Default for SakerConfig {
    fn default() -> Self {
        Self {
            language: UiLang::ZhCn,
            hq_mode: false,
            audio_exclusive: false,
            display_resample: true,
            auto_resume: true,
            auto_folder_playlist: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WatchHistoryEntry {
    pub path: String,
    pub title: String,
    pub position_secs: f64,
    pub duration_secs: f64,
}

impl WatchHistoryEntry {
    #[must_use]
    pub fn progress_ratio(&self) -> f32 {
        if self.duration_secs > 1.0 {
            (self.position_secs / self.duration_secs).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }

    #[must_use]
    pub fn is_audio(&self) -> bool {
        is_audio_path(&self.path)
    }

    /// Returns the concise filename (keeping extension like IINA's minimal list).
    #[must_use]
    pub fn display_filename(&self) -> String {
        Path::new(&self.path)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .map_or_else(|| self.title.clone(), ToString::to_string)
    }
}

#[must_use]
pub fn data_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("Saker")
}

#[must_use]
pub fn load_config() -> SakerConfig {
    let path = data_dir().join("config.json");
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| {
            serde_json::from_str::<SakerConfig>(raw.trim_start_matches('\u{feff}')).ok()
        })
        .unwrap_or_default()
}

pub fn save_config(cfg: &SakerConfig) {
    let dir = data_dir();
    if std::fs::create_dir_all(&dir).is_ok()
        && let Ok(json) = serde_json::to_string_pretty(cfg)
    {
        let _ = std::fs::write(dir.join("config.json"), json);
    }
}

#[must_use]
pub fn load_history() -> Vec<WatchHistoryEntry> {
    let path = data_dir().join("history.json");
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| {
            serde_json::from_str::<Vec<WatchHistoryEntry>>(raw.trim_start_matches('\u{feff}')).ok()
        })
        .unwrap_or_default()
}

pub fn save_history(entries: &[WatchHistoryEntry]) {
    let dir = data_dir();
    if std::fs::create_dir_all(&dir).is_ok()
        && let Ok(json) = serde_json::to_string_pretty(entries)
    {
        let _ = std::fs::write(dir.join("history.json"), json);
    }
}

/// Inserts or promotes a media item to the front of recent history with its latest playback position.
pub fn record_watch_progress(
    entries: &mut Vec<WatchHistoryEntry>,
    path: &str,
    title: &str,
    position_secs: f64,
    duration_secs: f64,
) {
    if path.trim().is_empty() {
        return;
    }
    let clean_pos = if duration_secs > 10.0 && position_secs > duration_secs - 10.0 {
        0.0
    } else if position_secs.is_finite() && position_secs >= 0.0 {
        position_secs
    } else {
        0.0
    };
    let clean_dur = if duration_secs.is_finite() && duration_secs > 0.0 {
        duration_secs
    } else {
        0.0
    };
    let display = if title.trim().is_empty() {
        Path::new(path)
            .file_name()
            .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
    } else {
        title.to_string()
    };

    entries.retain(|e| !e.path.eq_ignore_ascii_case(path));
    entries.insert(
        0,
        WatchHistoryEntry {
            path: path.to_string(),
            title: display,
            position_secs: clean_pos,
            duration_secs: clean_dur,
        },
    );
    if entries.len() > MAX_HISTORY_ENTRIES {
        entries.truncate(MAX_HISTORY_ENTRIES);
    }
    save_history(entries);
}

/// Looks up a previously saved resume position (returns `Some(secs)` if meaningfully mid-file).
#[must_use]
pub fn lookup_resume_position(entries: &[WatchHistoryEntry], path: &str) -> Option<f64> {
    entries.iter().find_map(|e| {
        if e.path.eq_ignore_ascii_case(path)
            && e.position_secs >= 5.0
            && (e.duration_secs <= 1.0 || e.position_secs < e.duration_secs - 15.0)
        {
            Some(e.position_secs)
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_utf8_bom_tolerant_json_deserialization() -> Result<(), &'static str> {
        let raw_cfg = "\u{feff}{\"language\":\"en\",\"hq_mode\":true}";
        let parsed: SakerConfig = serde_json::from_str(raw_cfg.trim_start_matches('\u{feff}'))
            .map_err(|_| "failed to parse UTF-8 BOM config.json")?;
        if parsed.language != UiLang::En || !parsed.hq_mode {
            return Err("parsed UTF-8 BOM config mismatch");
        }
        Ok(())
    }
}
