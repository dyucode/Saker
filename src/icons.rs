//! Saker "Falcon-Cut Optical" vector iconography (`24×24` & `16×16` precision grids).
//!
//! Design Language: **Timeless Optical Precision** (Leica M Viewfinder / Hasselblad / Braun).
//! - Eliminates soft bubbly rounded terminals (`stroke-linecap="round"`) in favor of CNC-machined
//!   flat/square cuts (`stroke-linecap="butt"` / `"square"`), crisp miter chamfers
//!   (`stroke-linejoin="miter" stroke-miterlimit="3"`), and Saker's signature **28° Falcon Wing
//!   diagonal slash** across mute, cut, and prism glyphs.
//! - GPUI rasterizes each embedded SVG once into a GPU monochrome alpha sprite atlas (`0` disk I/O,
//!   `1` textured quad draw-call per glyph).

use gpui::{AssetSource, Hsla, Result, SharedString, Styled, Svg, px, svg};
use std::borrow::Cow;

// Core transport & playback glyphs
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

/// Static zero-allocation `AssetSource` serving embedded Falcon-Cut Optical vector SVGs.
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

/// Renders a crisp GPU-cached Falcon-Cut Optical vector SVG glyph.
pub fn icon(path: &'static str, size_px: f32, color: impl Into<Hsla>) -> Svg {
    svg()
        .path(path)
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(color)
}

// =============================================================================
// Falcon-Cut Optical Vector Glyphs (24x24 optical grid, #FFFFFF alpha mask)
// =============================================================================

/// Play: 60° optical prism with recessed Falcon-wing trailing contour on the left spine.
const SVG_PLAY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M6.6 4.35 20.1 12 6.6 19.65 8.35 12 6.6 4.35z"/></svg>"##;

/// Pause: Dual CNC-machined vertical blades with 28° top optical bevel.
const SVG_PAUSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M6.2 5.45 10.1 4.4v15.2H6.2V5.45zm7.7 0L17.8 4.4v15.2h-3.9V5.45z"/></svg>"##;

/// Previous Track: Vertical datum blade + reverse Falcon prism.
const SVG_PREV: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M5.2 5.2h2.1v13.6H5.2V5.2zm13.6-.35L8.6 12l10.2 7.15L17.35 12 18.8 4.85z"/></svg>"##;

/// Next Track: Forward Falcon prism + vertical datum blade.
const SVG_NEXT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M16.7 5.2h2.1v13.6h-2.1V5.2zM5.2 4.85 15.4 12 5.2 19.15 6.65 12 5.2 4.85z"/></svg>"##;

/// Rewind (-10s): Twin stacked aerodynamic Falcon wing chevrons («).
const SVG_REWIND: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.65" stroke-linecap="butt" stroke-linejoin="miter" stroke-miterlimit="3"><path d="M11.6 5.5 4.8 12l6.8 6.5"/><path d="M18.8 5.5 12 12l6.8 6.5"/></svg>"##;

/// Forward (+10s): Twin stacked aerodynamic Falcon wing chevrons (»).
const SVG_FORWARD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.65" stroke-linecap="butt" stroke-linejoin="miter" stroke-miterlimit="3"><path d="M5.2 5.5 12 12l-6.8 6.5"/><path d="M12.4 5.5 19.2 12l-6.8 6.5"/></svg>"##;

/// Volume High: Machined trapezoidal acoustic horn + dual faceted wavefronts.
const SVG_VOL_HIGH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter" stroke-miterlimit="3"><path d="M11.2 5.2 6.5 9.1H3.2v5.8h3.3l4.7 3.9V5.2z"/><path d="M15.2 8.8 16.8 12l-1.6 3.2"/><path d="M18.2 6 21 12l-2.8 6"/></svg>"##;

/// Volume Low: Machined trapezoidal acoustic horn + single faceted wavefront.
const SVG_VOL_LOW: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter" stroke-miterlimit="3"><path d="M11.2 5.2 6.5 9.1H3.2v5.8h3.3l4.7 3.9V5.2z"/><path d="M15.4 8.8 17 12l-1.6 3.2"/></svg>"##;

/// Volume Mute: Horn + 28° Falcon diagonal cut slash.
const SVG_VOL_MUTE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter" stroke-miterlimit="3"><path d="M11.2 5.2 6.5 9.1H3.2v5.8h3.3l4.7 3.9V5.2z"/><path d="M15.4 9.2 20.6 14.8"/><path d="M20.6 9.2 15.4 14.8"/></svg>"##;

/// Subtitles (Default Outline): 16:9 anamorphic cinema frame + precision dual dialogue tracks.
const SVG_SUBTITLES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><rect x="2.8" y="4.8" width="18.4" height="14.4" rx="1.2"/><path d="M6.2 12.4h4.2"/><path d="M12.2 12.4h5.6"/><path d="M6.2 15.6h7.4"/><path d="M15.2 15.6h2.6"/></svg>"##;

/// Subtitles (Active Filled): Solid optical frame with negative-space cut dialogue bars.
const SVG_SUBTITLES_ON: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#FFFFFF" fill-rule="evenodd" d="M3.8 4.5h16.4c.77 0 1.3.53 1.3 1.3v12.4c0 .77-.53 1.3-1.3 1.3H3.8c-.77 0-1.3-.53-1.3-1.3V5.8c0-.77.53-1.3 1.3-1.3zm2.4 7.1v1.6h4.4v-1.6H6.2zm6 0v1.6h5.6v-1.6h-5.6zm-6 3.3v1.6h7.4v-1.6H6.2zm9 0v1.6h2.6v-1.6h-2.6z"/></svg>"##;

/// Audio Track / Spectrum: 5 asymmetric flat-cut acoustic analyzer bars.
const SVG_AUDIO_LINES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.65" stroke-linecap="butt"><path d="M4 9.5v5"/><path d="M8 6v12"/><path d="M12 3.5v17"/><path d="M16 7v10"/><path d="M20 10v4"/></svg>"##;

/// Chapters & Playlist Drawer: Diamond optical markers + crisp horizontal tracks.
const SVG_CHAPTERS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt"><path d="M8.5 6.5H20.5"/><path d="M8.5 12H20.5"/><path d="M8.5 17.5H20.5"/><path fill="#FFFFFF" stroke="none" d="M4.8 5.1 6.2 6.5 4.8 7.9 3.4 6.5zM4.8 10.6 6.2 12 4.8 13.4 3.4 12zM4.8 16.1 6.2 17.5 4.8 18.9 3.4 17.5z"/></svg>"##;

/// Picture-in-Picture Enter: Anamorphic frame + crisp floating lower-right prism viewport.
const SVG_PIP_ENTER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><rect x="2.8" y="4.8" width="18.4" height="14.4" rx="1.2"/><rect x="11.4" y="11" width="7.4" height="5.8" fill="#FFFFFF" stroke="none"/></svg>"##;

/// Picture-in-Picture Exit: Anamorphic frame + precision diagonal return vector.
const SVG_PIP_EXIT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><rect x="2.8" y="4.8" width="18.4" height="14.4" rx="1.2"/><path d="M14.2 14.8 8.2 8.8"/><path d="M8.2 13.4V8.8h4.6"/></svg>"##;

/// Fullscreen Enter: Leica optical viewfinder 4-corner framing brackets.
const SVG_FS_ENTER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.65" stroke-linecap="butt" stroke-linejoin="miter"><path d="M4.2 9.2V4.2h5"/><path d="M14.8 4.2h5v5"/><path d="M19.8 14.8v5h-5"/><path d="M9.2 19.8h-5v-5"/></svg>"##;

/// Fullscreen Exit: Inverted 4-corner optical convergence brackets.
const SVG_FS_EXIT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.65" stroke-linecap="butt" stroke-linejoin="miter"><path d="M9.2 4.2v5h-5"/><path d="M19.8 9.2h-5v-5"/><path d="M14.8 19.8v-5h5"/><path d="M4.2 14.8h5v5"/></svg>"##;

/// Shuffle: Precision 45° intersecting optical routing paths.
const SVG_SHUFFLE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><path d="M16.2 4.5h4.3v4.3"/><path d="M3.5 18.5h3.8l9.5-14h3.7"/><path d="M20.5 15.2v4.3h-4.3"/><path d="M3.5 5.5h3.8l2.7 4"/><path d="M14 14.5l2.8 4h3.7"/></svg>"##;

/// Repeat All: Angular closed optical loop with razor arrowheads.
const SVG_REPEAT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><path d="M16.8 3.2 20.2 6.5l-3.4 3.3"/><path d="M3.8 11V6.5h16.2"/><path d="M7.2 20.8 3.8 17.5l3.4-3.3"/><path d="M20.2 13v4.5H4"/></svg>"##;

/// Repeat One: Angular closed loop + centered precision numeral 1.
const SVG_REPEAT_ONE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><path d="M16.8 3.2 20.2 6.5l-3.4 3.3"/><path d="M3.8 11V6.5h16.2"/><path d="M7.2 20.8 3.8 17.5l3.4-3.3"/><path d="M20.2 13v4.5H4"/><path d="M10.8 10.2 12.3 9v6"/></svg>"##;

/// Capture / Screenshot: Leica viewfinder brackets + center optical reticle crosshair.
const SVG_CAPTURE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><path d="M3.5 8.5V4.8h3.7"/><path d="M16.8 4.8h3.7v3.7"/><path d="M20.5 15.5v3.7h-3.7"/><path d="M7.2 19.2H3.5v-3.7"/><circle cx="12" cy="12" r="2.8"/><path d="M12 7.2v1.6M12 15.2v1.6M7.2 12h1.6M15.2 12h1.6"/></svg>"##;

/// Hardware Decode Silicon Die (`HW+` Zero-Copy indicator).
const SVG_HW_CHIP: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.5" stroke-linecap="butt" stroke-linejoin="miter"><rect x="6" y="6" width="12" height="12" rx="1"/><rect x="9.5" y="9.5" width="5" height="5" fill="#FFFFFF" stroke="none"/><path d="M9 3v3M15 3v3M9 18v3M15 18v3M3 9h3M3 15h3M18 9h3M18 15h3"/></svg>"##;

/// HQ Optical Enhancement (Inactive): 6-blade Leica cinema lens aperture diaphragm.
const SVG_HQ_OPTICAL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.5" stroke-linecap="butt" stroke-linejoin="miter"><circle cx="12" cy="12" r="9"/><path d="M14.3 3.3 9.8 11.2"/><path d="M20.2 8.2 11.1 8.2"/><path d="M18.9 17.6 14.3 9.8"/><path d="M9.7 20.7 14.2 12.8"/><path d="M3.8 15.8 12.9 15.8"/><path d="M5.1 6.4 9.7 14.2"/></svg>"##;

/// HQ Optical Enhancement (Active): Aperture diaphragm with illuminated solid diamond prism core.
const SVG_HQ_OPTICAL_ON: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt"><circle cx="12" cy="12" r="9"/><path d="M14.3 3.3 10.2 10.5M20.2 8.2h-8.3M18.9 17.6l-4.1-7.2M9.7 20.7l4.1-7.2M3.8 15.8h8.3M5.1 6.4l4.1 7.2"/><path fill="#FFFFFF" stroke="none" d="M12 8.6 15.4 12 12 15.4 8.6 12z"/></svg>"##;

/// Video Media Item: Anamorphic film frame with internal Falcon play prism.
const SVG_FILM: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linejoin="miter"><rect x="2.8" y="4.8" width="18.4" height="14.4" rx="1.2"/><path fill="#FFFFFF" stroke="none" d="M9.8 8.7 15.6 12l-5.8 3.3 .75-3.3z"/></svg>"##;

/// Audio Media Item: Angular geometric studio beam note.
const SVG_MUSIC: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><path d="M9 17.5V5.4l10.5-1.9v12"/><rect x="4.2" y="15.2" width="4.8" height="4" rx="0.8"/><rect x="14.7" y="13.2" width="4.8" height="4" rx="0.8"/></svg>"##;

/// Resume / History: Calibrated chronometer dial with reverse datum arrow.
const SVG_HISTORY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.6" stroke-linecap="butt" stroke-linejoin="miter"><path d="M3.6 12a8.4 8.4 0 1 0 2.3-5.8"/><path d="M3.5 3.8v4.6h4.6"/><path d="M12 7.6v4.6l3.2 2"/></svg>"##;

/// Open File / Ingest: Machined tray + crisp vertical intake vector.
const SVG_UPLOAD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><path d="M12 15.2V4.2"/><path d="M7.6 8.6 12 4.2l4.4 4.4"/><path d="M3.8 14.8v4.4h16.4v-4.4"/></svg>"##;

/// Telemetry / Stats for Nerds: Razor-sharp oscilloscope pulse trace.
const SVG_ACTIVITY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.65" stroke-linecap="butt" stroke-linejoin="miter" stroke-miterlimit="4"><path d="M2.5 12h4.3l2.6-6.8 5 13.6 2.8-6.8h4.3"/></svg>"##;

/// Preferences / Settings: Machined hexagonal optical lens nut + calibrated inner aperture ring
/// (replaces generic cartoon flower gear).
const SVG_SETTINGS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><path d="M12 2.8 20 7.4v9.2L12 21.2 4 16.6V7.4L12 2.8z"/><circle cx="12" cy="12" r="3.2"/><path d="M12 2.8v2.4M20 7.4l-2.1 1.2M20 16.6l-2.1-1.2M12 21.2v-2.4M4 16.6l2.1-1.2M4 7.4l2.1 1.2"/></svg>"##;

/// Back Navigation: Precision horizontal vector + 45° mitered arrowhead.
const SVG_BACK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.65" stroke-linecap="butt" stroke-linejoin="miter"><path d="M19.5 12H5.2"/><path d="M11.2 6 5.2 12l6 6"/></svg>"##;

/// Active Checkmark: Crisp mitered validation tick.
const SVG_CHECK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="butt" stroke-linejoin="miter"><path d="M4.8 12.4 9.6 17.2 19.4 7.2"/></svg>"##;

/// Plus / Add URL: Crisp orthogonal crosshair.
const SVG_PLUS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="butt"><path d="M12 4.5v15"/><path d="M4.5 12h15"/></svg>"##;

/// Clear / Delete: Angular canister with clean vertical flutes.
const SVG_TRASH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><path d="M4.2 6.8h15.6"/><path d="M9.2 4.2h5.6v2.6H9.2z"/><path d="M6.4 6.8l.8 12.8h9.6l.8-12.8"/><path d="M10.2 10.4v5.8M13.8 10.4v5.8"/></svg>"##;

/// Speed Tachometer (`GAUGE`): Calibrated optical dial + 28° needle.
const SVG_GAUGE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><path d="M4.2 17.2a9 9 0 1 1 15.6 0"/><path d="M12 3v2.2M4.4 10.5h2.2M17.4 10.5h2.2"/><path d="M12 14.2 16.8 8.6"/><rect x="10.8" y="13" width="2.4" height="2.4" fill="#FFFFFF" stroke="none"/></svg>"##;

/// Clock / Duration: Precision dial + orthogonal hands.
const SVG_CLOCK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><circle cx="12" cy="12" r="8.6"/><path d="M12 7.2V12l3.4 2"/></svg>"##;

/// Multi-Plane / Video Tracks (`LAYERS`): Stacked isometric optical glass plates.
const SVG_LAYERS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.55" stroke-linecap="butt" stroke-linejoin="miter"><path d="M12 3.6 20.6 8 12 12.4 3.4 8 12 3.6z"/><path d="M3.4 12.4 12 16.8l8.6-4.4"/><path d="M3.4 16.4 12 20.8l8.6-4.4"/></svg>"##;

/// Close (`CLOSE`): Crisp flat-cut diagonal cross.
const SVG_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.75" stroke-linecap="butt"><path d="m6.2 6.2 11.6 11.6"/><path d="m17.8 6.2-11.6 11.6"/></svg>"##;

// Windows 11 Native 1px Precision Caption Glyphs (16x16 pixel-snapped grid)
const SVG_WIN_MIN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.15" stroke-linecap="butt"><path d="M3 8.5h10"/></svg>"##;

const SVG_WIN_MAX: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.15" stroke-linejoin="miter"><rect x="3.5" y="3.5" width="9" height="9"/></svg>"##;

const SVG_WIN_RESTORE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.15" stroke-linejoin="miter"><rect x="3.2" y="5.2" width="7.6" height="7.6"/><path d="M5.4 5.2V3.2h7.4v7.4h-2"/></svg>"##;

const SVG_WIN_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#FFFFFF" stroke-width="1.2" stroke-linecap="butt"><path d="m3.6 3.6 8.8 8.8"/><path d="m12.4 3.6-8.8 8.8"/></svg>"##;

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
            let Some(bytes) = SakerAssets::lookup(key) else {
                return Err("missing icon byte slice in SakerAssets::lookup");
            };
            let Ok(xml) = std::str::from_utf8(bytes) else {
                return Err("icon bytes are not valid UTF-8");
            };
            if !xml.starts_with("<svg ") || !xml.ends_with("</svg>") {
                return Err("icon XML missing <svg> root envelope");
            }
            if xml.contains("stroke-linecap=\"round\"") {
                return Err("soft round linecap leaked into Falcon-Cut Optical icon set");
            }
        }
        Ok(())
    }
}
