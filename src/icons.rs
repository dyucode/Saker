//! Saker "Falcon-Prism Solid + Negative-Slit" unified vector iconography (`24×24` & `16×16` grids).
//!
//! Design Language: **Timeless Optical Precision — Solid Architectural Silhouettes**
//! - Replaces thin wireframe outlines (indistinguishable at `16px–18px`) with bold filled geometric
//!   masses, razor-sharp **28° Falcon Wing recessed trailing contours**, and high-contrast
//!   negative-space optical slits across Welcome, Video, Music, and Settings modes.
//! - Zero `stroke-linecap="round"` anywhere in the icon set (enforced statically by unit tests).
//! - GPUI rasterizes each embedded SVG once into its D3D11 monochrome alpha sprite atlas (`0` disk I/O,
//!   `1` instanced quad draw-call per glyph).

use gpui::{AssetSource, Hsla, Result, SharedString, Styled, Svg, px, svg};
use std::borrow::Cow;

// Core transport & playback glyphs (100% shared between Video & Music modes)
pub const PLAY: &str = "icons/play.svg";
pub const PAUSE: &str = "icons/pause.svg";
pub const PREV: &str = "icons/prev.svg";
pub const NEXT: &str = "icons/next.svg";
pub const REWIND: &str = "icons/rewind.svg";
pub const FORWARD: &str = "icons/forward.svg";

// Acoustic & track glyphs
pub const VOL_HIGH: &str = "icons/vol_high.svg";
pub const VOL_LOW: &str = "icons/vol_low.svg";
pub const VOL_MUTE: &str = "icons/vol_mute.svg";
pub const SUBTITLES: &str = "icons/subtitles.svg";
pub const SUBTITLES_ON: &str = "icons/subtitles_on.svg";
pub const AUDIO_LINES: &str = "icons/audio_lines.svg";
pub const CHAPTERS: &str = "icons/chapters.svg";

// Viewport & optical instrument glyphs
pub const PIP_ENTER: &str = "icons/pip_enter.svg";
pub const PIP_EXIT: &str = "icons/pip_exit.svg";
pub const FS_ENTER: &str = "icons/fs_enter.svg";
pub const FS_EXIT: &str = "icons/fs_exit.svg";
pub const SHUFFLE: &str = "icons/shuffle.svg";
pub const REPEAT: &str = "icons/repeat.svg";
pub const REPEAT_ONE: &str = "icons/repeat_one.svg";
pub const CAPTURE: &str = "icons/capture.svg";
pub const HW_CHIP: &str = "icons/hw_chip.svg";
pub const HQ_OPTICAL: &str = "icons/hq_optical.svg";
pub const HQ_OPTICAL_ON: &str = "icons/hq_optical_on.svg";
pub const UPDATE_ARROW: &str = "icons/update_arrow.svg";

// Navigation & chrome glyphs
pub const FILM: &str = "icons/film.svg";
pub const MUSIC: &str = "icons/music.svg";
pub const HISTORY: &str = "icons/history.svg";
pub const UPLOAD: &str = "icons/upload.svg";
pub const ACTIVITY: &str = "icons/activity.svg";
pub const SETTINGS: &str = "icons/settings.svg";
pub const BACK: &str = "icons/back.svg";
pub const CHECK: &str = "icons/check.svg";
pub const PLUS: &str = "icons/plus.svg";
pub const TRASH: &str = "icons/trash.svg";
pub const SPARKLES: &str = "icons/sparkles.svg";
pub const GAUGE: &str = "icons/gauge.svg";
pub const CLOCK: &str = "icons/clock.svg";
pub const LAYERS: &str = "icons/layers.svg";
pub const CLOSE: &str = "icons/close.svg";
pub const WIN_MIN: &str = "icons/win_min.svg";
pub const WIN_MAX: &str = "icons/win_max.svg";
pub const WIN_RESTORE: &str = "icons/win_restore.svg";
pub const WIN_CLOSE: &str = "icons/win_close.svg";

/// Static zero-allocation `AssetSource` serving embedded Falcon-Prism Solid vector SVGs.
pub struct SakerAssets;

impl SakerAssets {
    #[must_use]
    pub fn lookup(path: &str) -> Option<&'static [u8]> {
        match path {
            PLAY => Some(SVG_PLAY),
            PAUSE => Some(SVG_PAUSE),
            PREV => Some(SVG_PREV),
            NEXT => Some(SVG_NEXT),
            REWIND => Some(SVG_REWIND),
            FORWARD => Some(SVG_FORWARD),
            VOL_HIGH => Some(SVG_VOL_HIGH),
            VOL_LOW => Some(SVG_VOL_LOW),
            VOL_MUTE => Some(SVG_VOL_MUTE),
            SUBTITLES => Some(SVG_SUBTITLES),
            SUBTITLES_ON => Some(SVG_SUBTITLES_ON),
            AUDIO_LINES => Some(SVG_AUDIO_LINES),
            CHAPTERS => Some(SVG_CHAPTERS),
            PIP_ENTER => Some(SVG_PIP_ENTER),
            PIP_EXIT => Some(SVG_PIP_EXIT),
            FS_ENTER => Some(SVG_FS_ENTER),
            FS_EXIT => Some(SVG_FS_EXIT),
            SHUFFLE => Some(SVG_SHUFFLE),
            REPEAT => Some(SVG_REPEAT),
            REPEAT_ONE => Some(SVG_REPEAT_ONE),
            CAPTURE => Some(SVG_CAPTURE),
            HW_CHIP => Some(SVG_HW_CHIP),
            HQ_OPTICAL | SPARKLES => Some(SVG_HQ_OPTICAL),
            HQ_OPTICAL_ON => Some(SVG_HQ_OPTICAL_ON),
            UPDATE_ARROW => Some(SVG_UPDATE_ARROW),
            FILM => Some(SVG_FILM),
            MUSIC => Some(SVG_MUSIC),
            HISTORY => Some(SVG_HISTORY),
            UPLOAD => Some(SVG_UPLOAD),
            ACTIVITY => Some(SVG_ACTIVITY),
            SETTINGS => Some(SVG_SETTINGS),
            BACK => Some(SVG_BACK),
            CHECK => Some(SVG_CHECK),
            PLUS => Some(SVG_PLUS),
            TRASH => Some(SVG_TRASH),
            GAUGE => Some(SVG_GAUGE),
            CLOCK => Some(SVG_CLOCK),
            LAYERS => Some(SVG_LAYERS),
            CLOSE => Some(SVG_CLOSE),
            WIN_MIN => Some(SVG_WIN_MIN),
            WIN_MAX => Some(SVG_WIN_MAX),
            WIN_RESTORE => Some(SVG_WIN_RESTORE),
            WIN_CLOSE => Some(SVG_WIN_CLOSE),
            _ => None,
        }
    }
}

impl AssetSource for SakerAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::lookup(path).map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// Renders a crisp GPU-cached Falcon-Prism vector SVG glyph.
pub fn icon(path: &'static str, size_px: f32, color: impl Into<Hsla>) -> Svg {
    svg()
        .path(path)
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(color)
}

// =============================================================================
// Falcon-Prism Solid + Negative-Slit Vector Glyphs (24x24 grid, #FFFFFF mask)
// =============================================================================

/// Play: Bold solid 60° Falcon-tail recessed prism (unmistakable inside 44px/48px Amber shutter button).
const SVG_PLAY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M6.4 3.9 20.6 12 6.4 20.1 8.6 12 6.4 3.9z"/></svg>"##;

/// Pause: Dual solid CNC-machined vertical blades with 28° top optical bevel.
const SVG_PAUSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M5.8 5.2 10.2 4v16H5.8V5.2zm8 0L18.2 4v16h-4.4V5.2z"/></svg>"##;

/// Previous Track: Solid vertical datum blade + solid reverse Falcon prism.
const SVG_PREV: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M4.8 4.8h2.4v14.4H4.8V4.8zm14.4-.4L8.2 12l11 7.6-1.8-7.6 1.8-7.6z"/></svg>"##;

/// Next Track: Solid forward Falcon prism + solid vertical datum blade.
const SVG_NEXT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M16.8 4.8h2.4v14.4h-2.4V4.8zM4.8 4.4 15.8 12l-11 7.6L6.6 12 4.8 4.4z"/></svg>"##;

/// Rewind / Slow-Mo (`«`): Twin solid aerodynamic swept Falcon wings (replaces thin wireframe `< <`).
const SVG_REWIND: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M11.8 5 3.6 12l8.2 7-1.6-7 1.6-7zm8 0-8.2 7 8.2 7-1.6-7 1.6-7z"/></svg>"##;

/// Fast-Forward / Multi-Speed (`»`): Twin solid aerodynamic swept Falcon wings (replaces thin wireframe `> >`).
const SVG_FORWARD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M4.2 5 12.4 12l-8.2 7 1.6-7-1.6-7zm8 0 8.2 7-8.2 7 1.6-7-1.6-7z"/></svg>"##;

/// Volume High: Solid trapezoidal acoustic horn + dual crisp faceted wavefronts.
const SVG_VOL_HIGH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M11.4 4.6 6.2 8.8H2.8v6.4h3.4l5.2 4.2V4.6z"/><path fill="none" stroke="#FFFFFF" stroke-width="1.95" stroke-linecap="butt" stroke-linejoin="miter" d="M15.2 8.6 17 12l-1.8 3.4M18.4 5.8 21.4 12l-3 6.2"/></svg>"##;

/// Volume Low: Solid trapezoidal acoustic horn + single faceted wavefront.
const SVG_VOL_LOW: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M11.4 4.6 6.2 8.8H2.8v6.4h3.4l5.2 4.2V4.6z"/><path fill="none" stroke="#FFFFFF" stroke-width="1.95" stroke-linecap="butt" stroke-linejoin="miter" d="M15.4 8.6 17.2 12l-1.8 3.4"/></svg>"##;

/// Volume Mute: Solid horn + precision diagonal cross cut.
const SVG_VOL_MUTE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" fill-opacity="0.6" d="M11.4 4.6 6.2 8.8H2.8v6.4h3.4l5.2 4.2V4.6z"/><path fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="butt" d="m15.2 9 5.6 6m0-6-5.6 6"/></svg>"##;

/// Subtitles (Default): Crisp architectural cinema frame + bold dialogue bars.
const SVG_SUBTITLES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="butt" stroke-linejoin="miter"><path d="M2.8 4.8h18.4v14.4H2.8z"/><path d="M6.2 12.2h4.4M12.2 12.2h5.6M6.2 15.6h7.6"/></svg>"##;

/// Subtitles (Active): High-contrast solid optical block with negative-space cut dialogue slits.
const SVG_SUBTITLES_ON: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" fill-rule="evenodd" d="M2.6 4.6h18.8v14.8H2.6V4.6zm3.6 7v1.8h4.6v-1.8H6.2zm6.2 0v1.8h5.4v-1.8h-5.4zm-6.2 3.4v1.8h8v-1.8h-8zm9.4 0v1.8h2.2v-1.8h-2.2z"/></svg>"##;

/// Audio Spectrum: 5 solid flat-cut acoustic analyzer columns.
const SVG_AUDIO_LINES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="butt"><path d="M4 9.5v5M8 6v12M12 3.5v17M16 7v10M20 10v4"/></svg>"##;

/// Chapters & Playlist Drawer: Solid optical diamond markers + bold horizontal tracks (shared across Video & Music).
const SVG_CHAPTERS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M4.8 4.8 6.6 6.6 4.8 8.4 3 6.6zm0 5.4 1.8 1.8-1.8 1.8L3 12zm0 5.4 1.8 1.8-1.8 1.8-1.8-1.8z"/><path fill="none" stroke="#FFFFFF" stroke-width="1.95" stroke-linecap="butt" d="M8.8 6.6h12M8.8 12h12M8.8 17.4h12"/></svg>"##;

/// Picture-in-Picture Enter: Architectural frame + solid illuminated floating viewport block.
const SVG_PIP_ENTER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linejoin="miter" d="M2.8 4.8h18.4v14.4H2.8z"/><path fill="#FFFFFF" d="M11.2 10.8h7.8v6.2h-7.8z"/></svg>"##;

/// Picture-in-Picture Exit: Architectural frame + bold return vector.
const SVG_PIP_EXIT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.85" stroke-linecap="butt" stroke-linejoin="miter"><path d="M2.8 4.8h18.4v14.4H2.8z"/><path d="M14.4 14.8 8.2 8.6M8.2 13.4V8.6H13"/></svg>"##;

/// Fullscreen Enter: Leica optical viewfinder 4-corner framing brackets.
const SVG_FS_ENTER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="butt" stroke-linejoin="miter"><path d="M4 9.5V4h5.5M14.5 4H20v5.5M20 14.5V20h-5.5M9.5 20H4v-5.5"/></svg>"##;

/// Fullscreen Exit: Inverted 4-corner optical convergence brackets.
const SVG_FS_EXIT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="butt" stroke-linejoin="miter"><path d="M9.5 4v5.5H4M20 9.5h-5.5V4M14.5 20v-5.5H20M4 14.5h5.5V20"/></svg>"##;

/// Shuffle: Precision 45° intersecting optical routing paths.
const SVG_SHUFFLE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.85" stroke-linecap="butt" stroke-linejoin="miter"><path d="M16.2 4.5h4.3v4.3M3.5 18.5h3.8l9.5-14h3.7M20.5 15.2v4.3h-4.3M3.5 5.5h3.8l2.7 4M14 14.5l2.8 4h3.7"/></svg>"##;

/// Repeat All: Angular closed optical loop with razor arrowheads.
const SVG_REPEAT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.85" stroke-linecap="butt" stroke-linejoin="miter"><path d="m16.8 3.2 3.4 3.3-3.4 3.3M3.8 11V6.5h16.2M7.2 20.8 3.8 17.5l3.4-3.3M20.2 13v4.5H4"/></svg>"##;

/// Repeat One: Angular closed loop + centered precision numeral 1.
const SVG_REPEAT_ONE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.85" stroke-linecap="butt" stroke-linejoin="miter"><path d="m16.8 3.2 3.4 3.3-3.4 3.3M3.8 11V6.5h16.2M7.2 20.8 3.8 17.5l3.4-3.3M20.2 13v4.5H4M10.8 10.2 12.3 9v6"/></svg>"##;

/// Capture / Screenshot (Consolidated in Settings & Context Menu): Leica viewfinder + solid center reticle.
const SVG_CAPTURE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="butt" stroke-linejoin="miter" d="M3.5 8.5V4.8h3.7M16.8 4.8h3.7v3.7M20.5 15.5v3.7h-3.7M7.2 19.2H3.5v-3.7"/><circle cx="12" cy="12" r="2.7" fill="#FFFFFF"/></svg>"##;

/// Hardware Decode Silicon Die (`HW+` transient toast indicator).
const SVG_HW_CHIP: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="butt" stroke-linejoin="miter" d="M6 6h12v12H6zM9 2.5V6M15 2.5V6M9 18v3.5M15 18v3.5M2.5 9H6M2.5 15H6M18 9h3.5M18 15h3.5"/><rect x="9.5" y="9.5" width="5" height="5" fill="#FFFFFF"/></svg>"##;

/// HQ Optical Enhancement (Consolidated in Settings): 6-blade Leica aperture + diamond prism core.
const SVG_HQ_OPTICAL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.65" stroke-linecap="butt"><circle cx="12" cy="12" r="9"/><path d="M14.3 3.3 9.8 11.2M20.2 8.2h-9.1M18.9 17.6l-4.6-7.8M9.7 20.7l4.5-7.9M3.8 15.8h9.1M5.1 6.4l4.6 7.8"/></svg>"##;

/// HQ Optical Enhancement (Active): Aperture diaphragm with solid illuminated diamond core.
const SVG_HQ_OPTICAL_ON: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="9" fill="none" stroke="#FFFFFF" stroke-width="1.7"/><path fill="none" stroke="#FFFFFF" stroke-width="1.6" stroke-linecap="butt" d="M14.3 3.3 10.2 10.5M20.2 8.2h-8.3M18.9 17.6l-4.1-7.2M9.7 20.7l4.1-7.2M3.8 15.8h8.3M5.1 6.4l4.1 7.2"/><path fill="#FFFFFF" d="M12 8.4 15.6 12 12 15.6 8.4 12z"/></svg>"##;

/// Video Media Item: Architectural cinema frame + internal solid Falcon play prism.
const SVG_FILM: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linejoin="miter" d="M2.8 4.8h18.4v14.4H2.8z"/><path fill="#FFFFFF" d="M9.6 8.4 16 12l-6.4 3.6.9-3.6z"/></svg>"##;

/// Audio Media Item: Solid geometric note heads + slanted studio beam.
const SVG_MUSIC: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="none" stroke="#FFFFFF" stroke-width="1.85" stroke-linecap="butt" stroke-linejoin="miter" d="M9 17V5.4l10.5-2v11.8"/><rect x="4" y="14.8" width="5.2" height="4.2" fill="#FFFFFF"/><rect x="14.5" y="12.8" width="5.2" height="4.2" fill="#FFFFFF"/></svg>"##;

/// Resume / History: Calibrated chronometer dial + reverse datum arrow.
const SVG_HISTORY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="butt" stroke-linejoin="miter"><path d="M3.6 12a8.4 8.4 0 1 0 2.3-5.8M3.5 3.8v4.6h4.6M12 7.6v4.6l3.2 2"/></svg>"##;

/// Open File / Ingest: Machined tray + crisp vertical intake vector.
const SVG_UPLOAD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.85" stroke-linecap="butt" stroke-linejoin="miter"><path d="M12 15.2V4.2M7.5 8.6 12 4.2l4.5 4.4M3.8 14.8v4.4h16.4v-4.4"/></svg>"##;

/// Telemetry / Stats for Nerds: Razor-sharp oscilloscope pulse trace.
const SVG_ACTIVITY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.9" stroke-linecap="butt" stroke-linejoin="miter" stroke-miterlimit="4"><path d="M2.5 12h4.2l2.6-6.8 5 13.6 2.8-6.8h4.4"/></svg>"##;

/// Preferences / Settings: Hexagonal CNC optical nut + solid center aperture core (shared across all 3 modes).
const SVG_SETTINGS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linejoin="miter" d="M12 2.8 20 7.4v9.2L12 21.2 4 16.6V7.4L12 2.8z"/><circle cx="12" cy="12" r="3.2" fill="#FFFFFF"/></svg>"##;

/// Back Navigation: Precision horizontal vector + 45° mitered arrowhead.
const SVG_BACK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.9" stroke-linecap="butt" stroke-linejoin="miter"><path d="M19.5 12H5.2M11.2 6l-6 6 6 6"/></svg>"##;

/// Active Checkmark: Crisp mitered validation tick.
const SVG_CHECK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2.1" stroke-linecap="butt" stroke-linejoin="miter"><path d="M4.8 12.4 9.6 17.2 19.4 7.2"/></svg>"##;

/// Plus / Add URL: Crisp orthogonal crosshair.
const SVG_PLUS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="butt"><path d="M12 4.5v15M4.5 12h15"/></svg>"##;

/// Clear / Delete: Angular canister with vertical flutes.
const SVG_TRASH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="butt" stroke-linejoin="miter"><path d="M4.2 6.8h15.6M9.2 4.2h5.6v2.6H9.2zM6.4 6.8l.8 12.8h9.6l.8-12.8M10.2 10.4v5.8M13.8 10.4v5.8"/></svg>"##;

/// Speed Tachometer (`GAUGE`): Calibrated optical dial + 28° needle.
const SVG_GAUGE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="butt" d="M4.2 17.2a9 9 0 1 1 15.6 0M12 3v2.2M4.4 10.5h2.2M17.4 10.5h2.2M12 14.2 16.8 8.6"/><rect x="10.8" y="13" width="2.4" height="2.4" fill="#FFFFFF"/></svg>"##;

/// Clock / Duration: Precision dial + orthogonal hands.
const SVG_CLOCK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="butt" stroke-linejoin="miter"><circle cx="12" cy="12" r="8.6"/><path d="M12 7.2V12l3.4 2"/></svg>"##;

/// Multi-Plane / Video Tracks (`LAYERS`): Stacked isometric optical glass plates.
const SVG_LAYERS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="butt" stroke-linejoin="miter"><path d="M12 3.6 20.6 8 12 12.4 3.4 8 12 3.6zM3.4 12.4 12 16.8l8.6-4.4M3.4 16.4 12 20.8l8.6-4.4"/></svg>"##;

/// Close (`CLOSE`): Crisp flat-cut diagonal cross.
const SVG_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.9" stroke-linecap="butt"><path d="m6.2 6.2 11.6 11.6m0-11.6L6.2 17.8"/></svg>"##;

// Windows 11 Native 1px Precision Caption Glyphs (16x16 pixel-snapped grid)
const SVG_WIN_MIN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.25" stroke-linecap="butt"><path d="M3 8.5h10"/></svg>"##;

const SVG_WIN_MAX: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.25" stroke-linejoin="miter"><rect x="3.5" y="3.5" width="9" height="9"/></svg>"##;

const SVG_WIN_RESTORE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.25" stroke-linejoin="miter"><rect x="3.2" y="5.2" width="7.6" height="7.6"/><path d="M5.4 5.2V3.2h7.4v7.4h-2"/></svg>"##;

const SVG_WIN_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.3" stroke-linecap="butt"><path d="m3.6 3.6 8.8 8.8m0-8.8-8.8 8.8"/></svg>"##;

const SVG_UPDATE_ARROW: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M12 3L18.5 9.5H14.2V16H9.8V9.5H5.5L12 3ZM5 18H19V20.5H5V18Z"/></svg>"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_falcon_cut_icons_are_valid_embedded_svgs() -> std::result::Result<(), &'static str>
    {
        let all = [
            PLAY,
            PAUSE,
            PREV,
            NEXT,
            REWIND,
            FORWARD,
            VOL_HIGH,
            VOL_LOW,
            VOL_MUTE,
            SUBTITLES,
            SUBTITLES_ON,
            AUDIO_LINES,
            CHAPTERS,
            PIP_ENTER,
            PIP_EXIT,
            FS_ENTER,
            FS_EXIT,
            SHUFFLE,
            REPEAT,
            REPEAT_ONE,
            CAPTURE,
            HW_CHIP,
            HQ_OPTICAL,
            HQ_OPTICAL_ON,
            UPDATE_ARROW,
            FILM,
            MUSIC,
            HISTORY,
            UPLOAD,
            ACTIVITY,
            SETTINGS,
            BACK,
            CHECK,
            PLUS,
            TRASH,
            SPARKLES,
            GAUGE,
            CLOCK,
            LAYERS,
            CLOSE,
            WIN_MIN,
            WIN_MAX,
            WIN_RESTORE,
            WIN_CLOSE,
        ];
        for key in all {
            let bytes = SakerAssets::lookup(key).ok_or("missing icon lookup entry")?;
            let text = std::str::from_utf8(bytes).map_err(|_| "invalid UTF-8 in SVG")?;
            if !text.starts_with("<svg ") || !text.ends_with("</svg>") {
                return Err("malformed SVG root boundaries");
            }
            if text.contains("stroke-linecap=\"round\"") {
                return Err("round linecap violates Falcon-Prism optical precision spec");
            }
        }
        Ok(())
    }
}
