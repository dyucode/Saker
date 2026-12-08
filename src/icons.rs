use gpui::{AssetSource, Hsla, Result, SharedString, Styled, Svg, px, svg};
use std::borrow::Cow;

// Icon path constants (resolved from static embedded bytes — zero disk I/O at runtime)
pub const PLAY: &str = "icons/play.svg";
pub const PAUSE: &str = "icons/pause.svg";
pub const PREV: &str = "icons/prev.svg";
pub const NEXT: &str = "icons/next.svg";
pub const REWIND_10: &str = "icons/rewind10.svg";
pub const FORWARD_30: &str = "icons/forward30.svg";
pub const VOL_HIGH: &str = "icons/vol_high.svg";
pub const VOL_LOW: &str = "icons/vol_low.svg";
pub const VOL_MUTE: &str = "icons/vol_mute.svg";
pub const SUBTITLES: &str = "icons/subtitles.svg";
pub const AUDIO_LINES: &str = "icons/audio_lines.svg";
pub const CHAPTERS: &str = "icons/chapters.svg";
pub const PIP_ENTER: &str = "icons/pip_enter.svg";
pub const PIP_EXIT: &str = "icons/pip_exit.svg";
pub const FS_ENTER: &str = "icons/fs_enter.svg";
pub const FS_EXIT: &str = "icons/fs_exit.svg";
pub const ACTIVITY: &str = "icons/activity.svg";
pub const SETTINGS: &str = "icons/settings.svg";
pub const FOLDER: &str = "icons/folder.svg";
pub const LINK: &str = "icons/link.svg";
pub const BACK: &str = "icons/back.svg";
pub const RESTART: &str = "icons/restart.svg";
pub const CHECK: &str = "icons/check.svg";
pub const PLUS: &str = "icons/plus.svg";
pub const TRASH: &str = "icons/trash.svg";
pub const CHEVRON_RIGHT: &str = "icons/chevron_right.svg";
pub const SPARKLES: &str = "icons/sparkles.svg";
pub const GAUGE: &str = "icons/gauge.svg";
pub const CLOCK: &str = "icons/clock.svg";
pub const LAYERS: &str = "icons/layers.svg";
pub const CLOSE: &str = "icons/close.svg";
pub const WIN_MIN: &str = "icons/win_min.svg";
pub const WIN_MAX: &str = "icons/win_max.svg";
pub const WIN_RESTORE: &str = "icons/win_restore.svg";
pub const WIN_CLOSE: &str = "icons/win_close.svg";

/// Static zero-allocation `AssetSource` serving crisp embedded vector SVGs.
/// GPUI rasterizes each icon ONCE into a GPU monochrome alpha atlas and tints via `.text_color()`.
pub struct SakerAssets;

impl AssetSource for SakerAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: Option<&'static [u8]> = match path {
            PLAY => Some(SVG_PLAY),
            PAUSE => Some(SVG_PAUSE),
            PREV => Some(SVG_PREV),
            NEXT => Some(SVG_NEXT),
            REWIND_10 => Some(SVG_REWIND_10),
            FORWARD_30 => Some(SVG_FORWARD_30),
            VOL_HIGH => Some(SVG_VOL_HIGH),
            VOL_LOW => Some(SVG_VOL_LOW),
            VOL_MUTE => Some(SVG_VOL_MUTE),
            SUBTITLES => Some(SVG_SUBTITLES),
            AUDIO_LINES => Some(SVG_AUDIO_LINES),
            CHAPTERS => Some(SVG_CHAPTERS),
            PIP_ENTER => Some(SVG_PIP_ENTER),
            PIP_EXIT => Some(SVG_PIP_EXIT),
            FS_ENTER => Some(SVG_FS_ENTER),
            FS_EXIT => Some(SVG_FS_EXIT),
            ACTIVITY => Some(SVG_ACTIVITY),
            SETTINGS => Some(SVG_SETTINGS),
            FOLDER => Some(SVG_FOLDER),
            LINK => Some(SVG_LINK),
            BACK => Some(SVG_BACK),
            RESTART => Some(SVG_RESTART),
            CHECK => Some(SVG_CHECK),
            PLUS => Some(SVG_PLUS),
            TRASH => Some(SVG_TRASH),
            CHEVRON_RIGHT => Some(SVG_CHEVRON_RIGHT),
            SPARKLES => Some(SVG_SPARKLES),
            GAUGE => Some(SVG_GAUGE),
            CLOCK => Some(SVG_CLOCK),
            LAYERS => Some(SVG_LAYERS),
            CLOSE => Some(SVG_CLOSE),
            WIN_MIN => Some(SVG_WIN_MIN),
            WIN_MAX => Some(SVG_WIN_MAX),
            WIN_RESTORE => Some(SVG_WIN_RESTORE),
            WIN_CLOSE => Some(SVG_WIN_CLOSE),
            _ => None,
        };
        Ok(bytes.map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// Convenience helper for rendering a crisp GPU-cached vector SVG icon.
pub fn icon(path: &'static str, size_px: f32, color: impl Into<Hsla>) -> Svg {
    svg()
        .path(path)
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(color)
}

// =============================================================================
// Embedded Vector SVGs (24x24 optical grid, #FFFFFF alpha mask for GPUI tinting)
// =============================================================================

// Filled optical-balanced transport glyphs (Apple SF / Fluent style)
const SVG_PLAY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M7.5 5.14c0-1.15 1.25-1.86 2.24-1.27l10.2 6.06c.96.57.96 1.97 0 2.54l-10.2 6.06c-.99.59-2.24-.12-2.24-1.27V5.14z"/></svg>"##;

const SVG_PAUSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="6" y="4.5" width="4.2" height="15" rx="1.6" fill="#FFFFFF"/><rect x="13.8" y="4.5" width="4.2" height="15" rx="1.6" fill="#FFFFFF"/></svg>"##;

const SVG_PREV: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="5" y="5.5" width="2.2" height="13" rx="1.1" fill="#FFFFFF"/><path fill="#FFFFFF" d="M18.5 6.45c0-.95-1.05-1.53-1.86-1.02l-8.1 5.15a1.2 1.2 0 0 0 0 2.04l8.1 5.15c.81.51 1.86-.07 1.86-1.02V6.45z"/></svg>"##;

const SVG_NEXT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="16.8" y="5.5" width="2.2" height="13" rx="1.1" fill="#FFFFFF"/><path fill="#FFFFFF" d="M5.5 6.45c0-.95 1.05-1.53 1.86-1.02l8.1 5.15a1.2 1.2 0 0 1 0 2.04l-8.1 5.15c-.81.51-1.86-.07-1.86-1.02V6.45z"/></svg>"##;

// Counter-clockwise skip arrow with pure geometric vector "10" inside (no <text> font dependency)
const SVG_REWIND_10: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M9.5 4.2 6.8 6.5 9.5 8.8"/><path d="M7.4 6.5H12a7.5 7.5 0 1 1-7.2 9.6"/><path d="M9.6 11.4v4.8" stroke-width="1.6"/><path d="M8.6 12.3 9.6 11.4" stroke-width="1.6"/><rect x="12.4" y="11.4" width="3.2" height="4.8" rx="1.5" stroke-width="1.55"/></svg>"##;

// Clockwise skip arrow with pure geometric vector "30" inside (no <text> font dependency)
const SVG_FORWARD_30: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M14.5 4.2 17.2 6.5 14.5 8.8"/><path d="M16.6 6.5H12a7.5 7.5 0 1 0 7.2 9.6"/><path d="M8.1 11.6h2.2c.65 0 1.1.45 1.1 1.05 0 .6-.45 1.05-1.1 1.05H9.2h1.1c.7 0 1.2.48 1.2 1.15 0 .7-.5 1.25-1.2 1.25H8.1" stroke-width="1.5"/><rect x="13.2" y="11.5" width="3.1" height="4.6" rx="1.5" stroke-width="1.5"/></svg>"##;

// Volume glyphs (High / Low / Mute)
const SVG_VOL_HIGH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5.5 6.4 9.2H3.5a1 1 0 0 0-1 1v3.6a1 1 0 0 0 1 1h2.9L11 18.5V5.5z"/><path d="M15.4 8.8a4.6 4.6 0 0 1 0 6.4"/><path d="M18.4 6.1a8.4 8.4 0 0 1 0 11.8"/></svg>"##;

const SVG_VOL_LOW: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5.5 6.4 9.2H3.5a1 1 0 0 0-1 1v3.6a1 1 0 0 0 1 1h2.9L11 18.5V5.5z"/><path d="M15.5 8.8a4.6 4.6 0 0 1 0 6.4"/></svg>"##;

const SVG_VOL_MUTE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5.5 6.4 9.2H3.5a1 1 0 0 0-1 1v3.6a1 1 0 0 0 1 1h2.9L11 18.5V5.5z"/><path d="m21 9.5-5 5"/><path d="m16 9.5 5 5"/></svg>"##;

// Media & Track Controls
const SVG_SUBTITLES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="2.75" y="4.75" width="18.5" height="14.5" rx="2.8"/><path d="M7 12.2h3.2"/><path d="M13 12.2h4"/><path d="M7 15.6h6.2"/><path d="M16 15.6h1"/></svg>"##;

const SVG_AUDIO_LINES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M4 10v4"/><path d="M8 6.5v11"/><path d="M12 4v16"/><path d="M16 7.5v9"/><path d="M20 10.5v3"/></svg>"##;

const SVG_CHAPTERS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M8.5 6.5H20"/><path d="M8.5 12H20"/><path d="M8.5 17.5H20"/><circle cx="4.5" cy="6.5" r="1" fill="#FFFFFF" stroke="none"/><circle cx="4.5" cy="12" r="1" fill="#FFFFFF" stroke="none"/><circle cx="4.5" cy="17.5" r="1" fill="#FFFFFF" stroke="none"/></svg>"##;

const SVG_PIP_ENTER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="2.75" y="4.75" width="18.5" height="14.5" rx="2.5"/><rect x="11.5" y="11" width="7" height="5.5" rx="1.2" fill="#FFFFFF" stroke="none"/></svg>"##;

const SVG_PIP_EXIT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="2.75" y="4.75" width="18.5" height="14.5" rx="2.5"/><path d="M13 14.5 8.5 10"/><path d="M8.5 13.5V10H12"/></svg>"##;

const SVG_FS_ENTER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 9V5.5a1 1 0 0 1 1-1H9"/><path d="M15 4.5h3.5a1 1 0 0 1 1 1V9"/><path d="M19.5 15v3.5a1 1 0 0 1-1 1H15"/><path d="M9 19.5H5.5a1 1 0 0 1-1-1V15"/></svg>"##;

const SVG_FS_EXIT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M9 4.5V8a1 1 0 0 1-1 1H4.5"/><path d="M19.5 9H16a1 1 0 0 1-1-1V4.5"/><path d="M15 19.5V16a1 1 0 0 1 1-1h3.5"/><path d="M4.5 15H8a1 1 0 0 1 1 1v3.5"/></svg>"##;

// Telemetry, Navigation, Settings & Utility Icons
const SVG_ACTIVITY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12h4l2.5-6.5 4.5 13 2.8-6.5H21"/></svg>"##;

const SVG_SETTINGS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.84 1 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>"##;

const SVG_FOLDER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 6.5a2 2 0 0 1 2-2h4.1l2 2.2H18.5a2 2 0 0 1 2 2v8.8a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V6.5z"/></svg>"##;

const SVG_LINK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M10 13.5a4.5 4.5 0 0 0 6.4 0l2.8-2.8a4.5 4.5 0 0 0-6.4-6.4l-1.5 1.5"/><path d="M14 10.5a4.5 4.5 0 0 0-6.4 0l-2.8 2.8a4.5 4.5 0 1 0 6.4 6.4l1.5-1.5"/></svg>"##;

const SVG_BACK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M19 12H5.5"/><path d="m11.5 6-6 6 6 6"/></svg>"##;

const SVG_RESTART: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 11a7.5 7.5 0 1 1 2.2 5.3"/><path d="M4.5 6v5h5"/></svg>"##;

const SVG_CHECK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m5 12.5 4.5 4.5L19 7.5"/></svg>"##;

const SVG_PLUS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><path d="M12 5v14"/><path d="M5 12h14"/></svg>"##;

const SVG_TRASH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 7h15"/><path d="M9.5 4.5h5"/><path d="M6.5 7l.9 11.6a1.8 1.8 0 0 0 1.8 1.6h5.6a1.8 1.8 0 0 0 1.8-1.6L17.5 7"/></svg>"##;

const SVG_CHEVRON_RIGHT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="m9.5 6 6 6-6 6"/></svg>"##;

const SVG_SPARKLES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="m12 3 1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9L12 3z"/><path d="M18.5 16v3"/><path d="M17 17.5h3"/></svg>"##;

const SVG_GAUGE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 14l4-4"/><path d="M4.3 17a9 9 0 1 1 15.4 0"/><circle cx="12" cy="14" r="1.4" fill="#FFFFFF" stroke="none"/></svg>"##;

const SVG_CLOCK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/></svg>"##;

const SVG_LAYERS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="m12 3.5 8.5 4.5L12 12.5 3.5 8 12 3.5z"/><path d="m3.5 12.5 8.5 4.5 8.5-4.5"/><path d="m3.5 16.5 8.5 4.5 8.5-4.5"/></svg>"##;

const SVG_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.9" stroke-linecap="round"><path d="m6.5 6.5 11 11"/><path d="m17.5 6.5-11 11"/></svg>"##;

// Windows 11 Native 1px Precision Caption Glyphs (16x16 grid)
const SVG_WIN_MIN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.2" stroke-linecap="round"><path d="M3 8.5h10"/></svg>"##;

const SVG_WIN_MAX: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.2"><rect x="3.5" y="3.5" width="9" height="9" rx="1.2"/></svg>"##;

const SVG_WIN_RESTORE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.2"><rect x="3.2" y="5.2" width="7.6" height="7.6" rx="1.1"/><path d="M5.5 5.2V4.1c0-.6.5-1.1 1.1-1.1h5.3c.6 0 1.1.5 1.1 1.1v5.3c0 .6-.5 1.1-1.1 1.1h-1.1"/></svg>"##;

const SVG_WIN_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.25" stroke-linecap="round"><path d="m3.8 3.8 8.4 8.4"/><path d="m12.2 3.8-8.4 8.4"/></svg>"##;
