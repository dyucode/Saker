//! Lightweight, zero-bloat persistence for Saker (`%LOCALAPPDATA%\Saker\`).
//! Stores recent playback history (with auto-resume timestamps) and minimal user preferences.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_HISTORY_ENTRIES: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AccentTheme {
    #[default]
    CinemaAmber,
    KineticEmerald,
    GlacierCyan,
}

impl AccentTheme {
    #[must_use]
    pub const fn hex(self) -> u32 {
        match self {
            Self::CinemaAmber => 0xFFB547,
            Self::KineticEmerald => 0x34D399,
            Self::GlacierCyan => 0x38BDF8,
        }
    }

    #[must_use]
    pub const fn ink(self) -> u32 {
        match self {
            Self::CinemaAmber => 0x1F1300,
            Self::KineticEmerald => 0x052116,
            Self::GlacierCyan => 0x041C2C,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CinemaAmber => "影院暖琥珀",
            Self::KineticEmerald => "极光翡翠绿",
            Self::GlacierCyan => "冰川激光青",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SakerConfig {
    pub accent: AccentTheme,
    pub hq_mode: bool,
    pub audio_exclusive: bool,
    pub display_resample: bool,
    pub auto_resume: bool,
    pub auto_folder_playlist: bool,
}

impl Default for SakerConfig {
    fn default() -> Self {
        Self {
            accent: AccentTheme::CinemaAmber,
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
    pub fn ext_badge(&self) -> String {
        Path::new(&self.path)
            .extension()
            .and_then(|e| e.to_str())
            .map_or_else(|| "MEDIA".into(), str::to_ascii_uppercase)
    }

    #[must_use]
    pub fn clean_display_title(&self) -> String {
        let base = Path::new(&self.title)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&self.title);
        if base.matches('.').count() >= 2 {
            // Replace dot-separators between words while preserving decimals like "7.1" / "5.1"
            let chars: Vec<char> = base.chars().collect();
            let mut out = String::with_capacity(base.len());
            for (i, &c) in chars.iter().enumerate() {
                if c == '.' {
                    let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
                    let next_digit = i + 1 < chars.len() && chars[i + 1].is_ascii_digit();
                    if prev_digit && next_digit {
                        out.push('.');
                    } else {
                        out.push(' ');
                    }
                } else {
                    out.push(c);
                }
            }
            out.split_whitespace().collect::<Vec<_>>().join(" ")
        } else {
            base.to_string()
        }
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
        .and_then(|raw| serde_json::from_str::<SakerConfig>(&raw).ok())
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
        .and_then(|raw| serde_json::from_str::<Vec<WatchHistoryEntry>>(&raw).ok())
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

pub fn record_watch_progress(
    entries: &mut Vec<WatchHistoryEntry>,
    path: &str,
    title: &str,
    position_secs: f64,
    duration_secs: f64,
) {
    if path.is_empty() {
        return;
    }
    let clean_title = if title.trim().is_empty() {
        Path::new(path)
            .file_name()
            .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
    } else {
        title.trim().to_string()
    };

    let saved_pos = if duration_secs > 10.0 && position_secs / duration_secs >= 0.96 {
        0.0
    } else {
        position_secs.max(0.0)
    };

    entries.retain(|e| !e.path.eq_ignore_ascii_case(path));
    entries.insert(
        0,
        WatchHistoryEntry {
            path: path.to_string(),
            title: clean_title,
            position_secs: saved_pos,
            duration_secs: duration_secs.max(0.0),
        },
    );
    entries.truncate(MAX_HISTORY_ENTRIES);
    save_history(entries);
}

#[must_use]
pub fn lookup_resume_position(entries: &[WatchHistoryEntry], path: &str) -> Option<f64> {
    entries
        .iter()
        .find(|e| e.path.eq_ignore_ascii_case(path))
        .and_then(|e| {
            if e.position_secs >= 5.0
                && (e.duration_secs <= 0.0 || e.position_secs < e.duration_secs * 0.96)
            {
                Some(e.position_secs)
            } else {
                None
            }
        })
}
