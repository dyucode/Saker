use crate::mpv_ffi::*;
use gpui::RenderImage;
use image::{Frame, ImageBuffer, Rgba};
use parking_lot::{Condvar, Mutex};
use smallvec::SmallVec;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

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
    pub fps_rendered: f32,
    pub frame_seq: u64,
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
            fps_rendered: 0.0,
            frame_seq: 0,
        }
    }
}

pub struct RenderedFrame {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
}

struct RenderSignal {
    dirty: Mutex<bool>,
    cv: Condvar,
}

unsafe extern "C" fn on_mpv_render_update(cb_ctx: *mut c_void) {
    if cb_ctx.is_null() {
        return;
    }
    let signal = unsafe { &*(cb_ctx as *const RenderSignal) };
    let mut dirty = signal.dirty.lock();
    *dirty = true;
    signal.cv.notify_one();
}

struct SendPtr(*mut c_void);
unsafe impl Send for SendPtr {}
unsafe impl Sync for SendPtr {}

pub struct MpvEngine {
    lib: Arc<MpvLib>,
    handle: SendPtr,
    render_ctx: SendPtr,
    shutdown: Arc<AtomicBool>,
    signal: Arc<RenderSignal>,
    target_w: Arc<AtomicU32>,
    target_h: Arc<AtomicU32>,
    snapshot: Arc<Mutex<PlaybackSnapshot>>,
    latest_frame: Arc<Mutex<Option<Arc<RenderedFrame>>>>,
    event_thread: Option<JoinHandle<()>>,
    render_thread: Option<JoinHandle<()>>,
}

impl MpvEngine {
    pub fn new() -> Result<Self, String> {
        let lib = Arc::new(MpvLib::load()?);

        let handle = unsafe { (lib.mpv_create)() };
        if handle.is_null() {
            return Err("mpv_create() returned null".into());
        }

        unsafe {
            lib.set_option(handle, "vo", "libmpv");
            // Use auto-copy so RTX/D3D11VA hardware-decodes frames and hands them to the SW render context at peak speed
            lib.set_option(handle, "hwdec", "auto-copy");
            lib.set_option(handle, "keep-open", "yes");
            lib.set_option(handle, "osc", "no");
            lib.set_option(handle, "osd-level", "0");
            lib.set_option(handle, "input-default-bindings", "no");
            lib.set_option(handle, "hr-seek", "yes");
            lib.set_option(handle, "audio-pitch-correction", "yes");
            lib.set_option(handle, "sub-auto", "fuzzy");
            lib.set_option(handle, "slang", "zh,zh-CN,chi,zho,chs,sc,en");
            lib.set_option(handle, "alang", "zh,zh-CN,chi,zho,jpn,ja,en");
            lib.set_option(handle, "ytdl", "yes");
            lib.set_option(handle, "volume-max", "150");
            lib.set_option(handle, "sws-scaler", "fast-bilinear");

            let err = (lib.mpv_initialize)(handle);
            if err < 0 {
                let msg = lib.error_string(err);
                (lib.mpv_terminate_destroy)(handle);
                return Err(format!("mpv_initialize failed: {msg}"));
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
        }

        // Create software render context (renders directly to 64-byte aligned BGRA buffer)
        let api_type = CString::new("sw").unwrap();
        let params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        let mut render_ctx: *mut c_void = std::ptr::null_mut();
        let err = unsafe { (lib.mpv_render_context_create)(&mut render_ctx, handle, params.as_ptr()) };
        if err < 0 || render_ctx.is_null() {
            let msg = unsafe { lib.error_string(err) };
            unsafe { (lib.mpv_terminate_destroy)(handle) };
            return Err(format!("mpv_render_context_create(sw) failed: {msg}"));
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let signal = Arc::new(RenderSignal {
            dirty: Mutex::new(false),
            cv: Condvar::new(),
        });
        let target_w = Arc::new(AtomicU32::new(1280));
        let target_h = Arc::new(AtomicU32::new(720));
        let snapshot = Arc::new(Mutex::new(PlaybackSnapshot::default()));
        let latest_frame: Arc<Mutex<Option<Arc<RenderedFrame>>>> = Arc::new(Mutex::new(None));
        let frame_counter = Arc::new(AtomicU64::new(0));

        // Register render update callback
        let signal_ptr = Arc::as_ptr(&signal) as *mut c_void;
        unsafe {
            (lib.mpv_render_context_set_update_callback)(
                render_ctx,
                Some(on_mpv_render_update),
                signal_ptr,
            );
        }

        // Spawn Event Loop thread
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
                                    let str_ptr = unsafe { *(prop.data as *const *const c_char) };
                                    if !str_ptr.is_null() {
                                        s.title = unsafe { CStr::from_ptr(str_ptr).to_string_lossy().into_owned() };
                                    }
                                }
                                ("video-params/w", MPV_FORMAT_INT64) => {
                                    s.video_width = unsafe { *(prop.data as *const i64) }.max(0) as u32;
                                }
                                ("video-params/h", MPV_FORMAT_INT64) => {
                                    s.video_height = unsafe { *(prop.data as *const i64) }.max(0) as u32;
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn event thread: {e}"))?;

        // Spawn Dedicated High-Performance Render Thread
        let ren_lib = lib.clone();
        let ren_ctx = SendPtr(render_ctx);
        let ren_shutdown = shutdown.clone();
        let ren_signal = signal.clone();
        let ren_w = target_w.clone();
        let ren_h = target_h.clone();
        let ren_frame = latest_frame.clone();
        let ren_counter = frame_counter.clone();
        let ren_snapshot = snapshot.clone();
        let render_thread = thread::Builder::new()
            .name("velo-mpv-render".into())
            .spawn(move || {
                let ren_ctx = ren_ctx;
                let raw_rctx = ren_ctx.0;
                let format_cstr = CString::new("bgr0").unwrap();
                let mut fps_window_start = Instant::now();
                let mut fps_frames = 0u32;

                while !ren_shutdown.load(Ordering::Relaxed) {
                    {
                        let mut dirty = ren_signal.dirty.lock();
                        if !*dirty {
                            ren_signal.cv.wait_for(&mut dirty, Duration::from_millis(50));
                        }
                        if ren_shutdown.load(Ordering::Relaxed) {
                            break;
                        }
                        if !*dirty {
                            continue;
                        }
                        *dirty = false;
                    }

                    let flags = unsafe { (ren_lib.mpv_render_context_update)(raw_rctx) };
                    if (flags & MPV_RENDER_UPDATE_FRAME) == 0 {
                        continue;
                    }

                    // Keep render target dimensions even and capped cleanly for silky frame upload
                    let mut w = ren_w.load(Ordering::Relaxed).clamp(160, 1920) & !1;
                    let mut h = ren_h.load(Ordering::Relaxed).clamp(90, 1080) & !1;
                    if w == 0 { w = 1280; }
                    if h == 0 { h = 720; }

                    let stride: usize = (w as usize) * 4;
                    let byte_len = stride * (h as usize);
                    let mut buf = vec![0u8; byte_len];

                    let mut size: [c_int; 2] = [w as c_int, h as c_int];
                    let mut stride_val = stride;

                    let render_params = [
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_SW_SIZE,
                            data: size.as_mut_ptr() as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_SW_FORMAT,
                            data: format_cstr.as_ptr() as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_SW_STRIDE,
                            data: &mut stride_val as *mut usize as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_SW_POINTER,
                            data: buf.as_mut_ptr() as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_INVALID,
                            data: std::ptr::null_mut(),
                        },
                    ];

                    let err = unsafe { (ren_lib.mpv_render_context_render)(raw_rctx, render_params.as_ptr()) };
                    if err < 0 {
                        continue;
                    }

                    // Force alpha channel = 0xFF (BGR0 -> opaque BGRA for GPUI DX11 sprite atlas)
                    // LLVM auto-vectorizes this loop with AVX2 (~0.08ms for 720p)
                    for px in buf.chunks_exact_mut(4) {
                        px[3] = 0xFF;
                    }

                    if let Some(img_buf) = ImageBuffer::<Rgba<u8>, _>::from_raw(w, h, buf) {
                        let frames: SmallVec<[Frame; 1]> = SmallVec::from_elem(Frame::new(img_buf), 1);
                        let render_image = Arc::new(RenderImage::new(frames));
                        let seq = ren_counter.fetch_add(1, Ordering::Relaxed) + 1;

                        *ren_frame.lock() = Some(Arc::new(RenderedFrame {
                            image: render_image,
                            width: w,
                            height: h,
                        }));

                        fps_frames += 1;
                        let elapsed = fps_window_start.elapsed().as_secs_f32();
                        if elapsed >= 0.5 {
                            let fps = fps_frames as f32 / elapsed;
                            let mut s = ren_snapshot.lock();
                            s.fps_rendered = fps;
                            s.frame_seq = seq;
                            fps_frames = 0;
                            fps_window_start = Instant::now();
                        } else {
                            ren_snapshot.lock().frame_seq = seq;
                        }
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn render thread: {e}"))?;

        Ok(Self {
            lib,
            handle: SendPtr(handle),
            render_ctx: SendPtr(render_ctx),
            shutdown,
            signal,
            target_w,
            target_h,
            snapshot,
            latest_frame,
            event_thread: Some(event_thread),
            render_thread: Some(render_thread),
        })
    }

    pub fn set_render_size(&self, w: u32, h: u32) {
        let clamped_w = w.clamp(160, 1920) & !1;
        let clamped_h = h.clamp(90, 1080) & !1;
        let old_w = self.target_w.swap(clamped_w, Ordering::Relaxed);
        let old_h = self.target_h.swap(clamped_h, Ordering::Relaxed);
        if old_w != clamped_w || old_h != clamped_h {
            self.request_redraw();
        }
    }

    pub fn request_redraw(&self) {
        let mut dirty = self.signal.dirty.lock();
        *dirty = true;
        self.signal.cv.notify_one();
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        self.snapshot.lock().clone()
    }

    pub fn latest_frame(&self) -> Option<Arc<RenderedFrame>> {
        self.latest_frame.lock().clone()
    }

    pub fn load_file(&self, path: &str) {
        if path.trim().is_empty() {
            return;
        }
        {
            let mut s = self.snapshot.lock();
            s.has_media = true;
            if s.title.is_empty() {
                s.title = Path::new(path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.to_string());
            }
        }
        unsafe {
            self.lib.command_async(self.handle.0, &["loadfile", path, "replace"]);
            self.lib.set_property_flag(self.handle.0, "pause", false);
        }
    }

    pub fn add_subtitle(&self, path: &str) {
        unsafe {
            self.lib.command_async(self.handle.0, &["sub-add", path, "select"]);
        }
    }

    pub fn toggle_pause(&self) {
        let snap = self.snapshot();
        if !snap.has_media {
            return;
        }
        if snap.is_paused && snap.duration > 0.0 && snap.position >= snap.duration - 0.3 {
            self.seek_absolute(0.0);
        }
        unsafe {
            self.lib.set_property_flag(self.handle.0, "pause", !snap.is_paused);
        }
    }

    pub fn seek_relative(&self, delta: f64) {
        let s = format!("{delta:.3}");
        unsafe {
            self.lib.command_async(self.handle.0, &["seek", &s, "relative"]);
        }
    }

    pub fn seek_absolute(&self, pos: f64) {
        let snap = self.snapshot();
        let clamped = pos.clamp(0.0, snap.duration.max(0.0));
        let s = format!("{clamped:.3}");
        unsafe {
            self.lib.command_async(self.handle.0, &["seek", &s, "absolute"]);
        }
    }

    pub fn set_volume(&self, vol: f64) {
        let clamped = vol.clamp(0.0, 150.0);
        unsafe {
            self.lib.set_property_double(self.handle.0, "volume", clamped);
            if clamped > 0.0 {
                self.lib.set_property_flag(self.handle.0, "mute", false);
            }
        }
    }

    pub fn toggle_mute(&self) {
        let muted = self.snapshot().is_muted;
        unsafe {
            self.lib.set_property_flag(self.handle.0, "mute", !muted);
        }
    }

    pub fn set_speed(&self, speed: f64) {
        let clamped = speed.clamp(0.25, 4.0);
        unsafe {
            self.lib.set_property_double(self.handle.0, "speed", clamped);
        }
    }

    pub fn cycle_audio(&self) {
        unsafe {
            self.lib.command_async(self.handle.0, &["cycle", "audio"]);
        }
    }

    pub fn cycle_sub(&self) {
        unsafe {
            self.lib.command_async(self.handle.0, &["cycle", "sub"]);
        }
    }

    pub fn frame_step(&self) {
        unsafe {
            self.lib.command_async(self.handle.0, &["frame-step"]);
        }
    }

    pub fn frame_back_step(&self) {
        unsafe {
            self.lib.command_async(self.handle.0, &["frame-back-step"]);
        }
    }

    pub fn take_screenshot(&self) -> String {
        let dir = std::env::var("USERPROFILE")
            .map(|u| format!("{u}\\Pictures\\VeloMPV"))
            .unwrap_or_else(|_| ".".into());
        let _ = std::fs::create_dir_all(&dir);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = format!("{dir}\\velo_{ts}.png");
        unsafe {
            self.lib
                .command_async(self.handle.0, &["screenshot-to-file", &path, "subtitles"]);
        }
        path
    }
}

impl Drop for MpvEngine {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        {
            let mut dirty = self.signal.dirty.lock();
            *dirty = true;
            self.signal.cv.notify_all();
        }
        unsafe {
            (self.lib.mpv_render_context_set_update_callback)(self.render_ctx.0, None, std::ptr::null_mut());
            (self.lib.mpv_wakeup)(self.handle.0);
        }
        if let Some(t) = self.render_thread.take() {
            let _ = t.join();
        }
        if let Some(t) = self.event_thread.take() {
            let _ = t.join();
        }
        unsafe {
            (self.lib.mpv_render_context_free)(self.render_ctx.0);
            (self.lib.mpv_terminate_destroy)(self.handle.0);
        }
    }
}
