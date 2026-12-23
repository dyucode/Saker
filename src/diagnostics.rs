//! Zero-Telemetry, Closed-Vocabulary Zero-PII Local Diagnostic Snapshot Generator (`Layer 1`).
//!
//! Security & Privacy Architecture:
//! - **0 background telemetry, 0 silent network calls, 0 disk writes**.
//! - **100% Closed-Vocabulary Output**: Every non-numeric string in [`DiagnosticReport`] comes
//!   exclusively from compile-time `&'static str` allowlists (`classify_source_privacy_safe`,
//!   `allowlisted_vo`, `allowlisted_hwdec`, `allowlisted_video_codec`, `allowlisted_audio_codec`,
//!   `allowlisted_audio_format`, `allowlisted_pixel_format`, `allowlisted_color_primaries`,
//!   `allowlisted_color_gamma`, `allowlisted_shader_preset`, `format_gpu_adapter_privacy_safe`,
//!   `summarize_tracks_privacy_safe`, and `classify_error_privacy_safe`).
//! - **Zero Freeform Error Leakage**: Engine error strings (`init_error` / `last_error`) are NEVER
//!   emitted verbatim or via numeric substring scraping; instead [`classify_error_privacy_safe`]
//!   returns `Option<&'static str>` from the closed [`DiagnosticErrorKind`] enum.
//! - **Complete Preview**: The UI captures one immutable [`DiagnosticReport`] when opening the
//!   modal and renders all 12 exported diagnostic fields without truncation inside a scrollable
//!   container, alongside bounded GitHub Issue URL generation (`<= 3600` bytes).

use crate::audio_dsp::ReplayGainMode;
use crate::player::{MediaTrack, PlaybackSnapshot};
use crate::storage::{
    SakerConfig, extract_track_lang_family, is_commentary_track_label, subtitle_style_spec,
};
use crate::updater::{APP_VERSION, InstallChannel, detect_install_channel};
use std::fmt::Write as _;
use std::sync::OnceLock;

pub const BUILD_GIT_REV: &str = env!("SAKER_REV");
pub const BUILD_TARGET: &str = env!("SAKER_TARGET");

const ISSUE_TEMPLATE_BASE_URL: &str =
    "https://github.com/dyucode/Saker/issues/new?template=bug_report.yml";

/// Conservative byte budget for `ShellExecuteW` + GitHub Issue URL query parameters (prevents HTTP 414).
pub const MAX_PREFILLED_ISSUE_URL_BYTES: usize = 3600;

/// Compile-time allowlist of recognized media, audio, playlist, and subtitle extensions.
const KNOWN_MEDIA_EXTS: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "mts", "flv", "wmv", "asf", "mpg",
    "mpeg", "3gp", "rmvb", "rm", "vob", "iso", "ogv", "flac", "mp3", "m4a", "aac", "alac", "wav",
    "aiff", "aif", "ogg", "oga", "opus", "ape", "wv", "tta", "tak", "dsf", "dff", "wma", "ac3",
    "eac3", "dts", "thd", "truehd", "mlp", "cue", "m3u", "m3u8", "pls", "mpd", "srt", "ass", "ssa",
    "vtt", "sub", "idx", "sup", "lrc",
];

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const KNOWN_GPU_WORDS: &[&str] = &[
    "GeForce",
    "RTX",
    "GTX",
    "GT",
    "Quadro",
    "Tesla",
    "Titan",
    "Radeon",
    "RX",
    "Vega",
    "Pro",
    "Arc",
    "Iris",
    "Xe",
    "UHD",
    "HD",
    "Adreno",
    "Snapdragon",
    "Graphics",
    "Basic",
    "Render",
    "Driver",
    "Laptop",
    "Mobile",
    "Max-Q",
    "SUPER",
    "Ti",
    "XT",
    "XTX",
    "GRE",
    "SE",
    "LE",
    "Integrated",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemEnvironment {
    pub os_summary: String,
    pub gpu_summary: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveEngineKind {
    Idle,
    RustVideo,
    RustAudio,
    Mpv,
}

impl ActiveEngineKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::RustVideo => "RustVideo",
            Self::RustAudio => "RustAudio",
            Self::Mpv => "libmpv",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowDisplayMode {
    Windowed,
    Fullscreen,
    PictureInPicture,
}

impl WindowDisplayMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windowed => "Windowed",
            Self::Fullscreen => "Fullscreen",
            Self::PictureInPicture => "PiP",
        }
    }
}

/// Closed set of playback/initialization failure categories — prevents arbitrary error text from
/// leaking paths, URLs, credentials, media metadata, or device nicknames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticErrorKind {
    AccessDenied,
    AuthRequired,
    NotFound,
    TlsOrCertificate,
    NetworkTimeout,
    NetworkIoError,
    AudioDeviceFailed,
    VideoHostOrGpuFailed,
    DecoderInitFailed,
    UnsupportedFormat,
    CorruptOrInvalidData,
    EngineInitFailed,
    UnclassifiedError,
}

impl DiagnosticErrorKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AccessDenied => "access_denied",
            Self::AuthRequired => "authentication_failed",
            Self::NotFound => "file_or_stream_not_found",
            Self::TlsOrCertificate => "tls_or_cert_error",
            Self::NetworkTimeout => "network_timeout",
            Self::NetworkIoError => "network_io_error",
            Self::AudioDeviceFailed => "audio_device_init_failed",
            Self::VideoHostOrGpuFailed => "video_host_or_d3d11_failed",
            Self::DecoderInitFailed => "decoder_or_hwdec_init_failed",
            Self::UnsupportedFormat => "unsupported_codec_or_format",
            Self::CorruptOrInvalidData => "corrupt_or_invalid_media",
            Self::EngineInitFailed => "engine_init_failed",
            Self::UnclassifiedError => "unclassified_playback_error",
        }
    }
}

pub struct DiagnosticInput<'a> {
    pub snapshot: &'a PlaybackSnapshot,
    pub config: &'a SakerConfig,
    pub tracks: &'a [MediaTrack],
    pub active_sub_is_bitmap: bool,
    pub active_sub_lines: usize,
    pub sub_delay_ms: i64,
    pub effective_sub_scale: f32,
    pub effective_sub_pos: i32,
    pub sub_editor_open: bool,
    pub engine_kind: ActiveEngineKind,
    pub viewport_width: i32,
    pub viewport_height: i32,
    pub dpi_scale: f32,
    pub window_mode: WindowDisplayMode,
    pub init_error: Option<&'a str>,
    pub fallback_note: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticLine {
    pub label: &'static str,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueUrlPrefillMode {
    /// Both `env` and `media` query parameters fit within [`MAX_PREFILLED_ISSUE_URL_BYTES`].
    FullEnvAndMedia,
    /// Only `env` fit within the URL budget; user pastes `media` from clipboard.
    EnvOnlyPasteMedia,
    /// Neither query parameter fit; bare `bug_report.yml` URL opened with full report on clipboard.
    TemplateOnlyPasteBoth,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticReport {
    pub lines: Vec<DiagnosticLine>,
    /// All 12 formatted `Label: Value` lines displayed inside the in-app Diagnostic Preview Modal.
    pub plain_preview: String,
    /// Fenced Markdown block copied to the clipboard for pasting into Issues or Discussions.
    pub clipboard_markdown: String,
    /// Single-line `env` field pre-filled into `.github/ISSUE_TEMPLATE/bug_report.yml`.
    pub issue_env_field: String,
    /// Multi-line `media` field pre-filled into `.github/ISSUE_TEMPLATE/bug_report.yml`.
    pub issue_media_field: String,
    /// Complete RFC-3986 percent-encoded GitHub New Issue URL (strictly bounded to `<= 3600` bytes).
    pub prefilled_issue_url: String,
    /// Indicates which query fields were pre-filled into `prefilled_issue_url`.
    pub issue_url_mode: IssueUrlPrefillMode,
}

/// Returns cached OS build & DXGI GPU adapter hardware summary (probed at most once per process).
#[must_use]
pub fn cached_system_environment() -> &'static SystemEnvironment {
    static ENV_CACHE: OnceLock<SystemEnvironment> = OnceLock::new();
    ENV_CACHE.get_or_init(probe_system_environment)
}

#[cfg(target_os = "windows")]
fn probe_system_environment() -> SystemEnvironment {
    SystemEnvironment {
        os_summary: probe_windows_version_summary(),
        gpu_summary: probe_dxgi_adapters_summary(),
    }
}

#[cfg(not(target_os = "windows"))]
fn probe_system_environment() -> SystemEnvironment {
    SystemEnvironment {
        os_summary: format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
        gpu_summary: "System GPU".to_string(),
    }
}

#[cfg(target_os = "windows")]
fn probe_windows_version_summary() -> String {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    const VER_NT_WORKSTATION: u8 = 1;

    #[repr(C)]
    struct RtlOsVersionInfoExW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
        w_service_pack_major: u16,
        w_service_pack_minor: u16,
        w_suite_mask: u16,
        w_product_type: u8,
        w_reserved: u8,
    }

    type RtlGetVersionFn = unsafe extern "system" fn(*mut RtlOsVersionInfoExW) -> i32;

    let ntdll_wide: [u16; 10] = [
        b'n' as u16,
        b't' as u16,
        b'd' as u16,
        b'l' as u16,
        b'l' as u16,
        b'.' as u16,
        b'd' as u16,
        b'l' as u16,
        b'l' as u16,
        0,
    ];

    // SAFETY: `ntdll.dll` is permanently loaded in every Win32 process; `RtlGetVersion` accepts
    // `RTL_OSVERSIONINFOEXW` (`dwOSVersionInfoSize == 284`) and writes only numeric version fields.
    unsafe {
        let hmod = GetModuleHandleW(ntdll_wide.as_ptr());
        if !hmod.is_null()
            && let Some(proc) = GetProcAddress(hmod, c"RtlGetVersion".as_ptr().cast::<u8>())
        {
            let rtl_get_version: RtlGetVersionFn =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, RtlGetVersionFn>(proc);
            let mut info = RtlOsVersionInfoExW {
                dw_os_version_info_size: std::mem::size_of::<RtlOsVersionInfoExW>() as u32,
                dw_major_version: 0,
                dw_minor_version: 0,
                dw_build_number: 0,
                dw_platform_id: 0,
                sz_csd_version: [0; 128],
                w_service_pack_major: 0,
                w_service_pack_minor: 0,
                w_suite_mask: 0,
                w_product_type: 0,
                w_reserved: 0,
            };
            if rtl_get_version(&raw mut info) == 0 && info.dw_major_version > 0 {
                let win_gen =
                    if info.w_product_type != 0 && info.w_product_type != VER_NT_WORKSTATION {
                        "Windows Server"
                    } else if info.dw_major_version >= 10 && info.dw_build_number >= 22_000 {
                        "Windows 11"
                    } else if info.dw_major_version == 10 {
                        "Windows 10"
                    } else {
                        "Windows"
                    };
                return format!(
                    "{win_gen} (NT {}.{} Build {} · {})",
                    info.dw_major_version,
                    info.dw_minor_version,
                    info.dw_build_number,
                    std::env::consts::ARCH
                );
            }
        }
    }
    format!("Windows ({})", std::env::consts::ARCH)
}

#[cfg(target_os = "windows")]
fn probe_dxgi_adapters_summary() -> String {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

    const DXGI_ADAPTER_FLAG_SOFTWARE_BIT: u32 = 2;

    let mut hw_adapters: Vec<String> = Vec::new();
    let mut sw_fallback: Option<String> = None;

    // SAFETY: Standard read-only `CreateDXGIFactory1` + `EnumAdapters1` + `GetDesc1` enumeration.
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut idx: u32 = 0;
            while idx < 8 {
                let Ok(adapter) = factory.EnumAdapters1(idx) else {
                    break;
                };
                idx += 1;
                let Ok(desc) = adapter.GetDesc1() else {
                    continue;
                };
                let nul_pos = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let raw_name = String::from_utf16_lossy(&desc.Description[..nul_pos]);
                let vram_mb = desc.DedicatedVideoMemory / (1024 * 1024);
                let shared_mb = desc.SharedSystemMemory / (1024 * 1024);
                let entry = format_gpu_adapter_privacy_safe(
                    desc.VendorId,
                    desc.DeviceId,
                    raw_name.trim(),
                    vram_mb,
                    shared_mb,
                );

                let is_software =
                    (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE_BIT) != 0 || desc.VendorId == 0x1414;
                if is_software {
                    if sw_fallback.is_none() {
                        sw_fallback = Some(entry);
                    }
                } else if !hw_adapters.contains(&entry) && hw_adapters.len() < 2 {
                    hw_adapters.push(entry);
                }
            }
        }
    }

    if !hw_adapters.is_empty() {
        hw_adapters.join(" + ")
    } else if let Some(sw) = sw_fallback {
        sw
    } else {
        "Unknown DXGI Adapter".to_string()
    }
}

/// Formats a GPU adapter summary strictly from static vendor names, canonical `&'static str` GPU
/// family words (accepted only for recognized silicon vendors), PCI `VendorId:DeviceId`, and
/// numeric memory sizes — never passing through arbitrary model tokens or driver nicknames.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[must_use]
pub fn format_gpu_adapter_privacy_safe(
    vendor_id: u32,
    device_id: u32,
    raw_desc: &str,
    vram_mb: usize,
    shared_mb: usize,
) -> String {
    let (vendor_name, is_known_silicon_vendor) = match vendor_id {
        0x10DE => ("NVIDIA", true),
        0x1002 | 0x1022 => ("AMD", true),
        0x8086 => ("Intel", true),
        0x5143 | 0x4D4F_4351 => ("Qualcomm", true),
        0x1414 => ("Microsoft", true),
        0x106B => ("Apple", true),
        _ => ("PCI", false),
    };

    let mut safe_tokens: Vec<&'static str> = Vec::new();
    if is_known_silicon_vendor {
        for raw_tok in raw_desc.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
            let tok = raw_tok.trim_matches('-');
            if tok.is_empty() || tok.eq_ignore_ascii_case(vendor_name) {
                continue;
            }
            if let Some(&canonical) = KNOWN_GPU_WORDS
                .iter()
                .find(|&&w| w.eq_ignore_ascii_case(tok))
                && !safe_tokens.contains(&canonical)
            {
                safe_tokens.push(canonical);
                if safe_tokens.len() >= 5 {
                    break;
                }
            }
        }
    }

    let model_part = if safe_tokens.is_empty() {
        vendor_name.to_string()
    } else {
        format!("{vendor_name} {}", safe_tokens.join(" "))
    };
    let mem_part = if vram_mb > 0 {
        format!("{vram_mb} MB VRAM")
    } else if shared_mb > 0 {
        format!("{shared_mb} MB Shared")
    } else {
        "0 MB".to_string()
    };
    format!(
        "{model_part} [{:04X}:{:04X}] ({mem_part})",
        vendor_id & 0xFFFF,
        device_id & 0xFFFF
    )
}

#[must_use]
pub const fn install_channel_label(channel: InstallChannel) -> &'static str {
    match channel {
        InstallChannel::MicrosoftStore(_) => "Microsoft Store (MSIX)",
        InstallChannel::InnoInstalled => "Inno Setup",
        InstallChannel::Portable => "Portable",
    }
}

/// Classifies a media path or URL into `(transport_kind, container_ext)` using exclusively
/// compile-time `&'static str` values — guaranteeing zero filename, path, host, IP, or token leakage.
#[must_use]
pub fn classify_source_privacy_safe(raw_path: &str) -> (&'static str, &'static str) {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return ("None", "none");
    }

    let is_unc = trimmed.starts_with(r"\\") || trimmed.starts_with("//");
    let scheme_transport = if is_unc
        || starts_with_ascii_nocase(trimmed, "smb://")
        || starts_with_ascii_nocase(trimmed, "cifs://")
    {
        Some("SMB/UNC")
    } else if starts_with_ascii_nocase(trimmed, "https://") {
        Some("HTTPS/Remote")
    } else if starts_with_ascii_nocase(trimmed, "http://") {
        Some("HTTP/Remote")
    } else if starts_with_ascii_nocase(trimmed, "rtsp://")
        || starts_with_ascii_nocase(trimmed, "rtsps://")
        || starts_with_ascii_nocase(trimmed, "rtmp://")
        || starts_with_ascii_nocase(trimmed, "rtmps://")
        || starts_with_ascii_nocase(trimmed, "rtp://")
        || starts_with_ascii_nocase(trimmed, "udp://")
        || starts_with_ascii_nocase(trimmed, "mms://")
    {
        Some("RTSP/Stream")
    } else if starts_with_ascii_nocase(trimmed, "webdav://")
        || starts_with_ascii_nocase(trimmed, "dav://")
        || starts_with_ascii_nocase(trimmed, "davs://")
    {
        Some("WebDAV/Remote")
    } else if has_uri_scheme(trimmed) {
        Some("Network/URI")
    } else {
        None
    };

    let is_network_uri = scheme_transport.is_some() && !is_unc;
    let transport = scheme_transport.unwrap_or("LocalDisk");
    let ext = extract_allowlisted_extension(trimmed, is_network_uri);
    (transport, ext)
}

fn extract_allowlisted_extension(raw_path: &str, is_network_uri: bool) -> &'static str {
    let without_query = raw_path
        .split(['?', '#'])
        .next()
        .unwrap_or(raw_path)
        .trim_end_matches(['/', '\\']);

    let path_tail = if let Some(scheme_sep) = without_query.find("://") {
        let after_scheme = &without_query[scheme_sep + 3..];
        let Some(first_slash) = after_scheme.find(['/', '\\']) else {
            return "stream";
        };
        &after_scheme[first_slash + 1..]
    } else {
        without_query
    };

    let last_seg = path_tail.rsplit(['/', '\\']).next().unwrap_or(path_tail);

    if let Some((_, candidate)) = last_seg.rsplit_once('.')
        && !candidate.is_empty()
    {
        for &known in KNOWN_MEDIA_EXTS {
            if candidate.eq_ignore_ascii_case(known) {
                return known;
            }
        }
        return if is_network_uri { "stream" } else { "other" };
    }

    if is_network_uri { "stream" } else { "other" }
}

/// Summarizes audio & subtitle tracks into privacy-safe counts, normalized language tags, and
/// static format classes — NEVER emitting raw `MediaTrack.label`.
#[must_use]
pub fn summarize_tracks_privacy_safe(
    tracks: &[MediaTrack],
    active_sub_is_bitmap: bool,
) -> (String, String) {
    let mut audio_count: usize = 0;
    let mut active_audio: Option<&MediaTrack> = None;
    let mut sub_count: usize = 0;
    let mut active_sub: Option<&MediaTrack> = None;

    for t in tracks {
        if t.kind == "audio" {
            audio_count += 1;
            if t.selected {
                active_audio = Some(t);
            }
        } else if t.kind == "sub" {
            sub_count += 1;
            if t.selected {
                active_sub = Some(t);
            }
        }
    }

    let audio_summary = match (audio_count, active_audio) {
        (0, _) => "0".to_string(),
        (n, None) => format!("{n} (active: none)"),
        (n, Some(tr)) => {
            let lang = extract_track_lang_family(&tr.label).unwrap_or("und");
            let role = if is_commentary_track_label(&tr.label) {
                "commentary"
            } else {
                "main"
            };
            format!("{n} (active: {lang} · {role})")
        }
    };

    let sub_summary = match (sub_count, active_sub) {
        (0, _) => "0".to_string(),
        (n, None) => format!("{n} (active: off)"),
        (n, Some(tr)) => {
            let lang = classify_sub_language_tag(&tr.label);
            let kind = classify_sub_codec_kind(&tr.label, active_sub_is_bitmap);
            format!("{n} (active: {lang} · {kind})")
        }
    };

    (audio_summary, sub_summary)
}

fn classify_sub_language_tag(label: &str) -> &'static str {
    let base = extract_track_lang_family(label).unwrap_or("und");
    if base == "zh" {
        let low = label.to_ascii_lowercase();
        let is_hans = low.contains("zh-cn")
            || low.contains("zh_cn")
            || label.contains('简')
            || has_ascii_word(&low, &["chs", "hans", "sc", "gb"]);
        let is_hant = low.contains("zh-tw")
            || low.contains("zh_tw")
            || low.contains("zh-hk")
            || low.contains("zh_hk")
            || label.contains('繁')
            || has_ascii_word(&low, &["cht", "hant", "tc", "big5"]);
        if is_hans && !is_hant {
            "zh-Hans"
        } else if is_hant && !is_hans {
            "zh-Hant"
        } else {
            "zh"
        }
    } else {
        base
    }
}

fn classify_sub_codec_kind(label: &str, active_sub_is_bitmap: bool) -> &'static str {
    if active_sub_is_bitmap {
        return "PGS/Bitmap";
    }
    let low = label.to_ascii_lowercase();
    if has_ascii_word(
        &low,
        &[
            "pgs",
            "hdmv_pgs_subtitle",
            "sup",
            "dvd_subtitle",
            "vobsub",
            "dvb_subtitle",
            "xsub",
        ],
    ) {
        "PGS/Bitmap"
    } else if has_ascii_word(&low, &["ass", "ssa"]) {
        "ASS/SSA"
    } else if has_ascii_word(&low, &["vtt", "webvtt"]) {
        "WebVTT"
    } else if has_ascii_word(&low, &["srt", "subrip"]) {
        "SRT"
    } else {
        "Text"
    }
}

fn has_ascii_word(lower: &str, targets: &[&str]) -> bool {
    lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|tok| targets.contains(&tok))
}

/// Maps an arbitrary engine or initialization error string into a compile-time `&'static str`
/// [`DiagnosticErrorKind`] identifier.
///
/// Returning `Option<&'static str>` guarantees at the Rust type-system level that **zero characters
/// or numeric substrings** from `raw` (including hex tokens, query parameters, paths, IPv6 URLs,
/// media titles, or Bluetooth/USB device nicknames) can ever be exported.
#[must_use]
pub fn classify_error_privacy_safe(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let low = trimmed.to_ascii_lowercase();
    // Strip embedded URLs (`scheme://...`) before keyword matching so query parameters like
    // `?token=...` on an `HTTP 404` URL do not misclassify `NotFound` as `AuthRequired`.
    let low_no_urls = strip_urls_for_classification(&low);
    let had_url = low_no_urls.len() != low.len();

    let kind = if has_http_code(&low_no_urls, &[401, 403, 407])
        || low_no_urls.contains("unauthorized")
        || low_no_urls.contains("forbidden")
        || low_no_urls.contains("authentication")
        || low_no_urls.contains("auth failed")
        || low_no_urls.contains("invalid credentials")
        || low_no_urls.contains("login failed")
        || low_no_urls.contains("authorization:")
        || low_no_urls.contains("bearer ")
        || (!had_url && (low.contains("api_key=") || low.contains("token=")))
    {
        DiagnosticErrorKind::AuthRequired
    } else if has_http_code(&low_no_urls, &[404, 410])
        || low_no_urls.contains("not found")
        || low_no_urls.contains("no such file")
        || low_no_urls.contains("enoent")
        || has_os_error_code(&low_no_urls, 2)
        || has_os_error_code(&low_no_urls, 3)
        || trimmed.contains("文件不存在")
        || trimmed.contains("找不到")
    {
        DiagnosticErrorKind::NotFound
    } else if low_no_urls.contains("permission denied")
        || low_no_urls.contains("access is denied")
        || low_no_urls.contains("access denied")
        || low_no_urls.contains("cannot access")
        || low_no_urls.contains("eacces")
        || low_no_urls.contains("eperm")
        || has_os_error_code(&low_no_urls, 5)
        || trimmed.contains("拒绝访问")
        || trimmed.contains("无权限")
    {
        DiagnosticErrorKind::AccessDenied
    } else if low_no_urls.contains("certificate")
        || low_no_urls.contains("tls")
        || low_no_urls.contains("ssl")
        || low_no_urls.contains("handshake")
    {
        DiagnosticErrorKind::TlsOrCertificate
    } else if has_http_code(&low_no_urls, &[408, 504])
        || low_no_urls.contains("timed out")
        || low_no_urls.contains("timeout")
        || low_no_urls.contains("etimedout")
        || has_os_error_code(&low_no_urls, 10060)
        || trimmed.contains("超时")
    {
        DiagnosticErrorKind::NetworkTimeout
    } else if low_no_urls.contains("wasapi")
        || low_no_urls.contains("audclnt")
        || low_no_urls.contains("audio device")
        || low_no_urls.contains("audio output")
        || low_no_urls.contains("audio endpoint")
        || low_no_urls.contains("device unavailable")
        || low_no_urls.contains("0x8889")
        || trimmed.contains("音频设备")
    {
        DiagnosticErrorKind::AudioDeviceFailed
    } else if low_no_urls.contains("hwdec")
        || low_no_urls.contains("d3d11va")
        || low_no_urls.contains("dxva2")
        || low_no_urls.contains("nvdec")
        || low_no_urls.contains("media foundation")
        || low_no_urls.contains("mft")
        || low_no_urls.contains("decoder")
        || low_no_urls.contains("0xc00d")
        || trimmed.contains("解码")
    {
        DiagnosticErrorKind::DecoderInitFailed
    } else if low_no_urls.contains("win32 window handle")
        || low_no_urls.contains("swapchain")
        || low_no_urls.contains("directcomposition")
        || low_no_urls.contains("dcomp")
        || low_no_urls.contains("dxgi")
        || low_no_urls.contains("device_removed")
        || low_no_urls.contains("0x887a")
        || low_no_urls.contains("d3d11")
        || trimmed.contains("窗口句柄")
    {
        DiagnosticErrorKind::VideoHostOrGpuFailed
    } else if low_no_urls.contains("unsupported")
        || low_no_urls.contains("unrecognized")
        || low_no_urls.contains("unknown format")
        || low_no_urls.contains("unknown codec")
        || trimmed.contains("不支持")
    {
        DiagnosticErrorKind::UnsupportedFormat
    } else if low_no_urls.contains("corrupt")
        || low_no_urls.contains("invalid data")
        || low_no_urls.contains("invalid utf-8")
        || low_no_urls.contains("invalid header")
        || low_no_urls.contains("moov")
        || low_no_urls.contains("ebml")
        || low_no_urls.contains("truncated")
        || low_no_urls.contains("malformed")
        || low_no_urls.contains("demux")
        || low_no_urls.contains("failed to parse")
        || low_no_urls.contains("parser failed")
        || trimmed.contains("损坏")
    {
        DiagnosticErrorKind::CorruptOrInvalidData
    } else if had_url
        || low_no_urls.contains("connection refused")
        || low_no_urls.contains("connection reset")
        || low_no_urls.contains("network")
        || low_no_urls.contains("unreachable")
        || low_no_urls.contains("dns")
        || low_no_urls.contains("socket")
        || low_no_urls.contains("econn")
        || low_no_urls.contains("ehostunreach")
        || low_no_urls.contains("enetunreach")
        || has_os_error_code(&low_no_urls, 53)
        || has_os_error_code(&low_no_urls, 67)
        || low_no_urls.contains("server=")
        || low_no_urls.contains("smb")
        || low_no_urls.contains("webdav")
        || low_no_urls.contains("http")
        || low_no_urls.contains("rtsp")
    {
        DiagnosticErrorKind::NetworkIoError
    } else if low_no_urls.contains("libmpv")
        || low_no_urls.contains("mpv")
        || low_no_urls.contains(".dll")
    {
        DiagnosticErrorKind::EngineInitFailed
    } else {
        DiagnosticErrorKind::UnclassifiedError
    };

    Some(kind.as_str())
}

fn strip_urls_for_classification(lower: &str) -> String {
    let mut out = String::with_capacity(lower.len());
    let mut rest = lower;
    while let Some(pos) = rest.find("://") {
        let scheme_start = rest[..pos]
            .char_indices()
            .rev()
            .find(|&(_, c)| !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '.'))
            .map_or(0, |(idx, c)| idx + c.len_utf8());
        if pos > scheme_start && rest.as_bytes()[scheme_start].is_ascii_alphabetic() {
            out.push_str(&rest[..scheme_start]);
            let after = &rest[pos + 3..];
            let end_rel = after
                .find(|c: char| {
                    c.is_ascii_whitespace() || matches!(c, '"' | '\'' | '`' | ')' | '>')
                })
                .unwrap_or(after.len());
            rest = &after[end_rel..];
        } else {
            out.push_str(&rest[..pos + 3]);
            rest = &rest[pos + 3..];
        }
    }
    out.push_str(rest);
    out
}

fn has_http_code(lower: &str, targets: &[u16]) -> bool {
    for marker in ["http ", "http/1.0 ", "http/1.1 ", "http/2 "] {
        let mut search = lower;
        while let Some(idx) = search.find(marker) {
            let rest = &search[idx + marker.len()..];
            let digits: String = rest
                .bytes()
                .take_while(u8::is_ascii_digit)
                .take(4)
                .map(|b| b as char)
                .collect();
            if digits.len() == 3
                && let Ok(code) = digits.parse::<u16>()
                && targets.contains(&code)
            {
                return true;
            }
            search = rest;
        }
    }
    false
}

fn has_os_error_code(lower: &str, target: u32) -> bool {
    let needle = format!("os error {target}");
    let mut search = lower;
    while let Some(idx) = search.find(&needle) {
        let after = &search[idx + needle.len()..];
        if !after.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
            return true;
        }
        search = after;
    }
    false
}

// =============================================================================
// Strict Static Technical-Token Allowlists (`M1` — zero arbitrary pass-through)
// =============================================================================

#[must_use]
pub fn allowlisted_vo(raw: &str) -> &'static str {
    const TABLE: &[&str] = &[
        "gpu-next",
        "gpu",
        "d3d11",
        "d3d11-flip",
        "d3d11-flip (rust)",
        "d3d11-flip-hdr (rust)",
        "d3d11-optical (rust)",
        "d3d11-optical-hdr (rust)",
        "d3d11-flip+rtx-vsr (rust)",
        "d3d11-flip+rtx-hdr (rust)",
        "d3d11-flip+intel-vsr (rust)",
        "saker-rust-audio",
        "direct3d",
        "libmpv",
        "null",
        "none",
    ];
    let t = raw.trim();
    if t.is_empty() {
        return "none";
    }
    for &known in TABLE {
        if t.eq_ignore_ascii_case(known) {
            return known;
        }
    }
    "other"
}

#[must_use]
pub fn allowlisted_hwdec(raw: &str) -> &'static str {
    const TABLE: &[&str] = &[
        "no",
        "none",
        "d3d11va",
        "d3d11va-copy",
        "d3d11va-rust",
        "d3d11va-rust+rtx-vsr",
        "d3d11va-rust+rtx-hdr",
        "d3d11va-rust+intel-vsr",
        "symphonia-simd",
        "nvdec",
        "nvdec-copy",
        "dxva2",
        "dxva2-copy",
        "qsv",
        "qsv-copy",
        "vulkan",
        "vulkan-copy",
        "videotoolbox",
        "videotoolbox-copy",
        "vaapi",
        "vaapi-copy",
        "mediacodec",
        "mf-d3d11",
        "auto",
        "auto-safe",
    ];
    let t = raw.trim();
    if t.is_empty() {
        return "none";
    }
    for &known in TABLE {
        if t.eq_ignore_ascii_case(known) {
            return known;
        }
    }
    "other"
}

#[must_use]
pub fn allowlisted_video_codec(raw: &str) -> &'static str {
    const TABLE: &[&str] = &[
        "hevc",
        "h265",
        "h264",
        "avc",
        "avc1",
        "av1",
        "vp9",
        "vp8",
        "mpeg2video",
        "mpeg4",
        "mpeg1video",
        "vc1",
        "wmv3",
        "wmv2",
        "wmv1",
        "rv40",
        "rv30",
        "prores",
        "dnxhd",
        "mjpeg",
        "theora",
        "dvhe",
        "dvh1",
        "hev1",
        "hvc1",
        "vvc",
        "h266",
    ];
    let t = raw.trim();
    if t.is_empty() {
        return "none";
    }
    let head = t.split([' ', '(']).next().unwrap_or(t);
    for &known in TABLE {
        if head.eq_ignore_ascii_case(known) {
            return known;
        }
    }
    "other"
}

#[must_use]
pub fn allowlisted_audio_codec(raw: &str) -> &'static str {
    const TABLE: &[&str] = &[
        "none",
        "flac",
        "aac",
        "mp3",
        "opus",
        "vorbis",
        "ac3",
        "eac3",
        "ec-3",
        "truehd",
        "mlp",
        "dts",
        "alac",
        "pcm",
        "pcm_s16le",
        "pcm_s16be",
        "pcm_s24le",
        "pcm_s24be",
        "pcm_s32le",
        "pcm_s32be",
        "pcm_f32le",
        "pcm_f64le",
        "dsd",
        "dsd_lsbf",
        "dsd_msbf",
        "dsd_lsbf_planar",
        "dsd_msbf_planar",
        "wmav2",
        "wmapro",
        "wmalossless",
        "ape",
        "wavpack",
        "tta",
        "tak",
        "cook",
        "amr_nb",
        "amr_wb",
    ];
    let t = raw.trim();
    if t.is_empty() {
        return "none";
    }
    let head = t.split([' ', '(']).next().unwrap_or(t);
    for &known in TABLE {
        if head.eq_ignore_ascii_case(known) {
            return known;
        }
    }
    if starts_with_ascii_nocase(head, "pcm_") {
        "pcm"
    } else if starts_with_ascii_nocase(head, "dsd") {
        "dsd"
    } else if starts_with_ascii_nocase(head, "dts") {
        "dts"
    } else {
        "other"
    }
}

#[must_use]
pub fn allowlisted_audio_format(raw: &str) -> &'static str {
    const TABLE: &[&str] = &[
        "pcm",
        "s16",
        "s16p",
        "s24",
        "s24p",
        "s32",
        "s32p",
        "float",
        "floatp",
        "flt",
        "fltp",
        "double",
        "doublep",
        "dbl",
        "dblp",
        "u8",
        "u8p",
        "spdif",
        "spdif-ac3",
        "spdif-eac3",
        "spdif-dts",
        "spdif-dts-hd",
        "spdif-truehd",
        "iec61937",
        "dsd",
    ];
    let t = raw.trim();
    if t.is_empty() {
        return "pcm";
    }
    for &known in TABLE {
        if t.eq_ignore_ascii_case(known) {
            return known;
        }
    }
    if starts_with_ascii_nocase(t, "spdif") {
        "spdif"
    } else {
        "other"
    }
}

#[must_use]
pub fn allowlisted_pixel_format(raw: &str) -> &'static str {
    const TABLE: &[&str] = &[
        "nv12",
        "p010",
        "p010le",
        "p016",
        "yuv420p",
        "yuv420p10",
        "yuv420p10le",
        "yuv420p12",
        "yuv420p12le",
        "yuv422p",
        "yuv422p10",
        "yuv422p10le",
        "yuv444p",
        "yuv444p10",
        "yuv444p10le",
        "d3d11",
        "d3d11_nv12",
        "d3d11_p010",
        "d3d11va_vld",
        "dxva2_vld",
        "cuda",
        "videotoolbox_vld",
        "vaapi",
        "bgra",
        "rgba",
        "rgb24",
    ];
    let t = raw.trim();
    if t.is_empty() {
        return "unknown";
    }
    for &known in TABLE {
        if t.eq_ignore_ascii_case(known) {
            return known;
        }
    }
    "other"
}

#[must_use]
pub fn allowlisted_color_primaries(raw: &str) -> &'static str {
    const TABLE: &[&str] = &[
        "bt.709",
        "bt.2020",
        "bt.601",
        "bt.601-525",
        "bt.601-625",
        "smpte170m",
        "smpte240m",
        "bt470bg",
        "bt470m",
        "dci-p3",
        "display-p3",
        "apple",
    ];
    let t = raw.trim();
    if t.is_empty() {
        return "bt.709";
    }
    for &known in TABLE {
        if t.eq_ignore_ascii_case(known) {
            return known;
        }
    }
    "other"
}

#[must_use]
pub fn allowlisted_color_gamma(raw: &str) -> &'static str {
    const TABLE: &[&str] = &[
        "bt.709",
        "bt.1886",
        "pq",
        "smpte2084",
        "st2084",
        "hlg",
        "arib-std-b67",
        "std-b67",
        "srgb",
        "iec61966-2-1",
        "dovi",
        "dolbyvision",
        "hdr10+",
        "hdr10plus",
        "gamma2.2",
        "gamma2.8",
        "linear",
    ];
    let t = raw.trim();
    if t.is_empty() {
        return "bt.709";
    }
    for &known in TABLE {
        if t.eq_ignore_ascii_case(known) {
            return known;
        }
    }
    "other"
}

const fn allowlisted_shader_preset(raw: &str) -> &'static str {
    if raw.is_empty() || raw.eq_ignore_ascii_case("none") {
        "none"
    } else if raw.eq_ignore_ascii_case("sharpen") {
        "sharpen"
    } else if raw.eq_ignore_ascii_case("anime4k") {
        "anime4k"
    } else if raw.eq_ignore_ascii_case("krig") {
        "krig"
    } else {
        "custom"
    }
}

const fn replay_gain_label(mode: ReplayGainMode) -> &'static str {
    match mode {
        ReplayGainMode::Off => "off",
        ReplayGainMode::Track => "track",
        ReplayGainMode::Album => "album",
    }
}

const fn on_off(flag: bool) -> &'static str {
    if flag { "ON" } else { "OFF" }
}

fn starts_with_ascii_nocase(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn has_uri_scheme(s: &str) -> bool {
    let Some(pos) = s.find("://") else {
        return false;
    };
    pos >= 2
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.as_bytes()[..pos]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

/// RFC-3986 unreserved percent-encoder (`A-Z`, `a-z`, `0-9`, `-`, `.`, `_`, `~` unescaped).
#[must_use]
pub fn percent_encode_query_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() + input.len() / 3);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// Builds a 12-line, closed-vocabulary zero-PII diagnostic snapshot using the cached process environment.
#[must_use]
pub fn build_diagnostic_report(input: &DiagnosticInput<'_>) -> DiagnosticReport {
    build_diagnostic_report_with_env(input, cached_system_environment(), detect_install_channel())
}

/// Deterministic core builder accepting an explicit [`SystemEnvironment`] and [`InstallChannel`]
/// for exhaustive unit-test verification.
#[must_use]
pub fn build_diagnostic_report_with_env(
    input: &DiagnosticInput<'_>,
    sys_env: &SystemEnvironment,
    channel: InstallChannel,
) -> DiagnosticReport {
    let s = input.snapshot;
    let cfg = input.config;

    let target_label = if BUILD_TARGET.is_empty() {
        std::env::consts::ARCH
    } else {
        BUILD_TARGET
    };
    let rev_label = if BUILD_GIT_REV.is_empty() {
        "release"
    } else {
        BUILD_GIT_REV
    };

    // 1. Saker version & distribution channel
    let line_saker = format!(
        "v{APP_VERSION} ({rev_label} · {target_label} · {})",
        install_channel_label(channel)
    );

    // 2 & 3. OS & GPU (hardware model + PCI ID + VRAM only)
    let line_os = sys_env.os_summary.clone();
    let line_gpu = sys_env.gpu_summary.clone();

    // 4. Display & HDR state
    let line_display = format!(
        "{}x{} @ {:.2}x · {} · HDR Output: {} · Auto-HDR: {} · Auto-Hz: {}",
        input.viewport_width.max(0),
        input.viewport_height.max(0),
        input.dpi_scale.clamp(0.5, 8.0),
        input.window_mode.as_str(),
        on_off(s.hdr_output_active),
        on_off(cfg.auto_hdr_switch),
        on_off(cfg.auto_refresh_rate),
    );

    // 5. Playback Engine & Decode Pipeline (100% static allowlisted tokens)
    let vo_clean = allowlisted_vo(s.current_vo.as_ref());
    let hwdec_clean = if cfg.force_software_decode {
        "no (forced-sw)"
    } else {
        allowlisted_hwdec(s.hwdec_current.as_ref())
    };
    let copy_tag = if !s.has_media || s.is_audio_only {
        "n/a"
    } else if s.is_zero_copy() {
        "Zero-Copy"
    } else {
        "Copy/SW"
    };
    let mut line_engine = format!(
        "{} · vo={vo_clean} · hwdec={hwdec_clean} ({copy_tag}) · HQ={} · Shader={}",
        input.engine_kind.as_str(),
        on_off(s.hq_mode || cfg.hq_mode),
        allowlisted_shader_preset(&cfg.glsl_shader_preset),
    );
    if let Some(fb_note) = input.fallback_note {
        let _ = write!(line_engine, " · Fallback={fb_note}");
    }

    // 6. Source Transport & Allowlisted Container (0 bits of filename/path/IP/host/token)
    let (transport, container) = classify_source_privacy_safe(s.file_path.as_ref());
    let line_source = format!("{transport} · Container={container}");

    // 7. Video Stream Parameters (100% static allowlisted codec/pixfmt/color tokens)
    let line_video = if !s.has_media {
        "Idle (no active video stream)".to_string()
    } else if s.is_audio_only {
        "Disabled (Audio-Only Music Stage)".to_string()
    } else {
        let vcodec = allowlisted_video_codec(s.video_codec.as_ref());
        let pixfmt = allowlisted_pixel_format(s.pixel_format.as_ref());
        let prim = allowlisted_color_primaries(s.color_primaries.as_ref());
        let trc = allowlisted_color_gamma(s.color_gamma.as_ref());
        let range_tag = if s.is_hdr() { "HDR" } else { "SDR" };
        format!(
            "{vcodec} · {}x{} @ {:.3} fps · pixfmt={pixfmt} · color={prim}/{trc} ({range_tag})",
            s.video_width, s.video_height, s.fps
        )
    };

    // 8. Audio Stream & Privacy-Safe Output Transport (never device friendly names)
    let audio_transport = if s.output_missing() || s.current_ao.starts_with("null") {
        "No Output (Null Sink)"
    } else if s.audio_passthrough_active {
        "HDMI Bitstream (IEC-61937)"
    } else if s.current_ao.starts_with("wasapi-excl") || s.audio_exclusive {
        "WASAPI Exclusive"
    } else if s.current_ao.as_ref() == "wasapi (rust)" {
        "WASAPI Shared (Rust)"
    } else {
        "WASAPI Shared"
    };
    let peq_active = cfg.peq.enabled;
    let line_audio = if s.has_media {
        let acodec = allowlisted_audio_codec(s.audio_codec.as_ref());
        let afmt = allowlisted_audio_format(s.audio_format.as_ref());
        format!(
            "{acodec} · {}ch @ {} Hz ({afmt}) · Output={audio_transport} (HW {}ch @ {} Hz) · RG={} · PEQ={}",
            s.audio_channels,
            s.audio_samplerate,
            s.audio_hw_channels,
            s.audio_hw_samplerate,
            replay_gain_label(cfg.replay_gain),
            on_off(peq_active),
        )
    } else {
        format!(
            "Idle · PrefExclusive={} · Passthrough={} · ReplayGain={} · PEQ={}",
            on_off(cfg.audio_exclusive),
            on_off(cfg.hdmi_passthrough),
            replay_gain_label(cfg.replay_gain),
            on_off(peq_active),
        )
    };

    // 9. Privacy-Safe Audio & Subtitle Track Summary
    let (audio_tr_sum, sub_tr_sum) =
        summarize_tracks_privacy_safe(input.tracks, input.active_sub_is_bitmap);
    let line_tracks = format!("Audio={audio_tr_sum} · Sub={sub_tr_sum}");

    // 10. Subtitle Style & On-Canvas Layout State
    let style_spec = subtitle_style_spec(cfg.sub_style_preset);
    let line_sub_layout = format!(
        "style={} · bold={} · auto_fit={} · scale={:.2} · pos={}% · lines={} · delay={:+}ms · editor={}",
        style_spec.en_label,
        on_off(cfg.sub_bold),
        on_off(cfg.sub_auto_fit),
        input.effective_sub_scale,
        input.effective_sub_pos,
        input.active_sub_lines,
        input.sub_delay_ms,
        if input.sub_editor_open {
            "OPEN"
        } else {
            "CLOSED"
        },
    );

    // 11. Playback Health & Resource Footprint
    let play_state = if !s.has_media {
        "Idle"
    } else if s.is_paused {
        "Paused"
    } else {
        "Playing"
    };
    let sync_mode = if s.display_resample {
        "display-resample"
    } else {
        "audio"
    };
    let line_health = format!(
        "state={play_state} · dropped={}/{} · A-V={:+.3}s ({sync_mode}) · cache={:.1}s · bitrate={:.0} kbps · CPU={:.1}% · RAM={:.1} MB",
        s.dropped_frames,
        s.rendered_frames.max(s.dropped_frames),
        s.av_sync,
        s.cache_ahead_secs,
        s.total_bitrate_kbps,
        s.cpu_percent,
        s.ram_mb,
    );

    // 12. Closed-Vocabulary Alerts / Errors (deduplicated across `init_error` and `last_error`)
    let mut alerts: Vec<String> = Vec::new();
    let push_unique_alert = |list: &mut Vec<String>, item: String| {
        if !list.contains(&item) {
            list.push(item);
        }
    };

    if let Some(init_err) = input.init_error
        && let Some(code) = classify_error_privacy_safe(init_err)
    {
        push_unique_alert(&mut alerts, format!("error={code}"));
    }
    if !s.last_error.is_empty()
        && let Some(code) = classify_error_privacy_safe(s.last_error.as_ref())
    {
        push_unique_alert(&mut alerts, format!("error={code}"));
    }
    if s.output_missing() {
        push_unique_alert(&mut alerts, "audio_output_missing=true".to_string());
    }
    if let Some(fb_note) = input.fallback_note {
        push_unique_alert(&mut alerts, format!("fallback={fb_note}"));
    }
    if cfg.force_software_decode {
        push_unique_alert(&mut alerts, "force_software_decode=true".to_string());
    }
    let line_alerts = if alerts.is_empty() {
        "None (healthy)".to_string()
    } else {
        alerts.join(" · ")
    };

    let lines = vec![
        DiagnosticLine {
            label: "Saker",
            value: line_saker,
        },
        DiagnosticLine {
            label: "OS",
            value: line_os,
        },
        DiagnosticLine {
            label: "GPU",
            value: line_gpu,
        },
        DiagnosticLine {
            label: "Display",
            value: line_display,
        },
        DiagnosticLine {
            label: "Engine",
            value: line_engine,
        },
        DiagnosticLine {
            label: "Source",
            value: line_source,
        },
        DiagnosticLine {
            label: "Video",
            value: line_video,
        },
        DiagnosticLine {
            label: "Audio",
            value: line_audio,
        },
        DiagnosticLine {
            label: "Tracks",
            value: line_tracks,
        },
        DiagnosticLine {
            label: "Subtitle",
            value: line_sub_layout,
        },
        DiagnosticLine {
            label: "Health",
            value: line_health,
        },
        DiagnosticLine {
            label: "Alerts",
            value: line_alerts,
        },
    ];

    let mut plain_preview = String::with_capacity(1152);
    for (idx, row) in lines.iter().enumerate() {
        if idx > 0 {
            plain_preview.push('\n');
        }
        let _ = write!(
            plain_preview,
            "{:<10} {}",
            format!("{}:", row.label),
            row.value
        );
    }

    let clipboard_markdown = format!("```text\n{plain_preview}\n```");
    let issue_env_field = format!(
        "Saker {} · {} · {}",
        lines[0].value, lines[1].value, lines[2].value
    );
    let issue_media_field = clipboard_markdown.clone();

    let encoded_env = percent_encode_query_component(&issue_env_field);
    let encoded_media = percent_encode_query_component(&issue_media_field);
    let full_issue_url =
        format!("{ISSUE_TEMPLATE_BASE_URL}&env={encoded_env}&media={encoded_media}");
    let (prefilled_issue_url, issue_url_mode) =
        if full_issue_url.len() <= MAX_PREFILLED_ISSUE_URL_BYTES {
            (full_issue_url, IssueUrlPrefillMode::FullEnvAndMedia)
        } else {
            let env_only_url = format!("{ISSUE_TEMPLATE_BASE_URL}&env={encoded_env}");
            if env_only_url.len() <= MAX_PREFILLED_ISSUE_URL_BYTES {
                (env_only_url, IssueUrlPrefillMode::EnvOnlyPasteMedia)
            } else {
                (
                    ISSUE_TEMPLATE_BASE_URL.to_string(),
                    IssueUrlPrefillMode::TemplateOnlyPasteBoth,
                )
            }
        };

    DiagnosticReport {
        lines,
        plain_preview,
        clipboard_markdown,
        issue_env_field,
        issue_media_field,
        prefilled_issue_url,
        issue_url_mode,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::SharedString;

    fn ensure(cond: bool, msg: &str) -> Result<(), String> {
        if cond { Ok(()) } else { Err(msg.to_string()) }
    }

    fn percent_decode(encoded: &str) -> Result<String, String> {
        let bytes = encoded.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                let Some(hex_slice) = encoded.get(i + 1..i + 3) else {
                    return Err("truncated percent escape".to_string());
                };
                let val = u8::from_str_radix(hex_slice, 16)
                    .map_err(|_| format!("invalid hex escape %{hex_slice}"))?;
                out.push(val);
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        String::from_utf8(out).map_err(|e| format!("invalid UTF-8 after percent_decode: {e}"))
    }

    #[test]
    fn test_classify_source_never_leaks_paths_hosts_or_tokens() -> Result<(), String> {
        let cases = [
            (
                r"\\192.168.0.105\PrivateShare\家庭录像\Batman Secret 2026.mkv",
                ("SMB/UNC", "mkv"),
            ),
            (
                "smb://daniel:super_secret_pw@nas.home.arpa:445/Movies/Dune.Part.Two.m2ts",
                ("SMB/UNC", "m2ts"),
            ),
            (
                r"D:\私人视频\Daniel_Home_Movie 4K.MP4",
                ("LocalDisk", "mp4"),
            ),
            (
                "https://[2001:db8::1]:8443/private/video?quality=high&token=SECRET",
                ("HTTPS/Remote", "stream"),
            ),
            (
                "https://daniel:tok_998877@jellyfin.example.org:8920/Items/9912/Download?api_key=abcdef123456",
                ("HTTPS/Remote", "stream"),
            ),
            (
                "http://10.0.0.88:8096/Videos/stream.m3u8?token=xyz987#live",
                ("HTTP/Remote", "m3u8"),
            ),
            (
                "rtsp://admin:123456@192.168.1.64:554/Streaming/Channels/101",
                ("RTSP/Stream", "stream"),
            ),
            ("", ("None", "none")),
        ];

        for (raw, expected) in cases {
            let got = classify_source_privacy_safe(raw);
            ensure(
                got == expected,
                &format!("classify_source_privacy_safe({raw:?}) => {got:?}, expected {expected:?}"),
            )?;
        }
        Ok(())
    }

    #[test]
    fn test_summarize_tracks_strips_external_subtitle_filenames() -> Result<(), String> {
        let tracks = vec![
            MediaTrack {
                id: 1,
                kind: "audio".to_string(),
                label: "jpn · Daniel Private Rip · TrueHD 7.1".to_string(),
                selected: true,
            },
            MediaTrack {
                id: 2,
                kind: "audio".to_string(),
                label: "eng · Director Commentary".to_string(),
                selected: false,
            },
            MediaTrack {
                id: 1,
                kind: "sub".to_string(),
                label: "Secret_Family_Movie_2026_Daniel.chs.ass (External)".to_string(),
                selected: true,
            },
        ];

        let (aud, sub) = summarize_tracks_privacy_safe(&tracks, false);
        ensure(
            aud == "2 (active: ja · main)",
            &format!("unexpected audio track summary: {aud}"),
        )?;
        ensure(
            sub == "1 (active: zh-Hans · ASS/SSA)",
            &format!("unexpected subtitle track summary: {sub}"),
        )?;
        for forbidden in ["Daniel", "Secret", "Family", "2026", "Private"] {
            ensure(
                !aud.contains(forbidden) && !sub.contains(forbidden),
                &format!("leaked forbidden token {forbidden} in ({aud}, {sub})"),
            )?;
        }
        Ok(())
    }

    #[test]
    fn test_closed_vocabulary_error_classifier_blocks_all_adversarial_pii() -> Result<(), String> {
        let adversarial_errors: &[(&str, &str)] = &[
            (
                "Device unavailable: Daniel's AirPods Pro (0x88890008)",
                "audio_device_init_failed",
            ),
            ("Title: Private Wedding 2026", "unclassified_playback_error"),
            ("Artist: Daniel Yu", "unclassified_playback_error"),
            ("Album: Family Archive", "unclassified_playback_error"),
            ("Cannot access D:PrivateFolder", "access_denied"),
            (
                r"Cannot read ..\Daniel\Private",
                "unclassified_playback_error",
            ),
            ("Cannot access /私人/家庭", "access_denied"),
            (
                "Subtitle Family Reunion.srt failed to parse: invalid UTF-8",
                "corrupt_or_invalid_media",
            ),
            (
                "Unsupported PrivateRecording.tta",
                "unsupported_codec_or_format",
            ),
            ("Server=192.168.1.42", "network_io_error"),
            ("[2001:db8::1234]:443", "unclassified_playback_error"),
            (
                "Authorization: Bearer private_token_xyz",
                "authentication_failed",
            ),
            (
                "?quality=high&token=private_token_xyz",
                "authentication_failed",
            ),
            (
                "https://[2001:db8::1]:8443/private/video?token=SECRET (HTTP 403 Forbidden)",
                "authentication_failed",
            ),
            (
                "https://example.org/video?token=0x8BADF00D",
                "network_io_error",
            ),
            ("Authorization: Bearer 0xCAFEBABE", "authentication_failed"),
            (
                r"Failed to open D:\Private\0x81234567.mkv",
                "unclassified_playback_error",
            ),
            (
                "Device unavailable: DAC-0xC1234567",
                "audio_device_init_failed",
            ),
            ("https://example.org/?status=321", "network_io_error"),
            (
                "D3D11VA decoder initialization failed",
                "decoder_or_hwdec_init_failed",
            ),
            (
                "HTTP 404 https://example.org/private.mkv?token=0x8BADF00D",
                "file_or_stream_not_found",
            ),
            (
                "HTTP 404 错误：https://example.org/private.mkv?token=0x8BADF00D",
                "file_or_stream_not_found",
            ),
            ("Network path failed (os error 53)", "network_io_error"),
            (
                r"Failed to open \\192.168.0.105\Movie Share\私人电影 Secret 2026.mkv: Permission denied (os error 5)",
                "access_denied",
            ),
            (
                "D3D11 swapchain present failed with 0x887a0005",
                "video_host_or_d3d11_failed",
            ),
        ];

        for &(raw, expected_code) in adversarial_errors {
            let got = classify_error_privacy_safe(raw)
                .ok_or_else(|| format!("expected Some for {raw:?}"))?;
            ensure(
                got == expected_code,
                &format!(
                    "classify_error_privacy_safe({raw:?}) => {got:?}, expected {expected_code:?}"
                ),
            )?;
            for secret in [
                "Daniel",
                "AirPods",
                "Wedding",
                "Archive",
                "Private",
                "私人",
                "家庭",
                "Family",
                "Reunion",
                "192.168",
                "2001",
                "db8",
                "8443",
                "SECRET",
                "private_token",
                "8BADF00D",
                "CAFEBABE",
                "81234567",
                "C1234567",
                "321",
                ".tta",
                ".srt",
                ".mkv",
            ] {
                ensure(
                    !got.contains(secret),
                    &format!("error classification leaked {secret:?}: {got}"),
                )?;
            }
        }
        Ok(())
    }

    #[test]
    fn test_gpu_and_technical_token_allowlists_reject_injected_pii() -> Result<(), String> {
        let rtx = format_gpu_adapter_privacy_safe(
            0x10DE,
            0x2684,
            "NVIDIA GeForce RTX 4090",
            24_156,
            16_384,
        );
        ensure(
            rtx == "NVIDIA GeForce RTX [10DE:2684] (24156 MB VRAM)",
            &format!("unexpected RTX formatting: {rtx}"),
        )?;

        let rtx_custom = format_gpu_adapter_privacy_safe(
            0x10DE,
            0x2684,
            "NVIDIA GeForce RTX AB12345",
            24_156,
            0,
        );
        ensure(
            rtx_custom == "NVIDIA GeForce RTX [10DE:2684] (24156 MB VRAM)"
                && !rtx_custom.contains("AB12345"),
            &format!("known-vendor custom serial leaked: {rtx_custom}"),
        )?;

        let rtx_ip =
            format_gpu_adapter_privacy_safe(0x10DE, 0x2684, "NVIDIA RTX 192.168.1.42", 12_288, 0);
        ensure(
            rtx_ip == "NVIDIA RTX [10DE:2684] (12288 MB VRAM)"
                && !rtx_ip.contains("192")
                && !rtx_ip.contains("42"),
            &format!("known-vendor IP digits leaked: {rtx_ip}"),
        )?;

        let amd_num =
            format_gpu_adapter_privacy_safe(0x1002, 0x744C, "AMD Radeon 1234567", 16_384, 0);
        ensure(
            amd_num == "AMD Radeon [1002:744C] (16384 MB VRAM)" && !amd_num.contains("1234567"),
            &format!("AMD custom number leaked: {amd_num}"),
        )?;

        let spoofed_rtx =
            format_gpu_adapter_privacy_safe(0x9999, 0x0042, "Virtual Display RTX XY98765", 0, 512);
        ensure(
            spoofed_rtx == "PCI [9999:0042] (512 MB Shared)"
                && !spoofed_rtx.contains("XY98765")
                && !spoofed_rtx.contains("RTX"),
            &format!("unknown-vendor RTX spoof leaked tokens: {spoofed_rtx}"),
        )?;

        let spoofed_gpu = format_gpu_adapter_privacy_safe(
            0x9999,
            0x0042,
            "Daniel's Secret Virtual Display 2026 (192.168.1.9)",
            0,
            512,
        );
        ensure(
            spoofed_gpu == "PCI [9999:0042] (512 MB Shared)",
            &format!("spoofed GPU leaked tokens: {spoofed_gpu}"),
        )?;

        for poisoned in [
            "Daniel AirPods",
            "192.168.1.42",
            "PrivateMovie.mkv",
            "Users/Daniel/Private",
        ] {
            ensure(allowlisted_vo(poisoned) == "other", "vo allowlist failed")?;
            ensure(
                allowlisted_hwdec(poisoned) == "other",
                "hwdec allowlist failed",
            )?;
            ensure(
                allowlisted_video_codec(poisoned) == "other",
                "video_codec allowlist failed",
            )?;
            ensure(
                allowlisted_audio_codec(poisoned) == "other",
                "audio_codec allowlist failed",
            )?;
            ensure(
                allowlisted_audio_format(poisoned) == "other",
                "audio_format allowlist failed",
            )?;
            ensure(
                allowlisted_pixel_format(poisoned) == "other",
                "pixel_format allowlist failed",
            )?;
            ensure(
                allowlisted_color_primaries(poisoned) == "other",
                "color_primaries allowlist failed",
            )?;
            ensure(
                allowlisted_color_gamma(poisoned) == "other",
                "color_gamma allowlist failed",
            )?;
        }
        Ok(())
    }

    #[test]
    fn test_full_diagnostic_report_decoded_url_bijection_and_length_bound() -> Result<(), String> {
        let duplicate_failure = "HTTP 403 Forbidden for https://[2001:db8::1]:8443/Items/88/Download?quality=high&token=SECRET_TOKEN_99";
        let snap = PlaybackSnapshot {
            has_media: true,
            is_audio_only: false,
            is_paused: false,
            title: SharedString::new_static("Daniel Private Wedding 2026"),
            artist: SharedString::new_static("Daniel Yu"),
            album: SharedString::new_static("Home Vault"),
            file_path: SharedString::new_static(
                r"\\192.168.50.10\DanielVault\家庭私密录像\Wedding_Master_4K.mkv",
            ),
            current_vo: SharedString::new_static("Daniel AirPods"),
            hwdec_current: SharedString::new_static("Users/Daniel/Private"),
            video_codec: SharedString::new_static("PrivateMovie.mkv"),
            audio_codec: SharedString::new_static("192.168.1.42"),
            audio_format: SharedString::new_static("DanielPCM"),
            pixel_format: SharedString::new_static("SecretPixFmt"),
            color_primaries: SharedString::new_static("bt.2020"),
            color_gamma: SharedString::new_static("pq"),
            video_width: 3840,
            video_height: 2160,
            fps: 23.976,
            audio_channels: 8,
            audio_samplerate: 48_000,
            audio_hw_channels: 8,
            audio_hw_samplerate: 48_000,
            current_ao: SharedString::new_static("wasapi-excl"),
            hdr_output_active: true,
            rendered_frames: 2400,
            dropped_frames: 1,
            total_bitrate_kbps: 64_500.0,
            cache_ahead_secs: 9.5,
            av_sync: 0.002,
            cpu_percent: 1.8,
            ram_mb: 74.2,
            last_error: SharedString::from(duplicate_failure.to_string()),
            ..PlaybackSnapshot::default()
        };

        let cfg = SakerConfig {
            glsl_shader_preset: r"C:\Users\Daniel\AppData\Roaming\Saker\secret_shader.glsl".into(),
            ..SakerConfig::default()
        };

        let tracks = vec![
            MediaTrack {
                id: 1,
                kind: "audio".to_string(),
                label: "English · Daniel's AirPods Rip · TrueHD Atmos".to_string(),
                selected: true,
            },
            MediaTrack {
                id: 1,
                kind: "sub".to_string(),
                label: "Wedding_Master_4K.zh-CN.srt".to_string(),
                selected: true,
            },
        ];

        let env = SystemEnvironment {
            os_summary: "Windows 11 (NT 10.0 Build 26100 · x86_64)".to_string(),
            gpu_summary: format_gpu_adapter_privacy_safe(
                0x10DE,
                0x2704,
                "NVIDIA GeForce RTX 4080 (Daniel Desktop)",
                16_064,
                0,
            ),
        };
        let report = build_diagnostic_report_with_env(
            &DiagnosticInput {
                snapshot: &snap,
                config: &cfg,
                tracks: &tracks,
                active_sub_is_bitmap: false,
                active_sub_lines: 2,
                sub_delay_ms: -100,
                effective_sub_scale: 0.82,
                effective_sub_pos: 104,
                sub_editor_open: false,
                engine_kind: ActiveEngineKind::Mpv,
                viewport_width: 1920,
                viewport_height: 1080,
                dpi_scale: 1.5,
                window_mode: WindowDisplayMode::Fullscreen,
                init_error: Some(&format!("Failed to play media ({duplicate_failure})")),
                fallback_note: Some("RustVideo->libmpv"),
            },
            &env,
            InstallChannel::MicrosoftStore("12345DanielPrivatePFN_abc"),
        );

        ensure(
            report.lines.len() == 12,
            &format!("expected 12 diagnostic lines, got {}", report.lines.len()),
        )?;

        // Verify duplicate `init_error` + `last_error` collapses to a single canonical error code.
        let alerts_val = &report.lines[11].value;
        ensure(
            alerts_val.matches("error=authentication_failed").count() == 1,
            &format!("expected deduplicated canonical alert, got: {alerts_val}"),
        )?;

        // Verify exact 1:1 wrapping between `plain_preview` and `clipboard_markdown`.
        ensure(
            report.clipboard_markdown == format!("```text\n{}\n```", report.plain_preview),
            "clipboard_markdown must wrap plain_preview 1:1 without hidden fields",
        )?;
        ensure(
            report.issue_url_mode == IssueUrlPrefillMode::FullEnvAndMedia,
            "normal diagnostic report must use FullEnvAndMedia URL mode",
        )?;

        // Explicitly parse `env` and `media` query parameters and verify exact decoded round-trip!
        let query = report
            .prefilled_issue_url
            .split_once('?')
            .map_or("", |(_, q)| q);
        let mut parsed_env: Option<String> = None;
        let mut parsed_media: Option<String> = None;
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                match k {
                    "env" => parsed_env = Some(percent_decode(v)?),
                    "media" => parsed_media = Some(percent_decode(v)?),
                    _ => {}
                }
            }
        }
        ensure(
            parsed_env.as_deref() == Some(report.issue_env_field.as_str()),
            "decoded `env` query parameter did not match report.issue_env_field 1:1",
        )?;
        ensure(
            parsed_media.as_deref() == Some(report.clipboard_markdown.as_str()),
            "decoded `media` query parameter did not match report.clipboard_markdown 1:1",
        )?;

        // Decode the percent-encoded URL so percent-escaped Unicode/punctuation cannot evade checks!
        let decoded_url = percent_decode(&report.prefilled_issue_url)?;
        let combined = format!(
            "{}\n{}\n{}",
            report.plain_preview, report.clipboard_markdown, decoded_url
        );
        for forbidden in [
            "Daniel",
            "daniel",
            "Desktop",
            "Wedding",
            "Vault",
            "家庭",
            "私密",
            "192.168",
            "2001:db8",
            "8443",
            "AirPods",
            "PrivateMovie",
            "DanielPCM",
            "SecretPixFmt",
            "secret_shader",
            "SECRET_TOKEN",
            "12345DanielPrivatePFN",
        ] {
            ensure(
                !combined.contains(forbidden),
                &format!("PII leak detected ({forbidden:?}) in decoded output:\n{combined}"),
            )?;
        }

        ensure(
            report.prefilled_issue_url.starts_with(
                "https://github.com/dyucode/Saker/issues/new?template=bug_report.yml&env=",
            ),
            "prefilled_issue_url missing expected GitHub bug_report.yml prefix",
        )?;
        ensure(
            !report.prefilled_issue_url.contains(' ') && !report.prefilled_issue_url.contains('\n'),
            "prefilled_issue_url contains unencoded whitespace",
        )?;
        ensure(
            report.prefilled_issue_url.len() <= MAX_PREFILLED_ISSUE_URL_BYTES,
            &format!(
                "prefilled_issue_url exceeded budget ({} > {})",
                report.prefilled_issue_url.len(),
                MAX_PREFILLED_ISSUE_URL_BYTES
            ),
        )?;

        // Exercise Fallback Branch 1 (`EnvOnlyPasteMedia`): `env` fits `<= 3600` bytes, `env + media` > `3600`.
        let medium_env = SystemEnvironment {
            os_summary: "测".repeat(120),
            gpu_summary: "试".repeat(120),
        };
        let medium_rep = build_diagnostic_report_with_env(
            &DiagnosticInput {
                snapshot: &snap,
                config: &cfg,
                tracks: &tracks,
                active_sub_is_bitmap: false,
                active_sub_lines: 0,
                sub_delay_ms: 0,
                effective_sub_scale: 1.0,
                effective_sub_pos: 100,
                sub_editor_open: false,
                engine_kind: ActiveEngineKind::Idle,
                viewport_width: 700,
                viewport_height: 490,
                dpi_scale: 1.0,
                window_mode: WindowDisplayMode::Windowed,
                init_error: None,
                fallback_note: None,
            },
            &medium_env,
            InstallChannel::Portable,
        );
        ensure(
            medium_rep.issue_url_mode == IssueUrlPrefillMode::EnvOnlyPasteMedia
                && medium_rep.prefilled_issue_url.contains("&env=")
                && !medium_rep.prefilled_issue_url.contains("&media=")
                && medium_rep.prefilled_issue_url.len() <= MAX_PREFILLED_ISSUE_URL_BYTES,
            &format!(
                "expected EnvOnlyPasteMedia fallback, got mode={:?} len={}",
                medium_rep.issue_url_mode,
                medium_rep.prefilled_issue_url.len()
            ),
        )?;

        // Exercise Fallback Branch 2 (`TemplateOnlyPasteBoth`): `env` alone exceeds `3600` bytes.
        let huge_env = SystemEnvironment {
            os_summary: "测".repeat(600),
            gpu_summary: "试".repeat(600),
        };
        let huge_rep = build_diagnostic_report_with_env(
            &DiagnosticInput {
                snapshot: &snap,
                config: &cfg,
                tracks: &tracks,
                active_sub_is_bitmap: false,
                active_sub_lines: 0,
                sub_delay_ms: 0,
                effective_sub_scale: 1.0,
                effective_sub_pos: 100,
                sub_editor_open: false,
                engine_kind: ActiveEngineKind::Idle,
                viewport_width: 700,
                viewport_height: 490,
                dpi_scale: 1.0,
                window_mode: WindowDisplayMode::Windowed,
                init_error: None,
                fallback_note: None,
            },
            &huge_env,
            InstallChannel::Portable,
        );
        ensure(
            huge_rep.issue_url_mode == IssueUrlPrefillMode::TemplateOnlyPasteBoth
                && huge_rep.prefilled_issue_url == ISSUE_TEMPLATE_BASE_URL
                && huge_rep.prefilled_issue_url.len() <= MAX_PREFILLED_ISSUE_URL_BYTES,
            &format!(
                "expected TemplateOnlyPasteBoth fallback, got mode={:?} url={}",
                huge_rep.issue_url_mode, huge_rep.prefilled_issue_url
            ),
        )?;
        Ok(())
    }

    #[test]
    fn test_live_cached_system_environment_probe() -> Result<(), String> {
        let env = cached_system_environment();
        ensure(
            !env.os_summary.trim().is_empty(),
            "os_summary must not be empty",
        )?;
        ensure(
            !env.gpu_summary.trim().is_empty(),
            "gpu_summary must not be empty",
        )?;
        ensure(
            !env.os_summary.chars().any(char::is_control)
                && !env.gpu_summary.chars().any(char::is_control),
            "system environment summary must not contain control characters",
        )?;
        ensure(
            allowlisted_vo("d3d11-flip (rust)") == "d3d11-flip (rust)"
                && allowlisted_vo("d3d11-optical-hdr (rust)") == "d3d11-optical-hdr (rust)"
                && allowlisted_vo("saker-rust-audio") == "saker-rust-audio"
                && allowlisted_hwdec("d3d11va-rust") == "d3d11va-rust"
                && allowlisted_hwdec("symphonia-simd") == "symphonia-simd",
            "Rust D3D11/Symphonia VO & hwdec identifiers must be allowlisted",
        )?;
        Ok(())
    }
}
