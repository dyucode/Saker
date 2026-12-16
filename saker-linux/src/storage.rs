use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LinuxConfig {
    pub hwdec_enabled: bool,
    pub auto_resume: bool,
    pub auto_letterbox_sub: bool,
    pub sub_scale: f64,
    pub volume: f64,
}

impl Default for LinuxConfig {
    fn default() -> Self {
        Self {
            hwdec_enabled: true,
            auto_resume: true,
            auto_letterbox_sub: true,
            sub_scale: 1.0,
            volume: 100.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryItem {
    pub path: String,
    pub title: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub last_played_unix: u64,
}

pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SAKER_DATA_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("saker");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home).join(".config").join("saker");
    }
    PathBuf::from(".saker")
}

pub fn load_config() -> LinuxConfig {
    let path = config_dir().join("config.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_config(cfg: &LinuxConfig) {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(dir.join("config.json"), json);
    }
}

pub fn load_history() -> Vec<HistoryItem> {
    let path = config_dir().join("history.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<HistoryItem>>(&s).ok())
        .unwrap_or_default()
}

pub fn save_history(items: &[HistoryItem]) {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(items) {
        let _ = std::fs::write(dir.join("history.json"), json);
    }
}

pub fn upsert_history(items: &mut Vec<HistoryItem>, path: &str, pos: f64, dur: f64) {
    if path.is_empty() {
        return;
    }
    let title = display_title_for_path(path);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    items.retain(|i| i.path != path);
    items.insert(
        0,
        HistoryItem {
            path: path.to_string(),
            title,
            position_secs: pos.max(0.0),
            duration_secs: dur.max(0.0),
            last_played_unix: now,
        },
    );
    items.truncate(24);
    save_history(items);
}

pub fn lookup_resume(items: &[HistoryItem], path: &str) -> Option<f64> {
    let item = items.iter().find(|i| i.path == path)?;
    if item.position_secs > 5.0
        && (item.duration_secs <= 0.0 || item.position_secs < item.duration_secs - 15.0)
    {
        Some(item.position_secs)
    } else {
        None
    }
}

pub fn display_title_for_path(path: &str) -> String {
    if path.contains("://") {
        return path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(path)
            .to_string();
    }
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

pub fn is_audio_path(path: &str) -> bool {
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "flac" | "mp3" | "wav" | "m4a" | "aac" | "alac" | "ogg" | "opus" | "aiff" | "dsf" | "dff"
    )
}

pub fn format_time(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub struct ProcMetrics {
    last_wall: Instant,
    last_jiffies: u64,
    cores: f64,
}

impl ProcMetrics {
    pub fn new() -> Self {
        let cores = std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64);
        Self {
            last_wall: Instant::now(),
            last_jiffies: read_cpu_jiffies(),
            cores,
        }
    }

    pub fn sample(&mut self) -> (f32, f32) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_wall).as_secs_f64();
        let cur = read_cpu_jiffies();
        let cpu = if dt > 0.1 && cur >= self.last_jiffies {
            let delta_secs = (cur - self.last_jiffies) as f64 / 100.0;
            ((delta_secs / (dt * self.cores)) * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };
        self.last_wall = now;
        self.last_jiffies = cur;
        (cpu, read_rss_mb())
    }
}

fn read_cpu_jiffies() -> u64 {
    if let Ok(stat) = std::fs::read_to_string("/proc/self/stat")
        && let Some(rp) = stat.rfind(')')
    {
        let fields: Vec<&str> = stat[rp + 1..].split_whitespace().collect();
        if fields.len() > 13 {
            let u: u64 = fields[11].parse().unwrap_or(0);
            let s: u64 = fields[12].parse().unwrap_or(0);
            return u + s;
        }
    }
    0
}

fn read_rss_mb() -> f32 {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:")
                && let Some(kb) = rest.split_whitespace().next()
                && let Ok(v) = kb.parse::<f64>()
            {
                return (v / 1024.0) as f32;
            }
        }
    }
    0.0
}
