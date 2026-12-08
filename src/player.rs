use crate::mpv_ffi::*;
use crate::video_host::ProcessMetricsSampler;
use parking_lot::Mutex;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

#[derive(Clone, Debug)]
pub struct PlaybackSnapshot {
    pub has_media: bool,
    pub is_paused: bool,
    pub is_muted: bool,
    pub position: f64,
    pub duration: f64,
    pub volume: f64,
    pub speed: f64,
    pub video_width: u32,
    pub video_height: u32,
    pub title: String,
    pub file_path: String,
    pub current_vo: String,
    pub hwdec_current: String,
    pub video_codec: String,
    pub audio_codec: String,
    pub pixel_format: String,
    pub color_primaries: String,
    pub color_gamma: String,
    pub fps: f64,
    pub dropped_frames: i64,
    pub video_bitrate_kbps: f64,
    pub cache_ahead_secs: f64,
    pub av_sync: f64,
    pub cpu_percent: f32,
    pub ram_mb: f32,
    pub hq_mode: bool,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            has_media: false,
            is_paused: true,
            is_muted: false,
            position: 0.0,
            duration: 0.0,
            volume: 100.0,
            speed: 1.0,
            video_width: 0,
            video_height: 0,
            title: String::new(),
            file_path: String::new(),
            current_vo: "gpu-next".into(),
            hwdec_current: String::new(),
            video_codec: String::new(),
            audio_codec: String::new(),
            pixel_format: String::new(),
            color_primaries: String::new(),
            color_gamma: String::new(),
            fps: 0.0,
            dropped_frames: 0,
            video_bitrate_kbps: 0.0,
            cache_ahead_secs: 0.0,
            av_sync: 0.0,
            cpu_percent: 0.0,
            ram_mb: 0.0,
            hq_mode: false,
        }
    }
}

impl PlaybackSnapshot {
    pub fn is_hdr(&self) -> bool {
        let g = self.color_gamma.to_ascii_lowercase();
        let p = self.color_primaries.to_ascii_lowercase();
        g.contains("pq") || g.contains("hlg") || p.contains("2020")
    }

    pub fn is_zero_copy(&self) -> bool {
        let h = self.hwdec_current.to_ascii_lowercase();
        !h.is_empty() && !h.contains("copy") && h != "no"
    }
}

struct SendPtr(*mut c_void);
unsafe impl Send for SendPtr {}
unsafe impl Sync for SendPtr {}

/// Zero-copy `libmpv` engine running native `vo=gpu-next` + `hwdec=d3d11va` straight into a native HWND.
/// Zero CPU frame copies, zero per-frame heap allocations, native HDR10 & libplacebo tone-mapping.
pub struct MpvEngine {
    lib: Arc<MpvLib>,
    handle: SendPtr,
    shutdown: Arc<AtomicBool>,
    snapshot: Arc<Mutex<PlaybackSnapshot>>,
    metrics: Mutex<ProcessMetricsSampler>,
    event_thread: Option<JoinHandle<()>>,
}

impl MpvEngine {
    pub fn new(wid: i64) -> Result<Self, String> {
        let lib = Arc::new(MpvLib::load()?);

        let handle = unsafe { (lib.mpv_create)() };
        if handle.is_null() {
            return Err("mpv_create() returned null".into());
        }

        unsafe {
            // Bind directly to the native zero-copy backdrop window
            lib.set_option_i64(handle, "wid", wid);

            // Extreme-Performance Zero-Copy GPU Pipeline:
            // vo=gpu-next (libplacebo) + D3D11 Flip Model (enables Windows MPO direct scanout)
            // + d3d11va zero-copy hardware decoding + native HDR10 passthrough
            lib.set_option(handle, "vo", "gpu-next");
            lib.set_option(handle, "gpu-api", "d3d11");
            lib.set_option(handle, "d3d11-flip", "yes");
            lib.set_option(handle, "hwdec", "d3d11va,auto-safe");
            lib.set_option(handle, "hwdec-extra-frames", "4");
            lib.set_option(handle, "d3d11-output-csp", "auto");
            lib.set_option(handle, "target-colorspace-hint", "yes");

            // Lean default scaling (toggleable to Cinema HQ at runtime with 'Q')
            lib.set_option(handle, "profile", "fast");
            lib.set_option(handle, "scale", "spline36");
            lib.set_option(handle, "dscale", "mitchell");
            lib.set_option(handle, "deband", "no");

            // Aggressive RAM & thread-count pruning (no 150MiB cache bloat or 24+ idle SW decode threads)
            lib.set_option(handle, "vd-lavc-threads", "4");
            lib.set_option(handle, "vd-lavc-dr", "yes");
            lib.set_option(handle, "demuxer-max-bytes", "48MiB");
            lib.set_option(handle, "demuxer-max-back-bytes", "16MiB");
            lib.set_option(handle, "demuxer-readahead-secs", "8");

            // Strip built-in Lua/OSC/stats/ytdl overhead for instant cold startup (< 100ms)
            lib.set_option(handle, "load-scripts", "no");
            lib.set_option(handle, "load-stats-overlay", "no");
            lib.set_option(handle, "load-console", "no");
            lib.set_option(handle, "ytdl", "no");

            // Respect power-user mpv.conf / input.conf if present
            lib.set_option(handle, "config", "yes");

            // Clean player UX defaults
            lib.set_option(handle, "keep-open", "yes");
            lib.set_option(handle, "osc", "no");
            lib.set_option(handle, "osd-level", "0");
            lib.set_option(handle, "input-default-bindings", "no");
            lib.set_option(handle, "input-vo-keyboard", "no");
            lib.set_option(handle, "hr-seek", "yes");
            lib.set_option(handle, "audio-pitch-correction", "yes");
            lib.set_option(handle, "sub-auto", "fuzzy");
            lib.set_option(handle, "slang", "zh,zh-CN,chi,zho,chs,sc,en");
            lib.set_option(handle, "alang", "zh,zh-CN,chi,zho,jpn,ja,en");
            lib.set_option(handle, "volume-max", "150");

            let err = (lib.mpv_initialize)(handle);
            if err < 0 {
                let msg = lib.error_string(err);
                (lib.mpv_terminate_destroy)(handle);
                return Err(format!("mpv_initialize(gpu-next) failed: {msg}"));
            }

            // Core playback properties
            lib.observe(handle, 1, "pause", MPV_FORMAT_FLAG);
            lib.observe(handle, 2, "time-pos", MPV_FORMAT_DOUBLE);
            lib.observe(handle, 3, "duration", MPV_FORMAT_DOUBLE);
            lib.observe(handle, 4, "volume", MPV_FORMAT_DOUBLE);
            lib.observe(handle, 5, "mute", MPV_FORMAT_FLAG);
            lib.observe(handle, 6, "speed", MPV_FORMAT_DOUBLE);
            lib.observe(handle, 7, "media-title", MPV_FORMAT_STRING);
            lib.observe(handle, 8, "video-params/w", MPV_FORMAT_INT64);
            lib.observe(handle, 9, "video-params/h", MPV_FORMAT_INT64);
            lib.observe(handle, 10, "hwdec-current", MPV_FORMAT_STRING);
            lib.observe(handle, 11, "current-vo", MPV_FORMAT_STRING);
            lib.observe(handle, 12, "video-params/primaries", MPV_FORMAT_STRING);
            lib.observe(handle, 13, "video-params/gamma", MPV_FORMAT_STRING);
            lib.observe(handle, 14, "video-params/pixelformat", MPV_FORMAT_STRING);
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let snapshot = Arc::new(Mutex::new(PlaybackSnapshot::default()));

        let ev_lib = lib.clone();
        let ev_handle = SendPtr(handle);
        let ev_shutdown = shutdown.clone();
        let ev_snapshot = snapshot.clone();
        let event_thread = thread::Builder::new()
            .name("velo-mpv-events".into())
            .spawn(move || {
                let ev_handle = ev_handle;
                let raw_handle = ev_handle.0;
                while !ev_shutdown.load(Ordering::Relaxed) {
                    let ev_ptr = unsafe { (ev_lib.mpv_wait_event)(raw_handle, 0.1) };
                    if ev_ptr.is_null() {
                        continue;
                    }
                    let ev = unsafe { &*ev_ptr };
                    match ev.event_id {
                        MPV_EVENT_SHUTDOWN => break,
                        MPV_EVENT_FILE_LOADED => {
                            let mut s = ev_snapshot.lock();
                            s.has_media = true;
                        }
                        MPV_EVENT_PROPERTY_CHANGE => {
                            if ev.data.is_null() {
                                continue;
                            }
                            let prop = unsafe { &*(ev.data as *const MpvEventProperty) };
                            if prop.name.is_null() || prop.data.is_null() {
                                continue;
                            }
                            let name = unsafe { CStr::from_ptr(prop.name).to_string_lossy() };
                            let mut s = ev_snapshot.lock();
                            match (name.as_ref(), prop.format) {
                                ("pause", MPV_FORMAT_FLAG) => {
                                    s.is_paused = unsafe { *(prop.data as *const c_int) } != 0;
                                }
                                ("time-pos", MPV_FORMAT_DOUBLE) => {
                                    s.position = unsafe { *(prop.data as *const f64) };
                                }
                                ("duration", MPV_FORMAT_DOUBLE) => {
                                    s.duration = unsafe { *(prop.data as *const f64) };
                                }
                                ("volume", MPV_FORMAT_DOUBLE) => {
                                    s.volume = unsafe { *(prop.data as *const f64) };
                                }
                                ("mute", MPV_FORMAT_FLAG) => {
                                    s.is_muted = unsafe { *(prop.data as *const c_int) } != 0;
                                }
                                ("speed", MPV_FORMAT_DOUBLE) => {
                                    s.speed = unsafe { *(prop.data as *const f64) };
                                }
                                ("media-title", MPV_FORMAT_STRING) => {
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        s.title = v;
                                    }
                                }
                                ("video-params/w", MPV_FORMAT_INT64) => {
                                    s.video_width = unsafe { *(prop.data as *const i64) }.max(0) as u32;
                                }
                                ("video-params/h", MPV_FORMAT_INT64) => {
                                    s.video_height = unsafe { *(prop.data as *const i64) }.max(0) as u32;
                                }
                                ("hwdec-current", MPV_FORMAT_STRING) => {
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        s.hwdec_current = v;
                                    }
                                }
                                ("current-vo", MPV_FORMAT_STRING) => {
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        s.current_vo = v;
                                    }
                                }
                                ("video-params/primaries", MPV_FORMAT_STRING) => {
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        s.color_primaries = v;
                                    }
                                }
                                ("video-params/gamma", MPV_FORMAT_STRING) => {
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        s.color_gamma = v;
                                    }
                                }
                                ("video-params/pixelformat", MPV_FORMAT_STRING) => {
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        s.pixel_format = v;
                                    }
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn event thread: {e}"))?;

        Ok(Self {
            lib,
            handle: SendPtr(handle),
            shutdown,
            snapshot,
            metrics: Mutex::new(ProcessMetricsSampler::new()),
            event_thread: Some(event_thread),
        })
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        self.snapshot.lock().clone()
    }

    /// Polls detailed telemetry (only called when Stats for Nerds is open, ~2Hz) + live CPU/RAM.
    pub fn refresh_detailed_stats(&self) -> PlaybackSnapshot {
        let (cpu, ram) = self.metrics.lock().sample();
        let h = self.handle.0;
        let video_codec = unsafe { self.lib.get_prop_string(h, "video-codec") }.unwrap_or_default();
        let audio_codec = unsafe { self.lib.get_prop_string(h, "audio-codec-name") }.unwrap_or_default();
        let fps = unsafe { self.lib.get_prop_double(h, "estimated-vf-fps") }
            .or_else(|| unsafe { self.lib.get_prop_double(h, "container-fps") })
            .unwrap_or(0.0);
        let dropped = unsafe { self.lib.get_prop_i64(h, "frame-drop-count") }.unwrap_or(0);
        let bitrate_bps = unsafe { self.lib.get_prop_double(h, "video-bitrate") }.unwrap_or(0.0);
        let cache_ahead = unsafe { self.lib.get_prop_double(h, "demuxer-cache-duration") }.unwrap_or(0.0);
        let av_sync = unsafe { self.lib.get_prop_double(h, "avsync") }.unwrap_or(0.0);

        let mut s = self.snapshot.lock();
        s.video_codec = video_codec;
        s.audio_codec = audio_codec;
        s.fps = fps;
        s.dropped_frames = dropped;
        s.video_bitrate_kbps = bitrate_bps / 1000.0;
        s.cache_ahead_secs = cache_ahead;
        s.av_sync = av_sync;
        s.cpu_percent = cpu;
        s.ram_mb = ram;
        s.clone()
    }

    pub fn load_file(&self, path: &str) {
        {
            let mut s = self.snapshot.lock();
            s.has_media = true;
            s.is_paused = false;
            s.file_path = path.to_string();
            s.title = Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string());
        }
        let is_http = path.starts_with("http://") || path.starts_with("https://");
        unsafe {
            self.lib.set_prop_string(self.handle.0, "ytdl", if is_http { "yes" } else { "no" });
            self.lib.command(self.handle.0, &["loadfile", path, "replace"]);
            self.lib.set_prop_flag(self.handle.0, "pause", false);
        }
    }

    pub fn toggle_hq_mode(&self) -> bool {
        let next = {
            let mut s = self.snapshot.lock();
            s.hq_mode = !s.hq_mode;
            s.hq_mode
        };
        unsafe {
            if next {
                self.lib.set_prop_string(self.handle.0, "scale", "ewa_lanczossharp");
                self.lib.set_prop_string(self.handle.0, "dscale", "mitchell");
                self.lib.set_prop_string(self.handle.0, "deband", "yes");
            } else {
                self.lib.set_prop_string(self.handle.0, "scale", "spline36");
                self.lib.set_prop_string(self.handle.0, "dscale", "mitchell");
                self.lib.set_prop_string(self.handle.0, "deband", "no");
            }
        }
        next
    }

    pub fn add_subtitle(&self, path: &str) {
        unsafe {
            self.lib.command(self.handle.0, &["sub-add", path, "select"]);
        }
    }

    pub fn toggle_pause(&self) {
        let paused = self.snapshot.lock().is_paused;
        unsafe { self.lib.set_prop_flag(self.handle.0, "pause", !paused) };
    }

    pub fn seek_relative(&self, seconds: f64) {
        let val = format!("{seconds:.2}");
        unsafe {
            self.lib.command(self.handle.0, &["seek", &val, "relative"]);
        }
    }

    pub fn seek_absolute(&self, seconds: f64) {
        let val = format!("{:.3}", seconds.max(0.0));
        unsafe {
            self.lib.command(self.handle.0, &["seek", &val, "absolute", "exact"]);
        }
    }

    pub fn set_volume(&self, volume: f64) {
        let clamped = volume.clamp(0.0, 150.0);
        unsafe { self.lib.set_prop_double(self.handle.0, "volume", clamped) };
    }

    pub fn adjust_volume(&self, delta: f64) {
        let cur = self.snapshot.lock().volume;
        self.set_volume(cur + delta);
    }

    pub fn toggle_mute(&self) {
        let muted = self.snapshot.lock().is_muted;
        unsafe { self.lib.set_prop_flag(self.handle.0, "mute", !muted) };
    }

    pub fn set_speed(&self, speed: f64) {
        let clamped = speed.clamp(0.25, 4.0);
        unsafe { self.lib.set_prop_double(self.handle.0, "speed", clamped) };
    }

    pub fn cycle_audio(&self) -> String {
        unsafe { self.lib.command(self.handle.0, &["cycle", "audio"]) };
        unsafe { self.lib.get_prop_string(self.handle.0, "aid") }
            .map(|id| format!("Audio Track #{id}"))
            .unwrap_or_else(|| "Audio Cycled".into())
    }

    pub fn cycle_subtitle(&self) -> String {
        unsafe { self.lib.command(self.handle.0, &["cycle", "sub"]) };
        unsafe { self.lib.get_prop_string(self.handle.0, "sid") }
            .map(|id| {
                if id == "no" {
                    "Subtitles Off".into()
                } else {
                    format!("Subtitle #{id}")
                }
            })
            .unwrap_or_else(|| "Subtitle Cycled".into())
    }

    pub fn step_frame(&self, forward: bool) {
        let cmd = if forward { "frame-step" } else { "frame-back-step" };
        unsafe { self.lib.command(self.handle.0, &[cmd]) };
    }

    pub fn screenshot(&self) -> String {
        let dir = std::env::var("USERPROFILE")
            .map(|u| format!("{u}\\Pictures\\VeloMPV"))
            .unwrap_or_else(|_| ".".into());
        let _ = std::fs::create_dir_all(&dir);
        unsafe {
            self.lib.set_prop_string(self.handle.0, "screenshot-directory", &dir);
            self.lib.command(self.handle.0, &["screenshot", "subtitles"]);
        }
        format!("Screenshot saved to {dir}")
    }
}

impl Drop for MpvEngine {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        unsafe { (self.lib.mpv_wakeup)(self.handle.0) };
        if let Some(t) = self.event_thread.take() {
            let _ = t.join();
        }
        unsafe { (self.lib.mpv_terminate_destroy)(self.handle.0) };
    }
}

unsafe fn read_cstr_prop(data: *mut c_void) -> Option<String> {
    let str_ptr = unsafe { *(data as *const *const c_char) };
    if str_ptr.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(str_ptr).to_string_lossy().into_owned() })
}
