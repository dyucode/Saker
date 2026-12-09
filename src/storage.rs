//! Lightweight, zero-bloat persistence for Saker (`%LOCALAPPDATA%\Saker\`).
//! Stores recent playback history (with auto-resume timestamps) and minimal engine preferences.
//! Brand palette is locked strictly to Saker Darkroom Optical (`BRAND_DESIGN_SYSTEM.md`).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UiLang {
    ZhCn,
    En,
}

impl Default for UiLang {
    fn default() -> Self {
        Self::system_default()
    }
}

impl UiLang {
    /// Detects the OS display language once per process:
    /// - Simplified Chinese (`zh-CN`, `zh-Hans*`, `zh-SG`) -> `UiLang::ZhCn`
    /// - Any non-Simplified-Chinese language (`en-*`, `zh-TW`, `zh-HK`, `ja-JP`, etc.) -> `UiLang::En`
    #[inline]
    #[must_use]
    pub fn system_default() -> Self {
        static SYSTEM_UI_LANG: OnceLock<UiLang> = OnceLock::new();
        *SYSTEM_UI_LANG.get_or_init(detect_system_ui_lang)
    }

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

/// Pure BCP-47 / POSIX locale tag classifier: returns `true` strictly for Simplified Chinese.
#[must_use]
pub fn is_simplified_chinese_tag(raw: &str) -> bool {
    let trimmed = raw.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase().replace('_', "-");
    let base = lower.split(['.', '@']).next().unwrap_or(&lower);
    if base.starts_with("zh-hant") {
        return false;
    }
    if base.starts_with("zh-hans") {
        return true;
    }
    base == "zh-cn"
        || base.starts_with("zh-cn-")
        || base == "zh-sg"
        || base.starts_with("zh-sg-")
        || base == "zh-chs"
}

/// Pure Win32 `LANGID` classifier: returns `true` strictly for Simplified Chinese (`zh-CN`, `zh-SG`, `zh-Hans`),
/// and `false` for Traditional Chinese (`zh-TW`, `zh-HK`, `zh-MO`, `zh-Hant`) and all other languages.
#[must_use]
pub const fn is_simplified_chinese_langid(langid: u16) -> bool {
    const LANG_CHINESE: u16 = 0x04;
    let primary = langid & 0x03FF;
    if primary != LANG_CHINESE {
        return false;
    }
    let sublang = langid >> 10;
    // 0x00 = zh-Hans neutral (0x0004), 0x02 = zh-CN (0x0804), 0x04 = zh-SG (0x1004)
    // (Traditional Chinese uses 0x01 = zh-TW, 0x03 = zh-HK, 0x05 = zh-MO, 0x1F = zh-Hant 0x7C04)
    matches!(sublang, 0x00 | 0x02 | 0x04)
}

fn detect_system_ui_lang() -> UiLang {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

        type GetUserPreferredUiLangsFn =
            unsafe extern "system" fn(u32, *mut u32, *mut u16, *mut u32) -> i32;
        type GetUserDefaultUiLangFn = unsafe extern "system" fn() -> u16;

        const MUI_LANGUAGE_NAME: u32 = 0x8;

        let kernel32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        // SAFETY: `kernel32.dll` is permanently loaded in every Win32 process; queries documented MUI APIs.
        unsafe {
            let hmod = GetModuleHandleW(kernel32.as_ptr());
            if !hmod.is_null() {
                if let Some(addr) =
                    GetProcAddress(hmod, c"GetUserPreferredUILanguages".as_ptr().cast::<u8>())
                {
                    let get_pref = std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        GetUserPreferredUiLangsFn,
                    >(addr);
                    let mut num_langs: u32 = 0;
                    let mut buf = [0_u16; 128];
                    let mut cch = buf.len() as u32;
                    if get_pref(
                        MUI_LANGUAGE_NAME,
                        &raw mut num_langs,
                        buf.as_mut_ptr(),
                        &raw mut cch,
                    ) != 0
                        && num_langs > 0
                    {
                        let end = buf.iter().position(|&ch| ch == 0).unwrap_or(buf.len());
                        let first_tag = String::from_utf16_lossy(&buf[..end]);
                        if !first_tag.is_empty() {
                            return if is_simplified_chinese_tag(&first_tag) {
                                UiLang::ZhCn
                            } else {
                                UiLang::En
                            };
                        }
                    }
                }

                if let Some(addr) =
                    GetProcAddress(hmod, c"GetUserDefaultUILanguage".as_ptr().cast::<u8>())
                {
                    let get_id = std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        GetUserDefaultUiLangFn,
                    >(addr);
                    let langid = get_id();
                    return if is_simplified_chinese_langid(langid) {
                        UiLang::ZhCn
                    } else {
                        UiLang::En
                    };
                }
            }
        }
        UiLang::En
    }
    #[cfg(not(target_os = "windows"))]
    {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(var)
                && !val.trim().is_empty()
            {
                return if is_simplified_chinese_tag(&val) {
                    UiLang::ZhCn
                } else {
                    UiLang::En
                };
            }
        }
        UiLang::En
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SakerConfig {
    /// `None` means follow OS display language automatically (`ZhCn` if Simplified Chinese, else `En`).
    /// `Some(lang)` persists an explicit manual override chosen by the user in Preferences.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<UiLang>,
    pub hq_mode: bool,
    pub audio_exclusive: bool,
    pub display_resample: bool,
    pub auto_resume: bool,
    pub auto_folder_playlist: bool,
}

impl SakerConfig {
    /// Effective active UI language: explicit user choice if saved, otherwise OS display language.
    #[inline]
    #[must_use]
    pub fn lang(&self) -> UiLang {
        self.language.unwrap_or_else(UiLang::system_default)
    }
}

impl Default for SakerConfig {
    fn default() -> Self {
        Self {
            language: None,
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
        if parsed.language != Some(UiLang::En) || parsed.lang() != UiLang::En || !parsed.hq_mode {
            return Err("parsed UTF-8 BOM config mismatch");
        }
        // When `"language"` is omitted, `SakerConfig` must leave `language == None` and resolve via OS language
        let auto_cfg: SakerConfig = serde_json::from_str("{\"hq_mode\":false}")
            .map_err(|_| "failed to parse auto-language config.json")?;
        if auto_cfg.language.is_some() || auto_cfg.lang() != UiLang::system_default() {
            return Err("omitted language key should follow system_default()");
        }
        Ok(())
    }

    #[test]
    fn test_system_language_simplified_chinese_vs_english_fallback() -> Result<(), &'static str> {
        for zh_tag in [
            "zh-CN",
            "zh_CN.UTF-8",
            "zh-Hans",
            "zh-Hans-CN",
            "zh-Hans-US",
            "zh-SG",
            "zh-chs",
        ] {
            if !is_simplified_chinese_tag(zh_tag) {
                return Err("Simplified Chinese tag was not recognized as ZhCn");
            }
        }

        for non_zh_cn_tag in [
            "en-US",
            "en-GB",
            "zh-TW",
            "zh-HK",
            "zh-MO",
            "zh-Hant",
            "zh-Hant-TW",
            "zh-Hant-HK",
            "ja-JP",
            "ko-KR",
            "de-DE",
            "fr-FR",
            "",
        ] {
            if is_simplified_chinese_tag(non_zh_cn_tag) {
                return Err("Non-Simplified-Chinese tag must default to English (false)");
            }
        }

        // Win32 LANGID checks:
        // Simplified Chinese: 0x0804 (zh-CN), 0x1004 (zh-SG), 0x0004 (zh-Hans)
        if !is_simplified_chinese_langid(0x0804)
            || !is_simplified_chinese_langid(0x1004)
            || !is_simplified_chinese_langid(0x0004)
        {
            return Err("Simplified Chinese Win32 LANGID not recognized");
        }
        // Traditional Chinese & non-Chinese must return false -> English:
        // 0x0404 (zh-TW), 0x0C04 (zh-HK), 0x1404 (zh-MO), 0x7C04 (zh-Hant), 0x0409 (en-US), 0x0411 (ja-JP)
        for non_sc_id in [0x0404, 0x0C04, 0x1404, 0x7C04, 0x0409, 0x0411] {
            if is_simplified_chinese_langid(non_sc_id) {
                return Err("Non-Simplified-Chinese Win32 LANGID must default to English");
            }
        }
        Ok(())
    }
}
