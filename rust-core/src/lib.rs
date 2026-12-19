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

use crate::audio_dsp::{PEQ_BANDS, VIS_BANDS};
use crate::cue_sheet::parse_cue_file;
use crate::rust_audio_engine::RustAudioEngine;
use std::ffi::{CStr, c_char};
use std::path::Path;

pub const MAX_FFI_CUE_TRACKS: usize = 64;
pub const MAX_FFI_AUDIO_PATH: usize = 4096;

#[repr(C)]
#[allow(clippy::struct_excessive_bools)]
pub struct SakerCoreAudioSnapshot {
    pub active: bool,
    pub paused: bool,
    pub eof: bool,
    pub position: f64,
    pub duration: f64,
    pub sample_rate: u32,
    pub device_rate: u32,
    pub channels: u32,
    pub bits_per_sample: u32,
    pub underruns: u64,
    pub exclusive_active: bool,
    pub bit_exact: bool,
    pub backend_auhal: bool,
    pub track_generation: u64,
    pub codec: [u8; 32],
    pub current_path: [u8; 512],
    pub track_title: [u8; 256],
    pub track_artist: [u8; 256],
    pub track_album: [u8; 256],
    pub lyric_line: [u8; 256],
    pub lyric_translation: [u8; 256],
}

#[repr(C)]
pub struct SakerCorePeqState {
    pub enabled: bool,
    pub preamp_db: f32,
    pub band_freqs: [f32; PEQ_BANDS],
    pub band_gains: [f32; PEQ_BANDS],
    pub preset_name: [u8; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SakerCoreCueTrack {
    pub number: u32,
    pub start_secs: f64,
    pub title: [u8; 128],
    pub performer: [u8; 128],
}

#[repr(C)]
pub struct SakerCoreCueSheet {
    pub album_title: [u8; 128],
    pub album_performer: [u8; 128],
    pub audio_path: [u8; MAX_FFI_AUDIO_PATH],
    pub track_count: u32,
    pub tracks: [SakerCoreCueTrack; MAX_FFI_CUE_TRACKS],
}

#[repr(C)]
pub struct SakerCoreVisualizerSnapshot {
    pub bands: [f32; VIS_BANDS],
    pub vu_left: f32,
    pub vu_right: f32,
}

#[repr(C)]
pub struct SakerCoreLyricLine {
    pub time_secs: f64,
    pub text: [u8; 256],
    pub translation: [u8; 256],
}

#[repr(C)]
pub struct SakerCoreSubAutoFit {
    pub scale: f64,
    pub pos: i32,
    pub margin_y: i32,
}

/// Copies `src` into NUL-terminated UTF-8 buffer `dst`, returning `true` if `src` fit completely
/// without truncation.
fn copy_c_buf(src: &str, dst: &mut [u8]) -> bool {
    dst.fill(0);
    let max_copy = dst.len().saturating_sub(1);
    let bytes = src.as_bytes();
    let mut len = bytes.len().min(max_copy);
    // Avoid splitting a multi-byte UTF-8 character
    while len > 0 && !src.is_char_boundary(len) {
        len -= 1;
    }
    dst[..len].copy_from_slice(&bytes[..len]);
    bytes.len() <= max_copy
}

#[unsafe(no_mangle)]
pub extern "C" fn saker_core_version() -> *const c_char {
    c"Saker Pure-Rust ARM64 NEON Core 1.5.1".as_ptr()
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

/// Pre-queues the next track for true 0ms gapless handoff when the active track hits EOF.
///
/// # Safety
/// `engine` must be a valid pointer; `path` must be a valid NUL-terminated UTF-8 C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_queue_next(
    engine: *mut RustAudioEngine,
    path: *const c_char,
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
    eng.queue_next(p.to_string());
}

/// Clears any pre-queued gapless next track in `engine`.
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_clear_next(engine: *mut RustAudioEngine) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.clear_next();
    }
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

/// Updates a single band (`0..10`) of the 64-bit 10-band PEQ (`gain_db` in `-12.0..=12.0`).
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_set_peq_band(
    engine: *mut RustAudioEngine,
    band_idx: u32,
    gain_db: f32,
) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.set_peq_band(band_idx as usize, gain_db);
    }
}

/// Imports an `AutoEQ` / `EqualizerAPO` `.txt` headphone correction file into the 64-bit PEQ.
///
/// # Safety
/// `engine` and `path` must be valid pointers; if `out_name` is non-null it must have `out_name_cap` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_load_autoeq_file(
    engine: *mut RustAudioEngine,
    path: *const c_char,
    out_name: *mut u8,
    out_name_cap: usize,
) -> bool {
    if engine.is_null() || path.is_null() {
        return false;
    }
    // SAFETY: Caller guarantees valid pointers.
    let (eng, Ok(p)) = (
        unsafe { &*engine },
        unsafe { CStr::from_ptr(path) }.to_str(),
    ) else {
        return false;
    };
    let Ok(name) = eng.load_autoeq_file(p) else {
        return false;
    };
    if !out_name.is_null() && out_name_cap > 0 {
        // SAFETY: Caller provides writable buffer of `out_name_cap` bytes.
        let slice = unsafe { std::slice::from_raw_parts_mut(out_name, out_name_cap) };
        let _ = copy_c_buf(&name, slice);
    }
    true
}

/// Exports the active 10-band PEQ frequencies, gains, preamp, and preset name into `out`.
///
/// # Safety
/// `engine` and `out` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_get_peq_state(
    engine: *mut RustAudioEngine,
    out: *mut SakerCorePeqState,
) -> bool {
    if engine.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: Caller guarantees valid engine pointer.
    let cfg = unsafe { &*engine }.peq_config();
    let mut freqs = [0.0_f32; PEQ_BANDS];
    let mut gains = [0.0_f32; PEQ_BANDS];
    for (i, b) in cfg.bands.iter().enumerate() {
        freqs[i] = b.freq_hz;
        gains[i] = b.gain_db;
    }
    let mut state = SakerCorePeqState {
        enabled: cfg.enabled,
        preamp_db: cfg.preamp_db,
        band_freqs: freqs,
        band_gains: gains,
        preset_name: [0; 64],
    };
    let _ = copy_c_buf(&cfg.preset_name, &mut state.preset_name);
    // SAFETY: `out` is a valid writable pointer.
    unsafe {
        *out = state;
    }
    true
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

/// Enables/disables USB DAC Exclusive / Auto Sample-Rate Hardware Lock (`CoreAudio` HAL).
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_set_exclusive(
    engine: *mut RustAudioEngine,
    enabled: bool,
) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.set_exclusive(enabled);
    }
}

/// Sets `ReplayGain` mode (`0 = Off (Bit-Exact)`, `1 = Track`, `2 = Album`).
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_set_replaygain_mode(
    engine: *mut RustAudioEngine,
    mode: u8,
) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.set_replaygain_mode(mode);
    }
}

/// Gets active `ReplayGain` mode (`0 = Off`, `1 = Track`, `2 = Album`).
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_get_replaygain_mode(engine: *mut RustAudioEngine) -> u8 {
    if engine.is_null() {
        return 0;
    }
    // SAFETY: Valid engine pointer.
    unsafe { &*engine }.replaygain_mode()
}

/// Enables/disables the zero-allocation 24-band FFT spectrum & stereo VU visualizer (`0% CPU` when off).
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_set_visualizer_enabled(
    engine: *mut RustAudioEngine,
    enabled: bool,
) {
    if !engine.is_null() {
        // SAFETY: Valid engine pointer.
        unsafe { &*engine }.set_visualizer_enabled(enabled);
    }
}

/// Reads the latest 24-band FFT spectrum and stereo VU meter levels into `out`.
///
/// # Safety
/// `engine` and `out` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_get_visualizer(
    engine: *mut RustAudioEngine,
    out: *mut SakerCoreVisualizerSnapshot,
) -> bool {
    if engine.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: Caller guarantees valid pointers.
    let (bands, vu_left, vu_right) = unsafe { &*engine }.visualizer_snapshot();
    // SAFETY: `out` is a valid writable pointer.
    unsafe {
        *out = SakerCoreVisualizerSnapshot {
            bands,
            vu_left,
            vu_right,
        };
    }
    true
}

/// Parses a Red Book `.cue` sheet (UTF-8 / BOM / GBK / Big5 / Shift-JIS) and resolves its companion lossless audio image.
///
/// # Safety
/// `path` must be a valid NUL-terminated C string; `out` must be a valid writable pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_parse_cue_file(
    path: *const c_char,
    out: *mut SakerCoreCueSheet,
) -> bool {
    if path.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: Caller passes valid C string pointer.
    let Ok(p_str) = unsafe { CStr::from_ptr(path) }.to_str() else {
        return false;
    };
    let Ok(sheet) = parse_cue_file(Path::new(p_str)) else {
        return false;
    };

    // Zero-initialize caller's struct directly in place to avoid large stack array allocation.
    // SAFETY: `out` is a valid, properly aligned writable pointer to `SakerCoreCueSheet`.
    let dst_sheet = unsafe {
        std::ptr::write_bytes(out, 0, 1);
        &mut *out
    };
    let _ = copy_c_buf(&sheet.album_title, &mut dst_sheet.album_title);
    let _ = copy_c_buf(&sheet.album_performer, &mut dst_sheet.album_performer);
    let audio_str = sheet.audio_path.to_string_lossy();
    if !copy_c_buf(&audio_str, &mut dst_sheet.audio_path) {
        // Never allow a truncated audio file path to be returned silently
        return false;
    }

    let count = sheet.tracks.len().min(MAX_FFI_CUE_TRACKS);
    dst_sheet.track_count = count as u32;
    for (dst, src) in dst_sheet
        .tracks
        .iter_mut()
        .zip(sheet.tracks.iter())
        .take(count)
    {
        dst.number = src.number;
        dst.start_secs = src.start_secs;
        let _ = copy_c_buf(&src.title, &mut dst.title);
        let _ = copy_c_buf(&src.performer, &mut dst.performer);
    }
    true
}

/// Writes the latest atomic playback, hardware rate & synced-lyrics snapshot into `out`.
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
        device_rate: snap.device_rate,
        channels: snap.channels,
        bits_per_sample: snap.bits_per_sample,
        underruns: snap.underruns,
        exclusive_active: snap.exclusive_active,
        bit_exact: snap.bit_exact,
        backend_auhal: snap.backend_auhal,
        track_generation: snap.track_generation,
        codec: [0; 32],
        current_path: [0; 512],
        track_title: [0; 256],
        track_artist: [0; 256],
        track_album: [0; 256],
        lyric_line: [0; 256],
        lyric_translation: [0; 256],
    };
    let _ = copy_c_buf(&snap.codec, &mut c_snap.codec);
    let _ = copy_c_buf(&snap.current_path, &mut c_snap.current_path);
    let _ = copy_c_buf(&snap.track_title, &mut c_snap.track_title);
    let _ = copy_c_buf(&snap.track_artist, &mut c_snap.track_artist);
    let _ = copy_c_buf(&snap.track_album, &mut c_snap.track_album);
    let _ = copy_c_buf(&snap.lyric_line, &mut c_snap.lyric_line);
    let _ = copy_c_buf(&snap.lyric_translation, &mut c_snap.lyric_translation);
    // SAFETY: `out` is a valid writable pointer.
    unsafe {
        *out = c_snap;
    }
    true
}

/// Returns the total number of parsed synced lyric lines for the currently loaded track.
///
/// # Safety
/// `engine` must be null or a valid pointer from `saker_core_audio_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_get_lyrics_count(engine: *mut RustAudioEngine) -> u32 {
    if engine.is_null() {
        return 0;
    }
    // SAFETY: Valid engine pointer.
    unsafe { &*engine }.lyrics_count().min(4096) as u32
}

/// Reads the synced lyric line at `index` into `out`.
///
/// # Safety
/// `engine` and `out` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn saker_core_audio_get_lyric_line(
    engine: *mut RustAudioEngine,
    index: u32,
    out: *mut SakerCoreLyricLine,
) -> bool {
    if engine.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: Caller guarantees valid pointers.
    let Some((ts, text, trans)) = unsafe { &*engine }.lyric_line(index as usize) else {
        return false;
    };
    let mut line = SakerCoreLyricLine {
        time_secs: ts,
        text: [0; 256],
        translation: [0; 256],
    };
    let _ = copy_c_buf(&text, &mut line.text);
    let _ = copy_c_buf(&trans, &mut line.translation);
    // SAFETY: `out` is a valid writable pointer.
    unsafe {
        *out = line;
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

    #[test]
    fn test_custom_peq_band_and_autoeq_roundtrip() -> Result<(), &'static str> {
        let eng = RustAudioEngine::new();
        eng.set_peq_band(0, 4.5);
        let cfg = eng.peq_config();
        if !cfg.enabled || (cfg.bands[0].gain_db - 4.5).abs() > 0.01 || cfg.preamp_db > -4.0 {
            return Err("custom PEQ band update failed to adjust gain and headroom preamp");
        }

        let tmp = std::env::temp_dir().join("saker_test_hd650_autoeq.txt");
        let sample = "Preamp: -5.4 dB\nFilter 1: ON LSC Fc 105 Hz Gain 5.2 dB Q 0.71\nFilter 2: ON PK Fc 3200 Hz Gain -2.1 dB Q 1.80\n";
        std::fs::write(&tmp, sample).map_err(|_| "failed to write temp AutoEQ file")?;
        let loaded_name = eng
            .load_autoeq_file(&tmp.to_string_lossy())
            .map_err(|_| "AutoEQ file load failed")?;
        let _ = std::fs::remove_file(&tmp);

        let cfg2 = eng.peq_config();
        if !cfg2.enabled
            || loaded_name != "saker_test_hd650_autoeq"
            || (cfg2.preamp_db + 5.4).abs() > 0.01
            || (cfg2.bands[0].freq_hz - 105.0).abs() > 0.1
        {
            return Err("AutoEQ loaded PEQ state mismatch");
        }
        Ok(())
    }
}
