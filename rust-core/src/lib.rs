//! Saker Pure-Rust ARM64 NEON Static Core (`libsaker_core.a`) — C FFI Surface for Native Swift/AppKit.

pub mod audio_dsp;
#[cfg(target_os = "macos")]
pub mod coreaudio_macos;
pub mod cue_sheet;
pub mod lyrics;
pub mod ring_buffer;
pub mod rust_audio_engine;
pub mod rust_dsd;
pub mod rust_hdr_meta;

use crate::rust_audio_engine::RustAudioEngine;
use std::ffi::{CStr, c_char};

#[repr(C)]
pub struct SakerCoreAudioSnapshot {
    pub active: bool,
    pub paused: bool,
    pub eof: bool,
    pub position: f64,
    pub duration: f64,
    pub sample_rate: u32,
    pub channels: u32,
    pub codec: [u8; 32],
    pub lyric_line: [u8; 256],
    pub lyric_translation: [u8; 256],
}

#[repr(C)]
pub struct SakerCoreSubAutoFit {
    pub scale: f64,
    pub pos: i32,
    pub margin_y: i32,
}

fn copy_c_buf(src: &str, dst: &mut [u8]) {
    dst.fill(0);
    let max_copy = dst.len().saturating_sub(1);
    let bytes = src.as_bytes();
    let mut len = bytes.len().min(max_copy);
    // Avoid splitting a multi-byte UTF-8 character
    while len > 0 && !src.is_char_boundary(len) {
        len -= 1;
    }
    dst[..len].copy_from_slice(&bytes[..len]);
}

#[unsafe(no_mangle)]
pub extern "C" fn saker_core_version() -> *const c_char {
    c"Saker Pure-Rust ARM64 NEON Core 1.5.0".as_ptr()
}

/// Returns `true` if `path` is supported by Saker's Pure-Rust Hi-Fi audio engine.
///
/// # Safety
/// `path` must be null or a valid NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_supports_audio_path(path: *const c_char) -> bool {
    if path.is_null() {
        return false;
    }
    // SAFETY: Caller passes a valid NUL-terminated UTF-8 C string.
    let Ok(s) = unsafe { CStr::from_ptr(path) }.to_str() else {
        return false;
    };
    RustAudioEngine::supports_path(s)
}

#[unsafe(no_mangle)]
pub extern "C" fn saker_core_audio_create() -> *mut RustAudioEngine {
    Box::into_raw(Box::new(RustAudioEngine::new()))
}

/// Destroys a `RustAudioEngine` handle allocated by `saker_core_audio_create`.
///
/// # Safety
/// `engine` must be either null or a live pointer returned by `saker_core_audio_create` and not freed twice.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_destroy(engine: *mut RustAudioEngine) {
    if !engine.is_null() {
        // SAFETY: Valid owned pointer from `Box::into_raw`.
        unsafe {
            drop(Box::from_raw(engine));
        }
    }
}

/// Loads an audio file into the Pure-Rust NEON + `CoreAudio` engine.
///
/// # Safety
/// `engine` must be a valid pointer from `saker_core_audio_create`; `path` must be a valid C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_load(
    engine: *mut RustAudioEngine,
    path: *const c_char,
    start_secs: f64,
) {
    if engine.is_null() || path.is_null() {
        return;
    }
    // SAFETY: Caller guarantees valid pointers.
    let (eng, Ok(p)) = (
        unsafe { &*engine },
        unsafe { CStr::from_ptr(path) }.to_str(),
    ) else {
        return;
    };
    eng.load(p.to_string(), start_secs);
}

/// Stops playback in `engine`.
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_stop(engine: *mut RustAudioEngine) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.stop();
    }
}

/// Sets pause state in `engine`.
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_set_paused(engine: *mut RustAudioEngine, paused: bool) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.set_paused(paused);
    }
}

/// Seeks to `secs` in `engine`.
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_seek(engine: *mut RustAudioEngine, secs: f64) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.seek(secs);
    }
}

/// Sets volume (`0..=150`) in `engine`.
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_set_volume(engine: *mut RustAudioEngine, volume: f32) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.set_volume(volume);
    }
}

/// Sets mute state in `engine`.
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_set_muted(engine: *mut RustAudioEngine, muted: bool) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.set_muted(muted);
    }
}

/// Sets playback speed (`0.25..=4.0`) in `engine`.
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_set_speed(engine: *mut RustAudioEngine, speed: f32) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.set_speed(speed);
    }
}

/// Selects 64-bit 10-band PEQ preset (`0=Off, 1=Harman Reference, 2=Warm Bass, 3=Vocal Clarity`).
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_set_peq_preset(
    engine: *mut RustAudioEngine,
    preset_id: u8,
) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.set_peq_preset(preset_id);
    }
}

/// Enables/disables Bauer Stereophonic-to-Binaural Crossfeed in `engine`.
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_set_crossfeed(
    engine: *mut RustAudioEngine,
    enabled: bool,
) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.set_crossfeed(enabled);
    }
}

/// Writes the latest atomic playback & synced-lyrics snapshot into `out`.
///
/// # Safety
/// `engine` and `out` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_get_snapshot(
    engine: *mut RustAudioEngine,
    out: *mut SakerCoreAudioSnapshot,
) -> bool {
    if engine.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: Caller guarantees valid pointers.
    let snap = unsafe { &*engine }.snapshot();
    let mut c_snap = SakerCoreAudioSnapshot {
        active: snap.active,
        paused: snap.paused,
        eof: snap.eof,
        position: snap.position,
        duration: snap.duration,
        sample_rate: snap.sample_rate,
        channels: snap.channels,
        codec: [0; 32],
        lyric_line: [0; 256],
        lyric_translation: [0; 256],
    };
    copy_c_buf(&snap.codec, &mut c_snap.codec);
    copy_c_buf(&snap.lyric_line, &mut c_snap.lyric_line);
    copy_c_buf(&snap.lyric_translation, &mut c_snap.lyric_translation);
    // SAFETY: `out` is a valid writable pointer.
    unsafe {
        *out = c_snap;
    }
    true
}

/// Shared cinema-calibrated letterbox subtitle auto-fit (100% identical across Windows & macOS).
#[unsafe(no_mangle)]
pub extern "C" fn saker_core_compute_sub_autofit(
    win_w: f64,
    win_h: f64,
    vid_w: i32,
    vid_h: i32,
    is_bitmap_sub: bool,
) -> SakerCoreSubAutoFit {
    let win_ar = if win_h > 1.0 {
        win_w / win_h
    } else {
        16.0 / 9.0
    };
    let vid_ar = if vid_w > 0 && vid_h > 0 {
        f64::from(vid_w) / f64::from(vid_h)
    } else {
        16.0 / 9.0
    };
    let bar_frac = if vid_ar > win_ar + 0.05 {
        ((1.0 - win_ar / vid_ar) * 0.5).clamp(0.08, 0.22)
    } else {
        0.125
    };
    if is_bitmap_sub {
        let auto_scale = ((bar_frac * 0.68) / 0.135).clamp(0.50, 0.72);
        let rounded_scale = (auto_scale * 50.0).round() / 50.0;
        let auto_pos = (100.0 + bar_frac * 104.0).round().clamp(108.0, 120.0) as i32;
        SakerCoreSubAutoFit {
            scale: rounded_scale,
            pos: auto_pos,
            margin_y: 8,
        }
    } else {
        let auto_scale = ((bar_frac * 0.72) / 0.135).clamp(0.50, 0.85);
        let rounded_scale = (auto_scale * 50.0).round() / 50.0;
        SakerCoreSubAutoFit {
            scale: rounded_scale,
            pos: 100,
            margin_y: 8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ffi_sub_autofit_and_peq_presets() -> Result<(), &'static str> {
        let text = saker_core_compute_sub_autofit(1920.0, 1080.0, 3840, 1600, false);
        if !(0.60..=0.74).contains(&text.scale) || text.pos != 100 || text.margin_y != 8 {
            return Err("text subtitle auto-fit out of expected letterbox bounds");
        }
        let pgs = saker_core_compute_sub_autofit(1920.0, 1080.0, 3840, 2160, true);
        if !(0.58..=0.68).contains(&pgs.scale) || !(111..=115).contains(&pgs.pos) {
            return Err("Blu-ray PGS subtitle auto-fit failed to shift into black bar");
        }
        let harman = rust_audio_engine::build_peq_preset(1);
        if !harman.enabled {
            return Err("Harman Reference PEQ preset should be enabled");
        }
        Ok(())
    }
}
