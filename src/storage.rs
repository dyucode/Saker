//! Lightweight, zero-bloat persistence for Saker (`%LOCALAPPDATA%\Saker\`).
//! Stores recent playback history (with auto-resume timestamps) and minimal engine preferences.
//! Brand palette is locked strictly to Saker Darkroom Optical (`BRAND_DESIGN_SYSTEM.md`).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MAX_HISTORY_ENTRIES: usize = 16;

pub const AUDIO_EXTS: &[&str] = &[
    "mp3", "flac", "wav", "aac", "ogg", "opus", "m4a", "alac", "ape", "wv", "wma", "aiff", "aif",
    "dsf", "dff", "mka", "mpc", "tak", "cue",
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
#[cfg(any(target_os = "windows", test))]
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

/// Saved remote media server bookmark (`WebDAV`, Jellyfin/Emby, or NAS SMB folder).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaServerBookmark {
    pub name: String,
    /// `"webdav"` | `"jellyfin"` | `"smb"`
    pub kind: String,
    pub base_url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub token_or_password: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SakerConfig {
    /// `None` means follow OS display language automatically (`ZhCn` if Simplified Chinese, else `En`).
    /// `Some(lang)` persists an explicit manual override chosen by the user in Preferences.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<UiLang>,
    pub hq_mode: bool,
    /// Forces pure CPU software video decoding (`hwdec=no`) as a driver-crash/corruption escape hatch.
    pub force_software_decode: bool,
    pub audio_exclusive: bool,
    pub display_resample: bool,
    pub auto_resume: bool,
    pub auto_folder_playlist: bool,
    /// Automatically advances to the next video episode in the folder when playback ends.
    pub auto_next_episode: bool,
    /// Automatically enables Windows HDR on HDR-capable monitors when playing HDR10/HLG fullscreen
    /// and restores SDR cleanly on stop/exit (never disables user-enabled HDR!).
    pub auto_hdr_switch: bool,
    /// Enables HDMI IEC-61937 audio bitstream passthrough (`ac3,eac3,dts,dts-hd,truehd`) over
    /// WASAPI Exclusive to light up AVR / Soundbar Dolby Atmos & DTS:X indicators!
    pub hdmi_passthrough: bool,
    /// Automatically switches monitor refresh rate in fullscreen to an exact integer multiple of
    /// video FPS (`23.976 / 24 / 25 / 50 / 59.94 Hz`) to eliminate 3:2 pulldown judder!
    pub auto_refresh_rate: bool,
    /// Automatically calculates subtitle font scale & bottom margin whenever subtitles load so
    /// 2-line CJK/English subtitles fit cleanly inside the bottom black letterbox bar without
    /// overlapping the video picture. Automatically turns off if the user manually tweaks size/pos.
    pub sub_auto_fit: bool,
    /// Subtitle font scale multiplier (`0.45 .. 2.00`, default `0.78`), synced across both
    /// pure-Rust DirectWrite subtitles and `libmpv`.
    pub sub_scale: f32,
    /// Subtitle vertical position percentage (`50 ..= 135`, default `100`): `< 100` moves up,
    /// `> 100` (e.g. `108`) shifts subtitles down into the bottom black letterbox bar across
    /// both `libmpv` (SRT / ASS / PGS) and pure-Rust DirectWrite subtitles.
    pub sub_pos: i32,
    /// Subtitle text color in `#RRGGBB` hex format (default `#F8FAFC` pure cinema white),
    /// synced with `sub_style_preset` across both pure-Rust subtitles and `libmpv`.
    pub sub_color: String,
    /// macOS-parity Cinema Subtitle Style preset (`0`: Cinema White, `1`: HDR Soft, `2`: Cinema Gold, `3`: Glass Box).
    #[serde(default)]
    pub sub_style_preset: u8,
    /// High-contrast bold subtitle typography toggle (`sub-bold` in `libmpv` + DirectWrite bold weight).
    #[serde(default)]
    pub sub_bold: bool,
    /// Audiophile `ReplayGain` loudness normalization mode (`off` / `track` / `album`, default `track`).
    pub replay_gain: crate::audio_dsp::ReplayGainMode,
    /// 10-band 64-bit Parametric EQ configuration (supports `AutoEQ` / `EqualizerAPO` `.txt` import).
    pub peq: crate::audio_dsp::PeqConfig,
    /// Bauer stereophonic-to-binaural headphone crossfeed (700 Hz / 4.5 dB).
    pub crossfeed: bool,
    /// Optional 120fps Darkroom Amber FFT Spectrum + Stereo VU Meter (default `false`, 0% overhead when off).
    pub audio_visualizer: bool,
    /// User-added local/NAS music library folders indexed by the Lightning Music Library.
    pub library_folders: Vec<String>,
    /// Built-in GLSL shader preset (`"none"` | `"sharpen"` | `"anime4k"` | `"krig"`).
    pub glsl_shader_preset: String,
    /// Saved NAS / `WebDAV` / Jellyfin / Emby media server bookmarks.
    pub media_servers: Vec<MediaServerBookmark>,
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
            force_software_decode: false,
            audio_exclusive: false,
            display_resample: false,
            auto_resume: true,
            auto_folder_playlist: true,
            auto_next_episode: true,
            auto_hdr_switch: true,
            hdmi_passthrough: false,
            auto_refresh_rate: false,
            sub_auto_fit: true,
            sub_scale: 0.78,
            sub_pos: 100,
            sub_color: DEFAULT_SUB_COLOR.to_string(),
            sub_style_preset: 0,
            sub_bold: false,
            replay_gain: crate::audio_dsp::ReplayGainMode::Track,
            peq: crate::audio_dsp::PeqConfig::flat(),
            crossfeed: false,
            audio_visualizer: false,
            library_folders: Vec::new(),
            glsl_shader_preset: "none".to_string(),
            media_servers: Vec::new(),
        }
    }
}

/// Default cinema white subtitle color (`#F8FAFC`).
pub const DEFAULT_SUB_COLOR: &str = "#F8FAFC";

/// Cinema-calibrated subtitle style specification (1:1 parity with macOS `MPVEngine.subtitleStyleSpec`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubtitleStyleSpec {
    pub index: u8,
    pub zh_label: &'static str,
    pub en_label: &'static str,
    pub hex_rgb: &'static str,
    pub rgb_u32: u32,
    pub mpv_color: &'static str,
    pub mpv_border_color: &'static str,
    pub mpv_border_size: f64,
    pub mpv_shadow_color: &'static str,
    pub mpv_shadow_offset: f64,
    pub mpv_back_color: &'static str,
    pub has_glass_box: bool,
}

/// 4 Cinema & HDR calibrated subtitle style presets shared across Windows & macOS:
/// 0: Cinema White (`#F8FAFC` optical white + crisp outline & drop shadow)
/// 1: HDR Soft (`#CFD6E0` ~78% luminance — eye-friendly on 1000-nit HDR10 / Dolby Vision displays)
/// 2: Cinema Gold (`#FDE047` classic 35mm theater yellow for bright outdoor scenes)
/// 3: Glass Box (`#F8FAFC` on translucent `#0A0C12` darkroom backdrop pill, zero stroke)
pub const SUBTITLE_STYLE_PRESETS: [SubtitleStyleSpec; 4] = [
    SubtitleStyleSpec {
        index: 0,
        zh_label: "影院纯白",
        en_label: "White",
        hex_rgb: "#F8FAFC",
        rgb_u32: 0x00F8_FAFC,
        mpv_color: "#FFF8FAFC",
        mpv_border_color: "#D8000000",
        mpv_border_size: 2.2,
        mpv_shadow_color: "#A8000000",
        mpv_shadow_offset: 1.2,
        mpv_back_color: "#00000000",
        has_glass_box: false,
    },
    SubtitleStyleSpec {
        index: 1,
        zh_label: "HDR 柔白",
        en_label: "HDR Soft",
        hex_rgb: "#CFD6E0",
        rgb_u32: 0x00CF_D6E0,
        mpv_color: "#FFCFD6E0",
        mpv_border_color: "#E0000000",
        mpv_border_size: 2.0,
        mpv_shadow_color: "#A0000000",
        mpv_shadow_offset: 1.0,
        mpv_back_color: "#00000000",
        has_glass_box: false,
    },
    SubtitleStyleSpec {
        index: 2,
        zh_label: "电影暖黄",
        en_label: "Gold",
        hex_rgb: "#FDE047",
        rgb_u32: 0x00FD_E047,
        mpv_color: "#FFFDE047",
        mpv_border_color: "#E6000000",
        mpv_border_size: 2.4,
        mpv_shadow_color: "#B0000000",
        mpv_shadow_offset: 1.3,
        mpv_back_color: "#00000000",
        has_glass_box: false,
    },
    SubtitleStyleSpec {
        index: 3,
        zh_label: "暗房底框",
        en_label: "Box",
        hex_rgb: "#F8FAFC",
        rgb_u32: 0x00F8_FAFC,
        mpv_color: "#FFF8FAFC",
        mpv_border_color: "#00000000",
        mpv_border_size: 0.0,
        mpv_shadow_color: "#00000000",
        mpv_shadow_offset: 0.0,
        mpv_back_color: "#8A0A0C12",
        has_glass_box: true,
    },
];

/// Returns the clamped [`SubtitleStyleSpec`] for `preset` (`0..=3`).
#[inline]
#[must_use]
pub const fn subtitle_style_spec(preset: u8) -> SubtitleStyleSpec {
    match preset {
        1 => SUBTITLE_STYLE_PRESETS[1],
        2 => SUBTITLE_STYLE_PRESETS[2],
        3 => SUBTITLE_STYLE_PRESETS[3],
        _ => SUBTITLE_STYLE_PRESETS[0],
    }
}

/// Migrates legacy `sub_color` values into calibrated macOS-parity `sub_style_preset` (`0..=3`)
/// and purges any deprecated non-cinema rainbow hex colors back to Cinema White (`#F8FAFC`).
pub fn normalize_loaded_subtitle_style(cfg: &mut SakerConfig) {
    if cfg.sub_style_preset == 0 {
        if cfg.sub_color.eq_ignore_ascii_case("#CFD6E0") {
            cfg.sub_style_preset = 1;
        } else if cfg.sub_color.eq_ignore_ascii_case("#FDE047")
            || cfg.sub_color.eq_ignore_ascii_case("#FFE066")
            || cfg.sub_color.eq_ignore_ascii_case("#FFB547")
        {
            cfg.sub_style_preset = 2;
        }
    }
    let spec = subtitle_style_spec(cfg.sub_style_preset);
    cfg.sub_style_preset = spec.index;
    cfg.sub_color = spec.hex_rgb.to_string();
    cfg.sub_scale = cfg.sub_scale.clamp(0.45, 2.00);
    cfg.sub_pos = cfg.sub_pos.clamp(20, 135);
}

/// Only persist confirmed selections. Stream indices can change on remux.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PlaybackChoices {
    pub audio: Option<String>,
    /// Empty label means explicitly disabled. None means no tracks known.
    pub subtitle: Option<String>,
    pub delay_ms: i64,
}

impl PlaybackChoices {
    pub fn capture(tracks: &[crate::player::MediaTrack], delay_ms: i64) -> Self {
        let selected = |kind| {
            tracks
                .iter()
                .find(|t| t.kind == kind && t.selected)
                .map(|t| t.label.clone())
        };
        Self {
            audio: selected("audio"),
            subtitle: selected("sub")
                .or_else(|| tracks.iter().any(|t| t.kind == "sub").then(String::new)),
            delay_ms,
        }
    }

    // A duplicate label could be commentary. Leave the engine default in place.
    pub fn resolve(tracks: &[crate::player::MediaTrack], kind: &str, label: &str) -> Option<i64> {
        if kind == "sub" && label.is_empty() && tracks.iter().any(|t| t.kind == "sub") {
            return Some(-1);
        }
        let mut exact = tracks.iter().filter(|t| t.kind == kind && t.label == label);
        if let Some(first) = exact.next() {
            return exact.next().is_none().then_some(first.id);
        }

        // Smart cross-episode language-family fallback (handles reordered tracks / differing codec tags
        // across episodes while strictly avoiding commentary / audio-description tracks).
        let target_lang = extract_track_lang_family(label)?;
        let want_commentary = is_commentary_track_label(label);
        let want_sc = is_simplified_sub_variant(label);
        let want_tc = is_traditional_sub_variant(label);

        let matching: Vec<&crate::player::MediaTrack> = tracks
            .iter()
            .filter(|t| {
                t.kind == kind
                    && extract_track_lang_family(&t.label) == Some(target_lang)
                    && is_commentary_track_label(&t.label) == want_commentary
            })
            .collect();

        if matching.len() == 1 {
            let only = matching[0];
            if target_lang == "zh"
                && ((want_sc && is_traditional_sub_variant(&only.label))
                    || (want_tc && is_simplified_sub_variant(&only.label)))
            {
                return None;
            }
            return Some(only.id);
        }
        if matching.len() > 1 && target_lang == "zh" {
            if want_sc {
                let sc: Vec<&&crate::player::MediaTrack> = matching
                    .iter()
                    .filter(|t| is_simplified_sub_variant(&t.label))
                    .collect();
                if sc.len() == 1 {
                    return Some(sc[0].id);
                }
            } else if want_tc {
                let tc: Vec<&&crate::player::MediaTrack> = matching
                    .iter()
                    .filter(|t| is_traditional_sub_variant(&t.label))
                    .collect();
                if tc.len() == 1 {
                    return Some(tc[0].id);
                }
            }
        }
        None
    }
}

/// Detects commentary / director-commentary / descriptive audio tracks so cross-episode matching
/// never accidentally selects a commentary track over the main dialogue track (while leaving
/// `"Director's Cut"` untouched).
#[must_use]
pub fn is_commentary_track_label(label: &str) -> bool {
    let low = label.to_ascii_lowercase();
    low.contains("commentary")
        || low.contains("audio description")
        || low.contains("descriptive")
        || low.contains("visually impaired")
        || label.contains("评论")
        || label.contains("导评")
        || label.contains("解说")
        || label.contains("旁白")
}

fn has_ascii_token(lower: &str, targets: &[&str]) -> bool {
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| targets.contains(&tok))
}

fn is_simplified_sub_variant(label: &str) -> bool {
    let low = label.to_ascii_lowercase();
    low.contains("zh-cn")
        || low.contains("zh_cn")
        || has_ascii_token(&low, &["chs", "hans", "sc", "gb"])
        || label.contains('简')
}

fn is_traditional_sub_variant(label: &str) -> bool {
    let low = label.to_ascii_lowercase();
    low.contains("zh-tw")
        || low.contains("zh_tw")
        || low.contains("zh-hk")
        || low.contains("zh_hk")
        || has_ascii_token(&low, &["cht", "hant", "tc", "big5"])
        || label.contains('繁')
}

/// Extracts a normalized ISO language family (`"ja"`, `"zh"`, `"en"`, `"ko"`, `"fr"`, `"de"`, `"es"`)
/// from a track label (e.g. `"jpn · Main · AAC"`, `"简体中文 · ASS"`, `"English (ENG)"`).
#[must_use]
pub fn extract_track_lang_family(label: &str) -> Option<&'static str> {
    if label.contains("中文")
        || label.contains("简体")
        || label.contains("繁體")
        || label.contains("繁体")
        || label.contains("国语")
        || label.contains("粤语")
        || label.contains("中字")
    {
        return Some("zh");
    }
    if label.contains("日语") || label.contains("日文") || label.contains("日本語") {
        return Some("ja");
    }
    if label.contains("英语") || label.contains("英文") {
        return Some("en");
    }
    if label.contains("韩语") || label.contains("韩文") || label.contains("한국어") {
        return Some("ko");
    }

    let lower = label.to_ascii_lowercase();
    for tok in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        match tok {
            "zh" | "chi" | "zho" | "chs" | "cht" | "hans" | "hant" | "chinese" | "mandarin"
            | "cantonese" => return Some("zh"),
            "ja" | "jpn" | "jp" | "japanese" => return Some("ja"),
            "en" | "eng" | "english" => return Some("en"),
            "ko" | "kor" | "korean" => return Some("ko"),
            "fr" | "fre" | "fra" | "french" => return Some("fr"),
            "de" | "ger" | "deu" | "german" => return Some("de"),
            "es" | "spa" | "spanish" => return Some("es"),
            _ => {}
        }
    }
    None
}

/// Extracts a normalized `(parent_dir + series_title)` key when `path` looks like an episodic TV/anime
/// file (`S01E02`, `01x02`, `EP02`, `E02`, `第02集/话`, `[02]`, ` - 02`). Returns `None` for standalone
/// movies so unrelated films in the same folder never cross-inherit track selections.
#[must_use]
pub fn extract_series_key(path: &str) -> Option<String> {
    let p = Path::new(path);
    let stem = p.file_stem()?.to_str()?;
    let prefix = strip_episode_marker_prefix(stem)?;
    let normalized_title: String = prefix
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized_title.is_empty() {
        return None;
    }
    let parent = p
        .parent()
        .and_then(|d| d.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    Some(format!("{parent}::{normalized_title}"))
}

fn strip_episode_marker_prefix(stem: &str) -> Option<&str> {
    let bytes = stem.as_bytes();
    // 1. S01E02 / s1e2 / E02 / EP02 / 01x02
    for i in 0..bytes.len() {
        let prev_sep = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if !prev_sep {
            continue;
        }
        let b = bytes[i].to_ascii_lowercase();
        // SxxEyy
        if b == b's' {
            let mut j = i + 1;
            let s_start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > s_start && j < bytes.len() && bytes[j].eq_ignore_ascii_case(&b'e') {
                j += 1;
                let e_start = j;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if j > e_start {
                    return Some(&stem[..i]);
                }
            }
        }
        // EPxx or Exx (followed by 2+ digits)
        if b == b'e' {
            let mut j = i + 1;
            if j < bytes.len() && bytes[j].eq_ignore_ascii_case(&b'p') {
                j += 1;
            }
            let d_start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let next_sep = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
            if j >= d_start + 2 && next_sep {
                return Some(&stem[..i]);
            }
        }
        // 01x02 (strictly 1-2 digit season <= 99 and 1-3 digit episode so 1920x1080 never matches!)
        if bytes[i].is_ascii_digit() {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let season_len = j - i;
            if (1..=2).contains(&season_len)
                && j < bytes.len()
                && bytes[j].eq_ignore_ascii_case(&b'x')
            {
                j += 1;
                let e_start = j;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                let ep_len = j - e_start;
                let next_sep = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
                if (1..=3).contains(&ep_len) && next_sep {
                    return Some(&stem[..i]);
                }
            }
        }
    }

    // 2. Chinese episodic markers: `第01集`, `第02话`, `第03話`, `第04期`
    if let Some(pos) = stem.find('第') {
        let rest = &stem[pos + '第'.len_utf8()..];
        let mut chars = rest.chars();
        let mut saw_digit = false;
        for ch in chars.by_ref() {
            if ch.is_ascii_digit() {
                saw_digit = true;
            } else if saw_digit && matches!(ch, '集' | '话' | '話' | '期' | '回') {
                return Some(&stem[..pos]);
            } else {
                break;
            }
        }
    }

    // 3. Fansub bracketed episode `[02]` or ` - 02`
    if let Some(pos) = stem.find(" - ") {
        let after = stem[pos + 3..].trim_start();
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if (2..=3).contains(&digits) {
            return Some(&stem[..pos]);
        }
    }
    None
}

/// Resolves playback track/subtitle/delay preferences for `media_path`:
/// 1. Exact per-file history match (`WatchHistoryEntry::path`) takes top priority.
/// 2. Otherwise inherits from the most recent episode in the same TV/anime series (`extract_series_key`).
#[must_use]
pub fn find_inherited_choices(
    history: &[WatchHistoryEntry],
    media_path: &str,
) -> Option<PlaybackChoices> {
    if let Some(exact) = history.iter().find(|h| {
        h.path.eq_ignore_ascii_case(media_path) && h.choices != PlaybackChoices::default()
    }) {
        return Some(exact.choices.clone());
    }
    let key = extract_series_key(media_path)?;
    history
        .iter()
        .find(|h| {
            h.choices != PlaybackChoices::default()
                && extract_series_key(&h.path).as_deref() == Some(key.as_str())
        })
        .map(|h| {
            let mut inherited = h.choices.clone();
            if inherited.subtitle.is_none() {
                inherited.delay_ms = 0;
            }
            inherited
        })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WatchHistoryEntry {
    #[serde(default)]
    pub choices: PlaybackChoices,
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
    if let Some(override_dir) = std::env::var_os("SAKER_DATA_DIR")
        && !override_dir.is_empty()
    {
        return PathBuf::from(override_dir);
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Saker");
        }
    }
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("Saker")
}

/// Maps a Unicode scalar back to its original single byte if it resulted from decoding raw bytes
/// through Windows-1252 (`CP1252`) or `ISO-8859-1` (`Latin-1`).
#[inline]
fn char_to_cp1252_byte(ch: char) -> Option<u8> {
    let u = ch as u32;
    if u <= 0xFF {
        Some(u as u8)
    } else {
        match ch {
            '€' => Some(0x80),
            '‚' => Some(0x82),
            'ƒ' => Some(0x83),
            '„' => Some(0x84),
            '…' => Some(0x85),
            '†' => Some(0x86),
            '‡' => Some(0x87),
            'ˆ' => Some(0x88),
            '‰' => Some(0x89),
            'Š' => Some(0x8A),
            '‹' => Some(0x8B),
            'Œ' => Some(0x8C),
            'Ž' => Some(0x8E),
            '‘' => Some(0x91),
            '’' => Some(0x92),
            '“' => Some(0x93),
            '”' => Some(0x94),
            '•' => Some(0x95),
            '–' => Some(0x96),
            '—' => Some(0x97),
            '˜' => Some(0x98),
            '™' => Some(0x99),
            'š' => Some(0x9A),
            '›' => Some(0x9B),
            'œ' => Some(0x9C),
            'ž' => Some(0x9E),
            'Ÿ' => Some(0x9F),
            _ => None,
        }
    }
}

/// Losslessly unwraps single- or multi-layer `UTF-8 -> Windows-1252/Latin-1 -> UTF-8` mojibake
/// (such as `"ÃƒÆ’Ã†â€™..."` produced when BOM-less UTF-8 JSON is saved by ANSI/CP1252 tools).
/// Leaves valid CJK (`"海扁王2.mp4"`), ASCII, and genuine Latin-1 (`"Frédéric Chopin"`) untouched.
#[must_use]
pub fn repair_utf8_mojibake(input: &str) -> String {
    if input.is_ascii() {
        return input.to_string();
    }
    let mut current = input.to_string();
    for _ in 0..12 {
        if current.is_ascii() {
            break;
        }
        let mut bytes = Vec::with_capacity(current.len());
        let mut all_mapped = true;
        let mut has_high = false;
        for ch in current.chars() {
            if let Some(b) = char_to_cp1252_byte(ch) {
                if b >= 0x80 {
                    has_high = true;
                }
                bytes.push(b);
            } else {
                all_mapped = false;
                break;
            }
        }
        if !all_mapped || !has_high {
            break;
        }
        let Ok(decoded) = std::str::from_utf8(&bytes) else {
            break;
        };
        if decoded == current {
            break;
        }
        current = decoded.to_string();
    }
    current
}

/// Repairs both `UTF-8-as-CP1252` mojibake AND legacy `GBK (CP936)` Chinese MP3 ID3v1/ID3v2 tags
/// that `libavformat` decoded as `ISO-8859-1` (`Latin-1`), while preserving genuine European text.
#[must_use]
pub fn normalize_media_metadata(raw: &str) -> String {
    let repaired = repair_utf8_mojibake(raw);
    if repaired.is_ascii() || repaired.chars().any(|c| (c as u32) > 0xFF) {
        return repaired;
    }
    #[cfg(target_os = "windows")]
    {
        let bytes: Vec<u8> = repaired.chars().map(|c| c as u8).collect();
        // Require at least one contiguous double-byte GB2312/GBK Hanzi pair (`>= 0xA1, >= 0xA1`)
        // so single European accented vowels (`"Frédéric"`, `"Björk"`) are never misclassified as GBK.
        if !bytes.windows(2).any(|w| w[0] >= 0xA1 && w[1] >= 0xA1) {
            return repaired;
        }
        if let Some(gbk_decoded) = try_decode_gbk_strict(&bytes)
            && gbk_decoded
                .chars()
                .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
        {
            return gbk_decoded;
        }
    }
    repaired
}

#[cfg(target_os = "windows")]
fn try_decode_gbk_strict(bytes: &[u8]) -> Option<String> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    type MultiByteToWideCharFn =
        unsafe extern "system" fn(u32, u32, *const u8, i32, *mut u16, i32) -> i32;
    const CP_GBK: u32 = 936;
    const MB_ERR_INVALID_CHARS: u32 = 0x0000_0008;

    if bytes.is_empty() || bytes.len() > 4096 {
        return None;
    }
    let kernel32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
    // SAFETY: Resolves `MultiByteToWideChar` from always-loaded `kernel32.dll` and performs strict
    // (`MB_ERR_INVALID_CHARS`) two-pass UTF-16 length query + conversion into bounded `Vec<u16>`.
    unsafe {
        let hmod = GetModuleHandleW(kernel32.as_ptr());
        if hmod.is_null() {
            return None;
        }
        let addr = GetProcAddress(hmod, c"MultiByteToWideChar".as_ptr().cast::<u8>())?;
        let mb_to_wc = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            MultiByteToWideCharFn,
        >(addr);
        let needed = mb_to_wc(
            CP_GBK,
            MB_ERR_INVALID_CHARS,
            bytes.as_ptr(),
            bytes.len() as i32,
            std::ptr::null_mut(),
            0,
        );
        if needed <= 0 {
            return None;
        }
        let mut wide = vec![0_u16; needed as usize];
        let written = mb_to_wc(
            CP_GBK,
            MB_ERR_INVALID_CHARS,
            bytes.as_ptr(),
            bytes.len() as i32,
            wide.as_mut_ptr(),
            needed,
        );
        if written <= 0 {
            return None;
        }
        String::from_utf16(&wide[..written as usize]).ok()
    }
}

static PRELOADED_CONFIG: OnceLock<parking_lot::Mutex<Option<SakerConfig>>> = OnceLock::new();
static PRELOADED_HISTORY: OnceLock<parking_lot::Mutex<Option<Vec<WatchHistoryEntry>>>> =
    OnceLock::new();

/// Overlaps `config.json` + `history.json` disk reads and JSON parsing with GPUI's `D3D11`/Metal
/// window initialization on a background thread (`0 ms` main-thread startup stall).
pub fn spawn_preload_startup_state() {
    let _ = std::thread::Builder::new()
        .name("saker-cfg-preload".into())
        .spawn(|| {
            let cfg = load_config_from_disk();
            *PRELOADED_CONFIG
                .get_or_init(|| parking_lot::Mutex::new(None))
                .lock() = Some(cfg);
            let hist = load_history_from_disk();
            *PRELOADED_HISTORY
                .get_or_init(|| parking_lot::Mutex::new(None))
                .lock() = Some(hist);
        });
}

fn load_config_from_disk() -> SakerConfig {
    let path = data_dir().join("config.json");
    let mut cfg = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| {
            serde_json::from_str::<SakerConfig>(raw.trim_start_matches('\u{feff}')).ok()
        })
        .unwrap_or_default();
    normalize_loaded_subtitle_style(&mut cfg);
    cfg
}

#[must_use]
pub fn load_config() -> SakerConfig {
    if let Some(slot) = PRELOADED_CONFIG.get()
        && let Some(cfg) = slot.lock().take()
    {
        return cfg;
    }
    load_config_from_disk()
}

/// Writes `content` to a sibling `.tmp` file first and atomically replaces `target` so crashes
/// or concurrent shutdowns never truncate `config.json` or `history.json` to an empty file.
fn atomic_write_text(target: &Path, content: &str) {
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = target.with_extension(format!("json.tmp.{}.{seq}", std::process::id()));
    if std::fs::write(&tmp, content).is_ok() {
        if std::fs::rename(&tmp, target).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

pub fn save_config(cfg: &SakerConfig) {
    let dir = data_dir();
    if std::fs::create_dir_all(&dir).is_ok()
        && let Ok(json) = serde_json::to_string_pretty(cfg)
    {
        atomic_write_text(&dir.join("config.json"), &json);
    }
}

fn load_history_from_disk() -> Vec<WatchHistoryEntry> {
    let path = data_dir().join("history.json");
    let mut entries = {
        let _lock = HISTORY_WRITE.lock();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| {
                serde_json::from_str::<Vec<WatchHistoryEntry>>(raw.trim_start_matches('\u{feff}'))
                    .ok()
            })
            .unwrap_or_default()
    };

    let mut healed = false;
    for entry in &mut entries {
        let clean_path = repair_utf8_mojibake(&entry.path);
        let clean_title = normalize_media_metadata(&entry.title);
        if clean_path != entry.path || clean_title != entry.title {
            entry.path = clean_path;
            entry.title = clean_title;
            healed = true;
        }
    }
    if healed {
        save_history(&entries);
    }
    entries
}

#[must_use]
pub fn load_history() -> Vec<WatchHistoryEntry> {
    if let Some(slot) = PRELOADED_HISTORY.get()
        && let Some(hist) = slot.lock().take()
    {
        return hist;
    }
    load_history_from_disk()
}

static HISTORY_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static HISTORY_WRITE: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

fn history_ticket() -> u64 {
    HISTORY_SEQ
        .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
        .wrapping_add(1)
}

pub fn save_history(entries: &[WatchHistoryEntry]) {
    write_history(entries, history_ticket());
}

fn write_history(entries: &[WatchHistoryEntry], ticket: u64) {
    let _lock = HISTORY_WRITE.lock();
    if HISTORY_SEQ.load(std::sync::atomic::Ordering::Acquire) != ticket {
        return;
    }
    let dir = data_dir();
    if std::fs::create_dir_all(&dir).is_ok()
        && let Ok(json) = serde_json::to_string_pretty(entries)
    {
        atomic_write_text(&dir.join("history.json"), &json);
    }
}

/// Flushes watch history to disk on a low-priority `EcoQoS` E-Core thread so periodic progress
/// persistence never performs synchronous disk I/O on the GPUI 165Hz UI thread.
pub fn save_history_async_eco(entries: Vec<WatchHistoryEntry>) {
    let ticket = history_ticket();
    let _ = std::thread::Builder::new()
        .name("saker-eco-history".into())
        .spawn(move || {
            crate::video_host::set_current_thread_qos(crate::video_host::ThreadQoS::Eco);
            write_history(&entries, ticket);
        });
}

/// Updates `entries` in-memory with the latest playback snapshot without performing disk I/O.
///
/// Guards against slow-NAS / pre-load snapshots (`duration_secs <= 0.0`) wiping an existing saved
/// resume position or track/subtitle preference when the user closes or switches files mid-open.
pub fn merge_watch_progress(
    entries: &mut Vec<WatchHistoryEntry>,
    path: &str,
    title: &str,
    position_secs: f64,
    duration_secs: f64,
    choices: PlaybackChoices,
) -> bool {
    let healed_path = repair_utf8_mojibake(path.trim());
    if healed_path.is_empty() {
        return false;
    }
    let path = healed_path.as_str();
    let healed_title = normalize_media_metadata(title);
    let title = healed_title.as_str();
    let clean_dur = if duration_secs.is_finite() && duration_secs > 0.0 {
        duration_secs
    } else {
        0.0
    };
    let clean_pos = if clean_dur > 10.0 && position_secs > clean_dur - 10.0 {
        0.0
    } else if position_secs.is_finite() && position_secs >= 0.0 {
        position_secs
    } else {
        0.0
    };

    let existing = entries
        .iter()
        .position(|e| e.path.eq_ignore_ascii_case(path))
        .map(|idx| entries.remove(idx));

    let display = if !title.trim().is_empty() {
        title.to_string()
    } else if let Some(ref prev) = existing
        && !prev.title.trim().is_empty()
    {
        prev.title.clone()
    } else {
        Path::new(path)
            .file_name()
            .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
    };

    let (final_pos, final_dur, final_choices) = if let Some(prev) = existing {
        if clean_dur <= 0.0 {
            // Stream has not finished probing/loading yet (or live stream): promote to front of
            // recent history without erasing previously saved resume position or track preferences!
            let merged_choices = if choices == PlaybackChoices::default() {
                prev.choices
            } else {
                choices
            };
            (
                if clean_pos > 0.0 {
                    clean_pos
                } else {
                    prev.position_secs
                },
                prev.duration_secs,
                merged_choices,
            )
        } else {
            let merged_choices = if choices.audio.is_none() && choices.subtitle.is_none() {
                PlaybackChoices {
                    audio: prev.choices.audio,
                    subtitle: prev.choices.subtitle,
                    delay_ms: if choices.delay_ms != 0 {
                        choices.delay_ms
                    } else {
                        prev.choices.delay_ms
                    },
                }
            } else {
                choices
            };
            (clean_pos, clean_dur, merged_choices)
        }
    } else {
        (clean_pos, clean_dur, choices)
    };

    entries.insert(
        0,
        WatchHistoryEntry {
            path: path.to_string(),
            title: display,
            position_secs: final_pos,
            duration_secs: final_dur,
            choices: final_choices,
        },
    );
    if entries.len() > MAX_HISTORY_ENTRIES {
        entries.truncate(MAX_HISTORY_ENTRIES);
    }
    true
}

/// Inserts or promotes a media item to the front of recent history with its latest playback position.
pub fn record_watch_progress(
    entries: &mut Vec<WatchHistoryEntry>,
    path: &str,
    title: &str,
    position_secs: f64,
    duration_secs: f64,
    choices: PlaybackChoices,
) {
    if merge_watch_progress(entries, path, title, position_secs, duration_secs, choices) {
        save_history(entries);
    }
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

    #[test]
    fn test_mojibake_and_legacy_gbk_self_healing() -> Result<(), &'static str> {
        // 1. Multi-layer UTF-8 -> CP1252 -> UTF-8 mojibake (exact regression from PowerShell 5.1 ANSI read)
        let clean = r"\\192.168.0.99\Movie\海扁王2.mp4";
        let mut garbled = clean.to_string();
        for _ in 0..4 {
            // Simulate decoding UTF-8 bytes as Latin-1/CP1252 and re-encoding as UTF-8
            let mut next = String::new();
            for &b in garbled.as_bytes() {
                let ch = match b {
                    0x80 => '€',
                    0x82 => '‚',
                    0x83 => 'ƒ',
                    0x84 => '„',
                    0x85 => '…',
                    0x86 => '†',
                    0x87 => '‡',
                    0x88 => 'ˆ',
                    0x89 => '‰',
                    0x8A => 'Š',
                    0x8B => '‹',
                    0x8C => 'Œ',
                    0x8E => 'Ž',
                    0x91 => '‘',
                    0x92 => '’',
                    0x93 => '“',
                    0x94 => '”',
                    0x95 => '•',
                    0x96 => '–',
                    0x97 => '—',
                    0x98 => '˜',
                    0x99 => '™',
                    0x9A => 'š',
                    0x9B => '›',
                    0x9C => 'œ',
                    0x9E => 'ž',
                    0x9F => 'Ÿ',
                    other => other as char,
                };
                next.push(ch);
            }
            garbled = next;
        }
        if repair_utf8_mojibake(&garbled) != clean {
            return Err("Failed to unwrap 4-layer UTF-8/CP1252 mojibake");
        }

        // 2. Clean CJK and genuine European accented text must stay 100% untouched
        if normalize_media_metadata("海扁王2.mp4") != "海扁王2.mp4" {
            return Err("Clean CJK string was unexpectedly altered");
        }
        if normalize_media_metadata("Frédéric Chopin · Op. 9") != "Frédéric Chopin · Op. 9" {
            return Err("European accented Latin-1 string was unexpectedly altered");
        }

        // 3. Legacy GBK-in-Latin1 MP3 ID3 tag (`"筷子兄弟"` = `[0xBF, 0xEA, 0xD7, 0xD3, 0xD0, 0xD6, 0xB5, 0xDC]`)
        #[cfg(target_os = "windows")]
        {
            let gbk_latin1: String = [0xBF_u8, 0xEA, 0xD7, 0xD3, 0xD0, 0xD6, 0xB5, 0xDC]
                .into_iter()
                .map(char::from)
                .collect();
            if normalize_media_metadata(&gbk_latin1) != "筷子兄弟" {
                return Err("Failed to decode legacy GBK-in-Latin1 MP3 ID3 tag");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod choice_tests {
    use super::*;
    use crate::player::MediaTrack;
    #[test]
    fn legacy_history_and_track_changes() -> Result<(), serde_json::Error> {
        let entry: WatchHistoryEntry = serde_json::from_str(
            r#"{"path":"a","position_secs":11,"duration_secs":60,"title":"a"}"#,
        )?;
        assert_eq!(entry.choices, PlaybackChoices::default());
        let mut tracks = vec![
            MediaTrack {
                id: 1,
                kind: "audio".into(),
                label: "jpn · Main · AAC".into(),
                selected: true,
            },
            MediaTrack {
                id: 2,
                kind: "sub".into(),
                label: "中文".into(),
                selected: false,
            },
        ];
        let choice = PlaybackChoices::capture(&tracks, -175);
        let copy: PlaybackChoices = serde_json::from_str(&serde_json::to_string(&choice)?)?;
        assert_eq!(choice, copy);
        assert_eq!(copy.subtitle.as_deref(), Some(""));
        assert_eq!(PlaybackChoices::resolve(&tracks, "sub", ""), Some(-1));
        tracks[0].id = 4;
        assert_eq!(
            PlaybackChoices::resolve(&tracks, "audio", "jpn · Main · AAC"),
            Some(4)
        );
        tracks.push(tracks[0].clone());
        assert_eq!(
            PlaybackChoices::resolve(&tracks, "audio", "jpn · Main · AAC"),
            None
        );
        assert_eq!(
            PlaybackChoices::resolve(&tracks, "sub", "removed.srt"),
            None
        );
        Ok(())
    }

    #[test]
    fn cross_episode_series_inheritance_and_commentary_avoidance() -> Result<(), &'static str> {
        let ep1 = r"\\192.168.0.99\Series\Shogun\Shogun.S01E01.2160p.HDR.mkv";
        let ep2 = r"\\192.168.0.99\Series\Shogun\Shogun.S01E02.2160p.HDR.mkv";
        let movie = r"\\192.168.0.99\Movies\Inception.2010.2160p.mkv";

        if extract_series_key(ep1) != extract_series_key(ep2) || extract_series_key(ep1).is_none() {
            return Err("Expected S01E01 and S01E02 to share the same series key");
        }
        if extract_series_key(movie).is_some() {
            return Err("Standalone movie must not produce an episodic series key");
        }

        // Chinese episodic naming: 第01集 -> 第02集
        let cn1 = r"D:\Anime\进击的巨人\进击的巨人 第01集.mkv";
        let cn2 = r"D:\Anime\进击的巨人\进击的巨人 第02集.mkv";
        if extract_series_key(cn1) != extract_series_key(cn2) || extract_series_key(cn1).is_none() {
            return Err("Expected Chinese episodic files to share the same series key");
        }

        let history = vec![WatchHistoryEntry {
            path: ep1.to_string(),
            title: "Shogun S01E01".to_string(),
            position_secs: 1800.0,
            duration_secs: 3600.0,
            choices: PlaybackChoices {
                audio: Some("jpn · Main · FLAC".to_string()),
                subtitle: Some("简体中文 · ASS".to_string()),
                delay_ms: -250,
            },
        }];

        let inherited = find_inherited_choices(&history, ep2)
            .ok_or("Episode 2 should inherit preferences from Episode 1")?;
        if inherited.delay_ms != -250 {
            return Err("Subtitle delay was not inherited across episodes");
        }

        // Episode 2 has reordered tracks, different codec label, AND a Japanese commentary trap!
        let ep2_tracks = vec![
            MediaTrack {
                id: 1,
                kind: "audio".into(),
                label: "eng · Dub · EAC3".into(),
                selected: true,
            },
            MediaTrack {
                id: 2,
                kind: "audio".into(),
                label: "jpn · Director Commentary · AAC".into(),
                selected: false,
            },
            MediaTrack {
                id: 3,
                kind: "audio".into(),
                label: "jpn · Stereo · EAC3".into(),
                selected: false,
            },
            MediaTrack {
                id: 10,
                kind: "sub".into(),
                label: "繁體中文 · SRT".into(),
                selected: false,
            },
            MediaTrack {
                id: 11,
                kind: "sub".into(),
                label: "简体中文 · SRT".into(),
                selected: false,
            },
        ];

        let audio_id = inherited
            .audio
            .as_deref()
            .and_then(|l| PlaybackChoices::resolve(&ep2_tracks, "audio", l));
        let sub_id = inherited
            .subtitle
            .as_deref()
            .and_then(|l| PlaybackChoices::resolve(&ep2_tracks, "sub", l));
        if audio_id != Some(3) {
            return Err(
                "Cross-episode audio resolution must pick Japanese main track and avoid commentary",
            );
        }
        if sub_id != Some(11) {
            return Err(
                "Cross-episode subtitle resolution must prefer Simplified Chinese over Traditional",
            );
        }

        // Guard against Codex-flagged edge cases:
        if extract_series_key(r"D:\Movies\Dune.1920x1080.BluRay.mkv").is_some()
            || extract_series_key(r"D:\Movies\Dune.3840x2160.HDR.mkv").is_some()
        {
            return Err("Resolution NxM must not be misclassified as a TV episode");
        }
        if is_commentary_track_label("eng · Director's Cut · TrueHD") {
            return Err("Director's Cut must not be misclassified as commentary");
        }
        if is_simplified_sub_variant("English (Script) · Disc 1")
            || is_traditional_sub_variant("English (Pitch) · Match")
        {
            return Err("sc/tc substring false positive on English words");
        }
        let tc_only = vec![MediaTrack {
            id: 20,
            kind: "sub".into(),
            label: "繁體中文 · CHT · SRT".into(),
            selected: false,
        }];
        if PlaybackChoices::resolve(&tc_only, "sub", "简体中文 · CHS · ASS").is_some() {
            return Err(
                "Single Traditional Chinese track must not match Simplified Chinese preference",
            );
        }
        Ok(())
    }

    #[test]
    fn twenty_round_full_restart_history_persistence() -> Result<(), String> {
        let mut history: Vec<WatchHistoryEntry> = Vec::new();
        for round in 1..=20_u32 {
            let pos = f64::from(round) * 42.5;
            let delay = i64::from(round) * -50;
            history.retain(|h| h.path != r"D:\Shows\Shogun.S01E01.mkv");
            history.insert(
                0,
                WatchHistoryEntry {
                    path: r"D:\Shows\Shogun.S01E01.mkv".to_string(),
                    title: "Shogun S01E01".to_string(),
                    position_secs: pos,
                    duration_secs: 3600.0,
                    choices: PlaybackChoices {
                        audio: Some("jpn · Main".to_string()),
                        subtitle: Some("简体中文".to_string()),
                        delay_ms: delay,
                    },
                },
            );
            let json = serde_json::to_string(&history).map_err(|e| e.to_string())?;
            let reloaded: Vec<WatchHistoryEntry> =
                serde_json::from_str(&json).map_err(|e| e.to_string())?;
            let first = reloaded.first().ok_or("missing reloaded history entry")?;
            if (first.position_secs - pos).abs() > 1e-6 || first.choices.delay_ms != delay {
                return Err(format!("Round {round} restart persistence mismatch"));
            }
            history = reloaded;
        }
        Ok(())
    }

    #[test]
    fn subtitle_style_bold_and_position_config_roundtrip() -> Result<(), String> {
        if SUBTITLE_STYLE_PRESETS.len() != 4 {
            return Err("Expected 4 macOS-parity cinema subtitle style presets".into());
        }
        if !subtitle_style_spec(3).has_glass_box || subtitle_style_spec(99).index != 0 {
            return Err("Subtitle style spec lookup/clamping mismatch".into());
        }
        // Legacy v1.5.x Cinema Yellow (#FFE066) and #FDE047 migrate cleanly to Cinema Gold (preset 2),
        // while deprecated rainbow blue (#38BDF8) resets to Cinema White (preset 0).
        for yellow_hex in ["#FFE066", "#FDE047", "#FFB547"] {
            let mut legacy_gold = SakerConfig {
                sub_color: yellow_hex.to_string(),
                sub_style_preset: 0,
                ..SakerConfig::default()
            };
            normalize_loaded_subtitle_style(&mut legacy_gold);
            if legacy_gold.sub_style_preset != 2 || legacy_gold.sub_color != "#FDE047" {
                return Err(format!(
                    "Legacy {yellow_hex} failed to migrate to Cinema Gold preset 2"
                ));
            }
        }
        let mut legacy_rainbow = SakerConfig {
            sub_color: "#38BDF8".to_string(),
            sub_style_preset: 0,
            ..SakerConfig::default()
        };
        normalize_loaded_subtitle_style(&mut legacy_rainbow);
        if legacy_rainbow.sub_style_preset != 0 || legacy_rainbow.sub_color != "#F8FAFC" {
            return Err("Deprecated rainbow color failed to normalize to Cinema White".into());
        }
        let cfg = SakerConfig {
            sub_color: "#FDE047".to_string(),
            sub_style_preset: 2,
            sub_bold: true,
            sub_pos: 108,
            sub_auto_fit: false,
            ..SakerConfig::default()
        };
        let json = serde_json::to_string(&cfg).map_err(|e| e.to_string())?;
        let back: SakerConfig = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        if back.sub_color != "#FDE047"
            || back.sub_style_preset != 2
            || !back.sub_bold
            || back.sub_pos != 108
            || back.sub_auto_fit
        {
            return Err("Subtitle style/bold/pos roundtrip mismatch".into());
        }
        // Backward compatibility with v1.5.1 config JSON lacking `sub_style_preset` / `sub_bold`
        let legacy_back: SakerConfig =
            serde_json::from_str(r#"{"sub_pos":112,"sub_auto_fit":false}"#)
                .map_err(|e| e.to_string())?;
        if legacy_back.sub_style_preset != 0 || legacy_back.sub_bold || legacy_back.sub_pos != 112 {
            return Err("Legacy config backward-compat defaults failed".into());
        }
        Ok(())
    }

    #[test]
    fn test_unloaded_snapshot_preserves_saved_resume_and_choices() -> Result<(), String> {
        let mut hist = Vec::new();
        let saved_choices = PlaybackChoices {
            audio: Some("JPN · FLAC".into()),
            subtitle: Some("简体中文 · ASS".into()),
            delay_ms: -250,
        };
        merge_watch_progress(
            &mut hist,
            r"\\NAS\Anime\Show_S01E01.mkv",
            "Show S01E01",
            642.5,
            1440.0,
            saved_choices.clone(),
        );
        merge_watch_progress(
            &mut hist,
            r"D:\Movies\Other.mp4",
            "Other",
            120.0,
            3600.0,
            PlaybackChoices::default(),
        );
        // Simulate closing or switching away while slow NAS file is still opening (`pos=0, dur=0, default choices`)
        merge_watch_progress(
            &mut hist,
            r"\\NAS\Anime\Show_S01E01.mkv",
            "",
            0.0,
            0.0,
            PlaybackChoices::default(),
        );
        let top = hist.first().ok_or("expected promoted history entry")?;
        if !top
            .path
            .eq_ignore_ascii_case(r"\\NAS\Anime\Show_S01E01.mkv")
        {
            return Err("unloaded open should still promote item to top of recent list".into());
        }
        if (top.position_secs - 642.5).abs() > 0.01 || (top.duration_secs - 1440.0).abs() > 0.01 {
            return Err(format!(
                "saved resume position/duration wiped by unloaded snapshot: pos={}, dur={}",
                top.position_secs, top.duration_secs
            ));
        }
        if top.choices != saved_choices {
            return Err("saved audio/subtitle choices wiped by unloaded snapshot".into());
        }
        Ok(())
    }
}
