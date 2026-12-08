use crate::mpv_ffi::{
    MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_PROPERTY_CHANGE, MPV_EVENT_SHUTDOWN,
    MPV_FORMAT_DOUBLE, MPV_FORMAT_FLAG, MPV_FORMAT_INT64, MPV_FORMAT_STRING, MpvEventProperty,
    MpvLib,
};
use crate::storage::SakerConfig;
use crate::video_host::{MmcssGuard, ProcessMetricsSampler, WakeSignal, set_display_keep_awake};
use async_channel::Sender;
use parking_lot::Mutex;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};

const VIDEO_EXTS: &[&str] = &[
    "mp4", "mkv", "avi", "mov", "webm", "flv", "wmv", "m4v", "ts", "m2ts", "mpg", "mpeg", "3gp",
];

#[derive(Clone, Debug)]
pub struct MediaTrack {
    pub id: i64,
    pub kind: String, // "audio" or "sub"
    pub label: String,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub struct ChapterItem {
    pub index: usize,
    pub title: String,
    pub time_secs: f64,
}

/// Lock-free hot playback state updated directly from the `libmpv` event thread with ZERO Mutex
/// contention and ZERO heap allocations per frame.
pub struct HotPlaybackState {
    pub has_media: AtomicBool,
    pub is_paused: AtomicBool,
    pub is_muted: AtomicBool,
    pub position_bits: AtomicU64,
    pub duration_bits: AtomicU64,
    pub volume_bits: AtomicU64,
    pub speed_bits: AtomicU64,
    pub video_width: AtomicU32,
    pub video_height: AtomicU32,
    pub current_chapter: AtomicI64,
    pub hq_mode: AtomicBool,
    pub audio_exclusive: AtomicBool,
    pub display_resample: AtomicBool,
}

impl HotPlaybackState {
    fn new(cfg: &SakerConfig) -> Self {
        Self {
            has_media: AtomicBool::new(false),
            is_paused: AtomicBool::new(true),
            is_muted: AtomicBool::new(false),
            position_bits: AtomicU64::new(0.0f64.to_bits()),
            duration_bits: AtomicU64::new(0.0f64.to_bits()),
            volume_bits: AtomicU64::new(100.0f64.to_bits()),
            speed_bits: AtomicU64::new(1.0f64.to_bits()),
            video_width: AtomicU32::new(0),
            video_height: AtomicU32::new(0),
            current_chapter: AtomicI64::new(-1),
            hq_mode: AtomicBool::new(cfg.hq_mode),
            audio_exclusive: AtomicBool::new(cfg.audio_exclusive),
            display_resample: AtomicBool::new(cfg.display_resample),
        }
    }

    #[inline]
    #[must_use]
    pub fn position(&self) -> f64 {
        f64::from_bits(self.position_bits.load(Ordering::Relaxed))
    }
    #[inline]
    #[must_use]
    pub fn duration(&self) -> f64 {
        f64::from_bits(self.duration_bits.load(Ordering::Relaxed))
    }
    #[inline]
    #[must_use]
    pub fn volume(&self) -> f64 {
        f64::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }
    #[inline]
    #[must_use]
    pub fn speed(&self) -> f64 {
        f64::from_bits(self.speed_bits.load(Ordering::Relaxed))
    }
}

#[derive(Clone, Debug, Default)]
struct ColdMediaMetadata {
    title: String,
    file_path: String,
    current_vo: String,
    hwdec_current: String,
    pixel_format: String,
    color_primaries: String,
    color_gamma: String,
}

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
    pub current_chapter: i64,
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
    pub display_fps: f64,
    pub dropped_frames: i64,
    pub video_bitrate_kbps: f64,
    pub read_speed_kbs: f64,
    pub cache_ahead_secs: f64,
    pub av_sync: f64,
    pub cpu_percent: f32,
    pub ram_mb: f32,
    pub hq_mode: bool,
    pub audio_exclusive: bool,
    pub display_resample: bool,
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
            current_chapter: -1,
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
            display_fps: 0.0,
            dropped_frames: 0,
            video_bitrate_kbps: 0.0,
            read_speed_kbs: 0.0,
            cache_ahead_secs: 0.0,
            av_sync: 0.0,
            cpu_percent: 0.0,
            ram_mb: 0.0,
            hq_mode: false,
            audio_exclusive: false,
            display_resample: true,
        }
    }
}

impl PlaybackSnapshot {
    #[must_use]
    pub fn is_hdr(&self) -> bool {
        let g = self.color_gamma.to_ascii_lowercase();
        let p = self.color_primaries.to_ascii_lowercase();
        g.contains("pq") || g.contains("hlg") || p.contains("2020")
    }

    #[must_use]
    pub fn is_zero_copy(&self) -> bool {
        let h = self.hwdec_current.to_ascii_lowercase();
        !h.is_empty() && !h.contains("copy") && h != "no"
    }
}

struct SendPtr(*mut c_void);
// SAFETY: `mpv_handle` is documented thread-safe for concurrent property/command calls.
unsafe impl Send for SendPtr {}
// SAFETY: Same as `Send`.
unsafe impl Sync for SendPtr {}

pub struct MpvEngine {
    lib: Arc<MpvLib>,
    handle: SendPtr,
    shutdown: Arc<AtomicBool>,
    pub hot: Arc<HotPlaybackState>,
    cold: Arc<Mutex<ColdMediaMetadata>>,
    pending_resume_secs: Arc<Mutex<Option<f64>>>,
    metrics: Mutex<ProcessMetricsSampler>,
    event_thread: Option<JoinHandle<()>>,
}

impl MpvEngine {
    pub fn new(wid: i64, wake_tx: Sender<WakeSignal>, cfg: &SakerConfig) -> Result<Self, String> {
        let lib = Arc::new(MpvLib::load()?);

        // SAFETY: `mpv_create` has no preconditions once `libmpv-2.dll` is loaded.
        let handle = unsafe { (lib.mpv_create)() };
        if handle.is_null() {
            return Err("mpv_create() returned null".into());
        }

        let shader_cache_dir = crate::storage::data_dir().join("shader-cache");
        let _ = std::fs::create_dir_all(&shader_cache_dir);
        let shader_cache_str = shader_cache_dir.to_string_lossy().into_owned();

        // SAFETY: `handle` is newly created and non-null; all options are configured prior to `mpv_initialize`.
        unsafe {
            lib.set_option_i64(handle, "wid", wid);

            // Extreme-Performance Zero-Copy GPU Pipeline
            lib.set_option(handle, "vo", "gpu-next");
            lib.set_option(handle, "gpu-api", "d3d11");
            lib.set_option(handle, "d3d11-flip", "yes");
            lib.set_option(handle, "hwdec", "d3d11va,auto-safe");
            lib.set_option(handle, "hwdec-extra-frames", "4");
            lib.set_option(handle, "d3d11-output-csp", "auto");
            lib.set_option(handle, "target-colorspace-hint", "yes");
            lib.set_option(handle, "gpu-shader-cache", "yes");
            lib.set_option(handle, "gpu-shader-cache-dir", &shader_cache_str);

            // Scaling & Deband according to user preference
            lib.set_option(handle, "profile", "fast");
            lib.set_option(
                handle,
                "scale",
                if cfg.hq_mode {
                    "ewa_lanczossharp"
                } else {
                    "spline36"
                },
            );
            lib.set_option(handle, "dscale", "mitchell");
            lib.set_option(handle, "deband", if cfg.hq_mode { "yes" } else { "no" });

            // Aggressive RAM & thread-count pruning
            lib.set_option(handle, "vd-lavc-threads", "4");
            lib.set_option(handle, "vd-lavc-dr", "yes");
            lib.set_option(handle, "demuxer-max-bytes", "48MiB");
            lib.set_option(handle, "demuxer-max-back-bytes", "16MiB");
            lib.set_option(handle, "demuxer-readahead-secs", "8");

            // High-refresh-rate frame pacing & native WASAPI audio
            lib.set_option(
                handle,
                "video-sync",
                if cfg.display_resample {
                    "display-resample"
                } else {
                    "audio"
                },
            );
            lib.set_option(handle, "interpolation", "no");
            lib.set_option(handle, "ao", "wasapi");
            if cfg.audio_exclusive {
                lib.set_option(handle, "audio-exclusive", "yes");
            }

            // Strip built-in Lua/OSC/stats/ytdl overhead for <100ms cold startup
            lib.set_option(handle, "load-scripts", "no");
            lib.set_option(handle, "load-stats-overlay", "no");
            lib.set_option(handle, "load-console", "no");
            lib.set_option(handle, "ytdl", "no");

            // Power-user mpv.conf / input.conf compatibility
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
            lib.observe(handle, 15, "chapter", MPV_FORMAT_INT64);
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let hot = Arc::new(HotPlaybackState::new(cfg));
        let cold = Arc::new(Mutex::new(ColdMediaMetadata {
            current_vo: "gpu-next".into(),
            ..Default::default()
        }));
        let pending_resume_secs = Arc::new(Mutex::new(None));

        let ev_lib = lib.clone();
        let ev_handle = SendPtr(handle);
        let ev_shutdown = shutdown.clone();
        let ev_hot = hot.clone();
        let ev_cold = cold.clone();
        let ev_resume = pending_resume_secs.clone();
        let ev_wake_tx = wake_tx;
        let event_thread = thread::Builder::new()
            .name("saker-mpv-events".into())
            .spawn(move || {
                let _mmcss = MmcssGuard::register_playback();
                let ev_handle = ev_handle;
                let raw_handle = ev_handle.0;

                while !ev_shutdown.load(Ordering::Relaxed) {
                    // SAFETY: `raw_handle` stays valid until this thread exits and is joined in `Drop`.
                    let ev_ptr = unsafe { (ev_lib.mpv_wait_event)(raw_handle, 0.25) };
                    if ev_ptr.is_null() {
                        continue;
                    }
                    // SAFETY: `ev_ptr` is valid until the next `mpv_wait_event` call on this thread.
                    let ev = unsafe { &*ev_ptr };
                    match ev.event_id {
                        MPV_EVENT_SHUTDOWN => break,
                        MPV_EVENT_FILE_LOADED => {
                            ev_hot.has_media.store(true, Ordering::Release);
                            if let Some(pos) = ev_resume.lock().take()
                                && pos >= 5.0
                            {
                                let val = format!("{pos:.2}");
                                // SAFETY: `raw_handle` is valid; universal seek-on-load resume works on every libmpv version.
                                unsafe {
                                    ev_lib
                                        .command(raw_handle, &["seek", &val, "absolute", "exact"]);
                                }
                            }
                            set_display_keep_awake(!ev_hot.is_paused.load(Ordering::Relaxed));
                            let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                        }
                        MPV_EVENT_END_FILE => {
                            let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                        }
                        MPV_EVENT_PROPERTY_CHANGE => {
                            if ev.data.is_null() {
                                continue;
                            }
                            // SAFETY: `MPV_EVENT_PROPERTY_CHANGE` delivers a valid `MpvEventProperty` pointer.
                            let prop = unsafe { &*ev.data.cast::<MpvEventProperty>() };
                            if prop.name.is_null() || prop.data.is_null() {
                                continue;
                            }
                            // SAFETY: `prop.name` is a NUL-terminated static property name from `libmpv`.
                            let name = unsafe { CStr::from_ptr(prop.name).to_string_lossy() };
                            match (name.as_ref(), prop.format) {
                                ("pause", MPV_FORMAT_FLAG) => {
                                    // SAFETY: `MPV_FORMAT_FLAG` carries a valid `c_int` pointer.
                                    let paused = unsafe { *prop.data.cast::<c_int>() } != 0;
                                    ev_hot.is_paused.store(paused, Ordering::Release);
                                    set_display_keep_awake(
                                        ev_hot.has_media.load(Ordering::Relaxed) && !paused,
                                    );
                                    let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                }
                                ("time-pos", MPV_FORMAT_DOUBLE) => {
                                    // SAFETY: `MPV_FORMAT_DOUBLE` carries a valid `f64` pointer.
                                    let v = unsafe { *prop.data.cast::<f64>() };
                                    ev_hot.position_bits.store(v.to_bits(), Ordering::Relaxed);
                                }
                                ("duration", MPV_FORMAT_DOUBLE) => {
                                    // SAFETY: `MPV_FORMAT_DOUBLE` carries a valid `f64` pointer.
                                    let v = unsafe { *prop.data.cast::<f64>() };
                                    ev_hot.duration_bits.store(v.to_bits(), Ordering::Relaxed);
                                }
                                ("volume", MPV_FORMAT_DOUBLE) => {
                                    // SAFETY: `MPV_FORMAT_DOUBLE` carries a valid `f64` pointer.
                                    let v = unsafe { *prop.data.cast::<f64>() };
                                    ev_hot.volume_bits.store(v.to_bits(), Ordering::Relaxed);
                                }
                                ("mute", MPV_FORMAT_FLAG) => {
                                    // SAFETY: `MPV_FORMAT_FLAG` carries a valid `c_int` pointer.
                                    let m = unsafe { *prop.data.cast::<c_int>() } != 0;
                                    ev_hot.is_muted.store(m, Ordering::Relaxed);
                                }
                                ("speed", MPV_FORMAT_DOUBLE) => {
                                    // SAFETY: `MPV_FORMAT_DOUBLE` carries a valid `f64` pointer.
                                    let v = unsafe { *prop.data.cast::<f64>() };
                                    ev_hot.speed_bits.store(v.to_bits(), Ordering::Relaxed);
                                }
                                ("video-params/w", MPV_FORMAT_INT64) => {
                                    // SAFETY: `MPV_FORMAT_INT64` carries a valid `i64` pointer.
                                    let w = unsafe { *prop.data.cast::<i64>() }.max(0) as u32;
                                    ev_hot.video_width.store(w, Ordering::Relaxed);
                                }
                                ("video-params/h", MPV_FORMAT_INT64) => {
                                    // SAFETY: `MPV_FORMAT_INT64` carries a valid `i64` pointer.
                                    let h = unsafe { *prop.data.cast::<i64>() }.max(0) as u32;
                                    ev_hot.video_height.store(h, Ordering::Relaxed);
                                }
                                ("chapter", MPV_FORMAT_INT64) => {
                                    // SAFETY: `MPV_FORMAT_INT64` carries a valid `i64` pointer.
                                    let ch = unsafe { *prop.data.cast::<i64>() };
                                    ev_hot.current_chapter.store(ch, Ordering::Relaxed);
                                }
                                ("media-title", MPV_FORMAT_STRING) => {
                                    // SAFETY: `MPV_FORMAT_STRING` carries `*const *const c_char`.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().title = v;
                                    }
                                }
                                ("hwdec-current", MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().hwdec_current = v;
                                    }
                                }
                                ("current-vo", MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().current_vo = v;
                                    }
                                }
                                ("video-params/primaries", MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().color_primaries = v;
                                    }
                                }
                                ("video-params/gamma", MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().color_gamma = v;
                                    }
                                }
                                ("video-params/pixelformat", MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().pixel_format = v;
                                    }
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
                set_display_keep_awake(false);
            })
            .map_err(|e| format!("Failed to spawn event thread: {e}"))?;

        Ok(Self {
            lib,
            handle: SendPtr(handle),
            shutdown,
            hot,
            cold,
            pending_resume_secs,
            metrics: Mutex::new(ProcessMetricsSampler::new()),
            event_thread: Some(event_thread),
        })
    }

    /// Immediately silences audio, stops playback, and signals `libmpv` to shut down asynchronously
    /// without blocking the Win32 UI message pump.
    pub fn stop_for_exit(&self) {
        self.hot.is_paused.store(true, Ordering::SeqCst);
        self.shutdown.store(true, Ordering::SeqCst);
        // SAFETY: Valid `mpv_handle`; async commands never deadlock with the Win32 UI thread.
        unsafe {
            self.lib.set_prop_flag(self.handle.0, "mute", true);
            self.lib.command(self.handle.0, &["stop"]);
            self.lib.command(self.handle.0, &["quit"]);
            (self.lib.mpv_wakeup)(self.handle.0);
        }
        set_display_keep_awake(false);
    }

    #[must_use]
    pub fn snapshot(&self) -> PlaybackSnapshot {
        let c = self.cold.lock();
        PlaybackSnapshot {
            has_media: self.hot.has_media.load(Ordering::Relaxed),
            is_paused: self.hot.is_paused.load(Ordering::Relaxed),
            is_muted: self.hot.is_muted.load(Ordering::Relaxed),
            position: self.hot.position(),
            duration: self.hot.duration(),
            volume: self.hot.volume(),
            speed: self.hot.speed(),
            video_width: self.hot.video_width.load(Ordering::Relaxed),
            video_height: self.hot.video_height.load(Ordering::Relaxed),
            current_chapter: self.hot.current_chapter.load(Ordering::Relaxed),
            hq_mode: self.hot.hq_mode.load(Ordering::Relaxed),
            audio_exclusive: self.hot.audio_exclusive.load(Ordering::Relaxed),
            display_resample: self.hot.display_resample.load(Ordering::Relaxed),
            title: c.title.clone(),
            file_path: c.file_path.clone(),
            current_vo: c.current_vo.clone(),
            hwdec_current: c.hwdec_current.clone(),
            pixel_format: c.pixel_format.clone(),
            color_primaries: c.color_primaries.clone(),
            color_gamma: c.color_gamma.clone(),
            ..Default::default()
        }
    }

    #[must_use]
    pub fn refresh_detailed_stats(&self) -> PlaybackSnapshot {
        let (cpu, ram) = self.metrics.lock().sample();
        let h = self.handle.0;
        // SAFETY: `self.handle.0` is valid for the entire lifetime of `MpvEngine`.
        let (
            video_codec,
            audio_codec,
            fps,
            display_fps,
            dropped,
            bitrate_bps,
            read_bps,
            cache_ahead,
            av_sync,
        ) = unsafe {
            (
                self.lib
                    .get_prop_string(h, "video-codec")
                    .unwrap_or_default(),
                self.lib
                    .get_prop_string(h, "audio-codec-name")
                    .unwrap_or_default(),
                self.lib
                    .get_prop_double(h, "estimated-vf-fps")
                    .or_else(|| self.lib.get_prop_double(h, "container-fps"))
                    .unwrap_or(0.0),
                self.lib.get_prop_double(h, "display-fps").unwrap_or(0.0),
                self.lib.get_prop_i64(h, "frame-drop-count").unwrap_or(0),
                self.lib.get_prop_double(h, "video-bitrate").unwrap_or(0.0),
                self.lib.get_prop_double(h, "cache-speed").unwrap_or(0.0),
                self.lib
                    .get_prop_double(h, "demuxer-cache-duration")
                    .unwrap_or(0.0),
                self.lib.get_prop_double(h, "avsync").unwrap_or(0.0),
            )
        };

        let mut s = self.snapshot();
        s.video_codec = video_codec;
        s.audio_codec = audio_codec;
        s.fps = fps;
        s.display_fps = display_fps;
        s.dropped_frames = dropped;
        s.video_bitrate_kbps = bitrate_bps / 1000.0;
        s.read_speed_kbs = read_bps / 1024.0;
        s.cache_ahead_secs = cache_ahead;
        s.av_sync = av_sync;
        s.cpu_percent = cpu;
        s.ram_mb = ram;
        s
    }

    #[must_use]
    pub fn query_tracks(&self) -> Vec<MediaTrack> {
        let h = self.handle.0;
        // SAFETY: `self.handle.0` is valid for the lifetime of `MpvEngine`.
        let count = unsafe { self.lib.get_prop_i64(h, "track-list/count") }.unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..count.clamp(0, 64) {
            // SAFETY: Valid `mpv_handle` property reads.
            let kind = unsafe { self.lib.get_prop_string(h, &format!("track-list/{i}/type")) }
                .unwrap_or_default();
            if kind != "audio" && kind != "sub" {
                continue;
            }
            // SAFETY: Valid `mpv_handle` property reads.
            let (id, title, lang, codec, selected) = unsafe {
                (
                    self.lib
                        .get_prop_i64(h, &format!("track-list/{i}/id"))
                        .unwrap_or(0),
                    self.lib
                        .get_prop_string(h, &format!("track-list/{i}/title"))
                        .unwrap_or_default(),
                    self.lib
                        .get_prop_string(h, &format!("track-list/{i}/lang"))
                        .unwrap_or_default(),
                    self.lib
                        .get_prop_string(h, &format!("track-list/{i}/codec"))
                        .unwrap_or_default(),
                    self.lib
                        .get_prop_string(h, &format!("track-list/{i}/selected"))
                        .is_some_and(|v| v == "yes"),
                )
            };
            let mut parts: Vec<String> = Vec::new();
            if !title.is_empty() {
                parts.push(title);
            }
            if !lang.is_empty() {
                parts.push(lang.to_uppercase());
            }
            if !codec.is_empty() {
                parts.push(codec.to_uppercase());
            }
            let label = if parts.is_empty() {
                format!("Track #{id}")
            } else {
                parts.join(" · ")
            };
            out.push(MediaTrack {
                id,
                kind,
                label,
                selected,
            });
        }
        out
    }

    #[must_use]
    pub fn query_chapters(&self) -> Vec<ChapterItem> {
        let h = self.handle.0;
        // SAFETY: Valid `mpv_handle`.
        let count = unsafe { self.lib.get_prop_i64(h, "chapter-list/count") }.unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..count.clamp(0, 128) {
            // SAFETY: Valid `mpv_handle`.
            let title = unsafe {
                self.lib
                    .get_prop_string(h, &format!("chapter-list/{i}/title"))
            }
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| format!("Chapter {}", i + 1));
            // SAFETY: Valid `mpv_handle`.
            let time_secs = unsafe {
                self.lib
                    .get_prop_double(h, &format!("chapter-list/{i}/time"))
            }
            .unwrap_or(0.0);
            out.push(ChapterItem {
                index: i as usize,
                title,
                time_secs,
            });
        }
        out
    }

    pub fn select_audio_track(&self, id: i64) {
        let val = if id <= 0 { "no".into() } else { id.to_string() };
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.set_prop_string(self.handle.0, "aid", &val) };
    }

    pub fn select_sub_track(&self, id: i64) {
        let val = if id <= 0 { "no".into() } else { id.to_string() };
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.set_prop_string(self.handle.0, "sid", &val) };
    }

    pub fn load_file(&self, path: &str, start_secs: Option<f64>) {
        self.hot.has_media.store(true, Ordering::Release);
        self.hot.is_paused.store(false, Ordering::Release);
        self.hot.current_chapter.store(-1, Ordering::Relaxed);
        *self.pending_resume_secs.lock() = start_secs.filter(|&p| p >= 5.0);
        {
            let mut c = self.cold.lock();
            c.file_path = path.to_string();
            c.title = Path::new(path)
                .file_name()
                .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
        }
        let is_http = path.starts_with("http://") || path.starts_with("https://");
        // SAFETY: Valid `mpv_handle`; universal 3-arg `loadfile` works on every `libmpv` version.
        unsafe {
            self.lib
                .set_prop_string(self.handle.0, "ytdl", if is_http { "yes" } else { "no" });
            self.lib
                .command(self.handle.0, &["loadfile", path, "replace"]);
            self.lib.set_prop_flag(self.handle.0, "pause", false);
        }
        set_display_keep_awake(true);
    }

    pub fn toggle_hq_mode(&self) -> bool {
        let next = !self.hot.hq_mode.load(Ordering::Relaxed);
        self.hot.hq_mode.store(next, Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            if next {
                self.lib
                    .set_prop_string(self.handle.0, "scale", "ewa_lanczossharp");
                self.lib
                    .set_prop_string(self.handle.0, "dscale", "mitchell");
                self.lib.set_prop_string(self.handle.0, "deband", "yes");
            } else {
                self.lib.set_prop_string(self.handle.0, "scale", "spline36");
                self.lib
                    .set_prop_string(self.handle.0, "dscale", "mitchell");
                self.lib.set_prop_string(self.handle.0, "deband", "no");
            }
        }
        next
    }

    pub fn toggle_audio_exclusive(&self) -> bool {
        let next = !self.hot.audio_exclusive.load(Ordering::Relaxed);
        self.hot.audio_exclusive.store(next, Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib.set_prop_string(
                self.handle.0,
                "audio-exclusive",
                if next { "yes" } else { "no" },
            );
            self.lib.command(self.handle.0, &["ao-reload"]);
        }
        next
    }

    pub fn toggle_display_resample(&self) -> bool {
        let next = !self.hot.display_resample.load(Ordering::Relaxed);
        self.hot.display_resample.store(next, Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib.set_prop_string(
                self.handle.0,
                "video-sync",
                if next { "display-resample" } else { "audio" },
            );
        }
        next
    }

    pub fn add_subtitle(&self, path: &str) {
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib
                .command(self.handle.0, &["sub-add", path, "select"]);
        }
    }

    pub fn toggle_pause(&self) {
        let paused = self.hot.is_paused.load(Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.set_prop_flag(self.handle.0, "pause", !paused) };
    }

    pub fn seek_relative(&self, seconds: f64) {
        let val = format!("{seconds:.2}");
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib
                .command(self.handle.0, &["seek", &val, "relative", "keyframes"]);
        }
    }

    pub fn seek_fast(&self, seconds: f64) {
        let val = format!("{:.3}", seconds.max(0.0));
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib
                .command(self.handle.0, &["seek", &val, "absolute", "keyframes"]);
        }
    }

    pub fn seek_exact(&self, seconds: f64) {
        let val = format!("{:.3}", seconds.max(0.0));
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib
                .command(self.handle.0, &["seek", &val, "absolute", "exact"]);
        }
    }

    pub fn set_volume(&self, volume: f64) {
        let clamped = volume.clamp(0.0, 150.0);
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.set_prop_double(self.handle.0, "volume", clamped) };
    }

    pub fn adjust_volume(&self, delta: f64) {
        self.set_volume(self.hot.volume() + delta);
    }

    pub fn toggle_mute(&self) {
        let muted = self.hot.is_muted.load(Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.set_prop_flag(self.handle.0, "mute", !muted) };
    }

    pub fn set_speed(&self, speed: f64) {
        let clamped = speed.clamp(0.25, 4.0);
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.set_prop_double(self.handle.0, "speed", clamped) };
    }

    pub fn cycle_audio(&self) -> String {
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.command(self.handle.0, &["cycle", "audio"]) };
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.get_prop_string(self.handle.0, "aid") }
            .map_or_else(|| "已切换音轨".into(), |id| format!("音轨 #{id}"))
    }

    pub fn cycle_subtitle(&self) -> String {
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.command(self.handle.0, &["cycle", "sub"]) };
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.get_prop_string(self.handle.0, "sid") }.map_or_else(
            || "已切换字幕".into(),
            |id| {
                if id == "no" {
                    "字幕：关闭".into()
                } else {
                    format!("字幕 #{id}")
                }
            },
        )
    }

    pub fn step_frame(&self, forward: bool) {
        let cmd = if forward {
            "frame-step"
        } else {
            "frame-back-step"
        };
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.command(self.handle.0, &[cmd]) };
    }

    pub fn screenshot(&self) -> String {
        let dir = std::env::var("USERPROFILE")
            .map_or_else(|_| ".".into(), |u| format!("{u}\\Pictures\\Saker"));
        let _ = std::fs::create_dir_all(&dir);
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib
                .set_prop_string(self.handle.0, "screenshot-directory", &dir);
            self.lib
                .command(self.handle.0, &["screenshot", "subtitles"]);
        }
        format!("已保存截图至 {dir}")
    }
}

impl Drop for MpvEngine {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        // SAFETY: Wake and join the event thread before handing off `mpv_handle` teardown.
        unsafe { (self.lib.mpv_wakeup)(self.handle.0) };
        if let Some(t) = self.event_thread.take() {
            let _ = t.join();
        }
        // Destroy `mpv_handle` off the Win32 UI thread so `vo=gpu-next` D3D11 teardown can never
        // deadlock against `SendMessageW(video_hwnd)` on the UI message pump!
        let lib = self.lib.clone();
        let raw_handle = SendPtr(self.handle.0);
        let _ = thread::Builder::new()
            .name("saker-mpv-teardown".into())
            .spawn(move || {
                let h = raw_handle;
                // SAFETY: Exclusive ownership after `event_thread.join()` and `Drop`.
                unsafe { (lib.mpv_terminate_destroy)(h.0) };
            });
        set_display_keep_awake(false);
    }
}

/// Scans sibling video files in the same folder for seamless next/prev episode playback.
#[must_use]
pub fn scan_sibling_videos(current_path: &str) -> Vec<String> {
    let p = Path::new(current_path);
    let Some(dir) = p.parent() else {
        return vec![current_path.to_string()];
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![current_path.to_string()];
    };
    let mut list: Vec<String> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| VIDEO_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        })
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    list.sort_by_key(|a| a.to_ascii_lowercase());
    if list.is_empty() {
        list.push(current_path.to_string());
    }
    list
}

/// # Safety
/// `data` must be a non-null pointer to a valid `*const c_char` delivered by `MPV_FORMAT_STRING`.
unsafe fn read_cstr_prop(data: *mut c_void) -> Option<String> {
    // SAFETY: Caller guarantees `data` points to a readable `*const c_char`.
    let str_ptr = unsafe { *data.cast::<*const c_char>() };
    if str_ptr.is_null() {
        return None;
    }
    // SAFETY: Non-null NUL-terminated C string from `libmpv`.
    Some(unsafe { CStr::from_ptr(str_ptr).to_string_lossy().into_owned() })
}
