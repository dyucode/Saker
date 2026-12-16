use libloading::Library;
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::sync::Arc;

const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;

const MPV_RENDER_PARAM_INVALID: c_int = 0;
const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
const MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;

const GL_FRAMEBUFFER_BINDING: u32 = 0x8CA6;

#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct MpvRenderParam {
    param_type: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct MpvOpenGLInitParams {
    get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
struct MpvOpenGLFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

type MpvCreateFn = unsafe extern "C" fn() -> *mut c_void;
type MpvInitializeFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type MpvTerminateDestroyFn = unsafe extern "C" fn(*mut c_void);
type MpvWaitEventFn = unsafe extern "C" fn(*mut c_void, c_double) -> *const MpvEvent;
type MpvSetOptionStringFn = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type MpvSetPropertyFn = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type MpvSetPropertyStringFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type MpvGetPropertyFn = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type MpvGetPropertyStringFn = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char;
type MpvCommandAsyncFn = unsafe extern "C" fn(*mut c_void, u64, *const *const c_char) -> c_int;
type MpvFreeFn = unsafe extern "C" fn(*mut c_void);
type MpvRenderContextCreateFn =
    unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *const MpvRenderParam) -> c_int;
type MpvRenderContextSetUpdateCbFn =
    unsafe extern "C" fn(*mut c_void, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void);
type MpvRenderContextUpdateFn = unsafe extern "C" fn(*mut c_void) -> u64;
type MpvRenderContextRenderFn = unsafe extern "C" fn(*mut c_void, *const MpvRenderParam) -> c_int;
type MpvRenderContextFreeFn = unsafe extern "C" fn(*mut c_void);

type GlGetIntegervFn = unsafe extern "C" fn(u32, *mut c_int);
type GetProcAddrFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GetCurrentCtxFn = unsafe extern "C" fn() -> *mut c_void;

struct GlResolver {
    gl: Library,
    _egl: Option<Library>,
    egl_get_current_ctx: Option<GetCurrentCtxFn>,
    egl_get_proc: Option<GetProcAddrFn>,
    glx_get_current_ctx: Option<GetCurrentCtxFn>,
    glx_get_proc: Option<GetProcAddrFn>,
    gl_get_integerv: GlGetIntegervFn,
}

impl GlResolver {
    fn load() -> Result<Self, String> {
        // SAFETY: Loads standard Linux GLVND `libGL.so.1` and `libEGL.so.1`.
        unsafe {
            let gl = Library::new("libGL.so.1")
                .or_else(|_| Library::new("libGLESv2.so.2"))
                .map_err(|e| format!("Failed to load libGL.so.1: {e}"))?;
            let egl = Library::new("libEGL.so.1").ok();

            let egl_get_current_ctx = egl.as_ref().and_then(|lib| {
                lib.get::<GetCurrentCtxFn>(b"eglGetCurrentContext\0")
                    .ok()
                    .map(|s| *s)
            });
            let egl_get_proc = egl.as_ref().and_then(|lib| {
                lib.get::<GetProcAddrFn>(b"eglGetProcAddress\0")
                    .ok()
                    .map(|s| *s)
            });
            let glx_get_current_ctx = gl
                .get::<GetCurrentCtxFn>(b"glXGetCurrentContext\0")
                .ok()
                .map(|s| *s);
            let glx_get_proc = gl
                .get::<GetProcAddrFn>(b"glXGetProcAddressARB\0")
                .or_else(|_| gl.get::<GetProcAddrFn>(b"glXGetProcAddress\0"))
                .ok()
                .map(|s| *s);
            let gl_get_integerv = *gl
                .get::<GlGetIntegervFn>(b"glGetIntegerv\0")
                .map_err(|e| format!("glGetIntegerv missing in libGL.so.1: {e}"))?;

            Ok(Self {
                gl,
                _egl: egl,
                egl_get_current_ctx,
                egl_get_proc,
                glx_get_current_ctx,
                glx_get_proc,
                gl_get_integerv,
            })
        }
    }
}

unsafe extern "C" fn mpv_gl_get_proc_address(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    if ctx.is_null() || name.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: `ctx` is a valid pointer to `GlResolver` kept alive for the lifetime of `MpvGlEngine`.
    let resolver = unsafe { &*(ctx as *const GlResolver) };

    // 1. Check active EGL or GLX context first so extension symbols resolve cleanly on X11 & Wayland.
    let egl_active = resolver
        .egl_get_current_ctx
        .is_some_and(|f| !unsafe { f() }.is_null());
    if egl_active && let Some(get_proc) = resolver.egl_get_proc {
        // SAFETY: Active EGL context on calling thread.
        let ptr = unsafe { get_proc(name) };
        if !ptr.is_null() {
            return ptr;
        }
    }

    let glx_active = resolver
        .glx_get_current_ctx
        .is_some_and(|f| !unsafe { f() }.is_null());
    if glx_active && let Some(get_proc) = resolver.glx_get_proc {
        // SAFETY: Active GLX context on calling thread.
        let ptr = unsafe { get_proc(name) };
        if !ptr.is_null() {
            return ptr;
        }
    }

    // 2. Fallback to GLVND core symbol lookup in `libGL.so.1`.
    let bytes = unsafe { CStr::from_ptr(name) }.to_bytes_with_nul();
    // SAFETY: Read-only symbol lookup in already-loaded `libGL.so.1`.
    if let Ok(sym) = unsafe { resolver.gl.get::<*mut c_void>(bytes) }
        && !(*sym).is_null()
    {
        return *sym;
    }

    // 3. Final fallback to EGL/GLX proc address even if current-context probe returned null.
    if let Some(get_proc) = resolver.egl_get_proc {
        // SAFETY: Standard EGL proc lookup.
        let ptr = unsafe { get_proc(name) };
        if !ptr.is_null() {
            return ptr;
        }
    }
    if let Some(get_proc) = resolver.glx_get_proc {
        // SAFETY: Standard GLX proc lookup.
        let ptr = unsafe { get_proc(name) };
        if !ptr.is_null() {
            return ptr;
        }
    }
    std::ptr::null_mut()
}

struct MpvSymbols {
    _lib: Library,
    mpv_create: MpvCreateFn,
    mpv_initialize: MpvInitializeFn,
    mpv_terminate_destroy: MpvTerminateDestroyFn,
    mpv_wait_event: MpvWaitEventFn,
    mpv_set_option_string: MpvSetOptionStringFn,
    mpv_set_property: MpvSetPropertyFn,
    mpv_set_property_string: MpvSetPropertyStringFn,
    mpv_get_property: MpvGetPropertyFn,
    mpv_get_property_string: MpvGetPropertyStringFn,
    mpv_command_async: MpvCommandAsyncFn,
    mpv_free: MpvFreeFn,
    mpv_render_context_create: MpvRenderContextCreateFn,
    mpv_render_context_set_update_callback: MpvRenderContextSetUpdateCbFn,
    mpv_render_context_update: MpvRenderContextUpdateFn,
    mpv_render_context_render: MpvRenderContextRenderFn,
    mpv_render_context_free: MpvRenderContextFreeFn,
}

impl MpvSymbols {
    fn load() -> Result<Self, String> {
        let mut candidates: Vec<String> = Vec::with_capacity(8);
        if let Some(home) = std::env::var_os("HOME") {
            let local_mpv = format!("{}/.local/lib/saker/libmpv.so.2", home.to_string_lossy());
            candidates.push(local_mpv);
        }
        candidates.push("/usr/lib/saker/libmpv.so.2".into());
        candidates.push("/usr/lib/aarch64-linux-gnu/libmpv.so.2".into());
        candidates.push("/usr/lib/x86_64-linux-gnu/libmpv.so.2".into());
        candidates.push("libmpv.so.2".into());
        candidates.push("libmpv.so".into());
        let mut last_err = String::new();
        let mut loaded = None;
        for c in &candidates {
            // SAFETY: Loading Jetson-accelerated or system `libmpv.so.2`.
            match unsafe { Library::new(c) } {
                Ok(lib) => {
                    loaded = Some(lib);
                    break;
                }
                Err(e) => last_err = format!("{c}: {e}"),
            }
        }
        let lib = loaded.ok_or_else(|| {
            format!("Could not load libmpv.so.2 (sudo apt install libmpv2). {last_err}")
        })?;

        macro_rules! sym {
            ($name:literal, $ty:ty) => {
                // SAFETY: Standard libmpv C ABI exports.
                *unsafe { lib.get::<$ty>($name) }
                    .map_err(|e| format!("Missing libmpv symbol: {e}"))?
            };
        }

        Ok(Self {
            mpv_create: sym!(b"mpv_create\0", MpvCreateFn),
            mpv_initialize: sym!(b"mpv_initialize\0", MpvInitializeFn),
            mpv_terminate_destroy: sym!(b"mpv_terminate_destroy\0", MpvTerminateDestroyFn),
            mpv_wait_event: sym!(b"mpv_wait_event\0", MpvWaitEventFn),
            mpv_set_option_string: sym!(b"mpv_set_option_string\0", MpvSetOptionStringFn),
            mpv_set_property: sym!(b"mpv_set_property\0", MpvSetPropertyFn),
            mpv_set_property_string: sym!(b"mpv_set_property_string\0", MpvSetPropertyStringFn),
            mpv_get_property: sym!(b"mpv_get_property\0", MpvGetPropertyFn),
            mpv_get_property_string: sym!(b"mpv_get_property_string\0", MpvGetPropertyStringFn),
            mpv_command_async: sym!(b"mpv_command_async\0", MpvCommandAsyncFn),
            mpv_free: sym!(b"mpv_free\0", MpvFreeFn),
            mpv_render_context_create: sym!(
                b"mpv_render_context_create\0",
                MpvRenderContextCreateFn
            ),
            mpv_render_context_set_update_callback: sym!(
                b"mpv_render_context_set_update_callback\0",
                MpvRenderContextSetUpdateCbFn
            ),
            mpv_render_context_update: sym!(
                b"mpv_render_context_update\0",
                MpvRenderContextUpdateFn
            ),
            mpv_render_context_render: sym!(
                b"mpv_render_context_render\0",
                MpvRenderContextRenderFn
            ),
            mpv_render_context_free: sym!(b"mpv_render_context_free\0", MpvRenderContextFreeFn),
            _lib: lib,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct TrackInfo {
    pub id: i64,
    pub label: String,
    pub selected: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BasicState {
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub volume: f64,
    pub muted: bool,
}

#[derive(Clone, Debug, Default)]
pub struct MpvTelemetry {
    pub width: i64,
    pub height: i64,
    pub fps: f64,
    pub video_codec: String,
    pub hwdec_current: String,
    pub dropped_frames: i64,
    pub audio_codec: String,
    pub current_ao: String,
    pub audio_channels: i64,
    pub bitrate_mbps: f64,
    pub cache_secs: f64,
    pub colormatrix: String,
    pub gamma: String,
}

struct WakeCallbackState {
    cb: Box<dyn Fn() + Send + Sync>,
}

unsafe extern "C" fn on_mpv_render_update(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    // SAFETY: `ctx` is an `Arc::as_ptr` owned by `MpvGlEngine` until `free_gl_render_context`.
    let state = unsafe { &*(ctx as *const WakeCallbackState) };
    (state.cb)();
}

/// Owned strictly on the GTK main thread (no cross-thread `Drop`).
pub struct MpvGlEngine {
    sym: MpvSymbols,
    gl_resolver: Box<GlResolver>,
    handle: Cell<*mut c_void>,
    render_ctx: Cell<*mut c_void>,
    wake_state: RefCell<Option<Arc<WakeCallbackState>>>,
}

impl MpvGlEngine {
    pub fn new(hwdec_enabled: bool, initial_volume: f64, sub_scale: f64) -> Result<Self, String> {
        let sym = MpvSymbols::load()?;
        let gl_resolver = Box::new(GlResolver::load()?);

        // SAFETY: `mpv_create` has no preconditions once `LC_NUMERIC=C` and `libmpv.so.2` are ready.
        let handle = unsafe { (sym.mpv_create)() };
        if handle.is_null() {
            return Err("mpv_create() returned null (check LC_NUMERIC=C)".into());
        }

        let set_opt = |k: &CStr, v: &CStr| {
            // SAFETY: Valid newly created mpv handle before `mpv_initialize`.
            unsafe {
                (sym.mpv_set_option_string)(handle, k.as_ptr(), v.as_ptr());
            }
        };

        set_opt(c"vo", c"libmpv");
        if hwdec_enabled {
            set_opt(c"hwdec", c"auto-safe");
        } else {
            set_opt(c"hwdec", c"no");
        }
        set_opt(c"ao", c"pipewire,pulse,alsa");
        set_opt(c"keep-open", c"yes");
        set_opt(c"osc", c"no");
        set_opt(c"osd-level", c"0");
        set_opt(c"load-scripts", c"no");
        set_opt(c"load-stats-overlay", c"no");
        set_opt(c"load-console", c"no");
        set_opt(c"ytdl", c"no");
        set_opt(c"input-default-bindings", c"no");
        set_opt(c"input-vo-keyboard", c"no");
        set_opt(c"input-cursor", c"no");
        set_opt(c"hr-seek", c"default");
        set_opt(c"hr-seek-framedrop", c"yes");
        set_opt(c"vd-lavc-threads", c"0");
        set_opt(c"cache", c"auto");
        set_opt(c"demuxer-max-bytes", c"64MiB");
        set_opt(c"demuxer-max-back-bytes", c"24MiB");
        set_opt(c"sub-auto", c"fuzzy");
        set_opt(c"sub-file-paths", c"Subs:Sub:subs:sub:Subtitles:subtitles");
        set_opt(c"sub-font", c"Noto Sans CJK SC");
        set_opt(c"sub-font-size", c"38");

        if let Ok(v) = CString::new(format!("{:.0}", initial_volume.clamp(0.0, 150.0))) {
            set_opt(c"volume", &v);
        }
        if let Ok(s) = CString::new(format!("{:.2}", sub_scale.clamp(0.45, 2.0))) {
            set_opt(c"sub-scale", &s);
        }

        // SAFETY: Initializing configured mpv handle.
        let rc = unsafe { (sym.mpv_initialize)(handle) };
        if rc < 0 {
            // SAFETY: Cleaning up handle on init failure.
            unsafe { (sym.mpv_terminate_destroy)(handle) };
            return Err(format!("mpv_initialize failed with code {rc}"));
        }

        Ok(Self {
            sym,
            gl_resolver,
            handle: Cell::new(handle),
            render_ctx: Cell::new(std::ptr::null_mut()),
            wake_state: RefCell::new(None),
        })
    }

    /// Drains mpv's event queue so `mpv_command_async` replies never fill the queue.
    pub fn drain_events(&self) {
        let h = self.handle.get();
        if h.is_null() {
            return;
        }
        for _ in 0..256 {
            // SAFETY: Non-blocking (`timeout = 0.0`) event drain on valid mpv handle.
            let ev_ptr = unsafe { (self.sym.mpv_wait_event)(h, 0.0) };
            if ev_ptr.is_null() {
                break;
            }
            // SAFETY: Returned pointer is valid until next `mpv_wait_event` call.
            let ev = unsafe { &*ev_ptr };
            if ev.event_id == 0 {
                break;
            }
            if ev.error < 0 {
                eprintln!("[saker/mpv] event={} error={}", ev.event_id, ev.error);
            }
        }
    }

    /// Must be called on the GTK main thread inside `GLArea::connect_realize` after `make_current()`.
    pub fn init_gl_render_context<F>(&self, on_frame_ready: F) -> Result<(), String>
    where
        F: Fn() + Send + Sync + 'static,
    {
        if !self.render_ctx.get().is_null() {
            return Ok(());
        }
        let h = self.handle.get();
        if h.is_null() {
            return Err("mpv handle already destroyed".into());
        }

        let api_type = c"opengl";
        let mut gl_init = MpvOpenGLInitParams {
            get_proc_address: mpv_gl_get_proc_address,
            get_proc_address_ctx: (&raw const *self.gl_resolver) as *mut c_void,
        };
        let params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&raw mut gl_init).cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        let mut ctx: *mut c_void = std::ptr::null_mut();
        // SAFETY: Current GL context is active on this thread; params are valid for the call.
        let rc = unsafe { (self.sym.mpv_render_context_create)(&raw mut ctx, h, params.as_ptr()) };
        if rc < 0 || ctx.is_null() {
            return Err(format!("mpv_render_context_create(opengl) failed: {rc}"));
        }

        let state = Arc::new(WakeCallbackState {
            cb: Box::new(on_frame_ready),
        });
        let raw_ptr = Arc::as_ptr(&state) as *mut c_void;
        *self.wake_state.borrow_mut() = Some(state);

        // SAFETY: `ctx` is valid and `wake_state` stays alive until `free_gl_render_context`.
        unsafe {
            (self.sym.mpv_render_context_set_update_callback)(
                ctx,
                Some(on_mpv_render_update),
                raw_ptr,
            );
        }
        self.render_ctx.set(ctx);
        Ok(())
    }

    /// Must be called on the GTK main thread inside `GLArea::connect_render`.
    pub fn render_into_current_fbo(&self, width: i32, height: i32) {
        let ctx = self.render_ctx.get();
        if ctx.is_null() || width <= 0 || height <= 0 {
            return;
        }

        let mut current_fbo: c_int = 0;
        // SAFETY: Active GTK4 GLArea OpenGL context on main thread.
        unsafe {
            (self.gl_resolver.gl_get_integerv)(GL_FRAMEBUFFER_BINDING, &raw mut current_fbo);
            let _ = (self.sym.mpv_render_context_update)(ctx);
        }

        let mut fbo = MpvOpenGLFbo {
            fbo: current_fbo,
            w: width,
            h: height,
            internal_format: 0,
        };
        let mut flip_y: c_int = 1;
        let mut block: c_int = 0;
        let params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_OPENGL_FBO,
                data: (&raw mut fbo).cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_FLIP_Y,
                data: (&raw mut flip_y).cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: (&raw mut block).cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        // SAFETY: Valid `render_ctx` and active FBO bound by GTK4 `GLArea`.
        let rc = unsafe { (self.sym.mpv_render_context_render)(ctx, params.as_ptr()) };
        if rc < 0 {
            eprintln!("[saker/mpv] mpv_render_context_render failed: {rc}");
        }
    }

    /// Must be called inside `GLArea::connect_unrealize` ONLY when the original GLContext is current.
    pub fn free_gl_render_context(&self) {
        let ctx = self.render_ctx.replace(std::ptr::null_mut());
        if !ctx.is_null() {
            // SAFETY: Clear callback first, then free GL render context while GL context is current.
            unsafe {
                (self.sym.mpv_render_context_set_update_callback)(ctx, None, std::ptr::null_mut());
                (self.sym.mpv_render_context_free)(ctx);
            }
        }
        *self.wake_state.borrow_mut() = None;
    }

    pub fn shutdown_core(&self) {
        // Only terminate mpv core after render_ctx has been released (or if never created).
        if !self.render_ctx.get().is_null() {
            return;
        }
        let h = self.handle.replace(std::ptr::null_mut());
        if !h.is_null() {
            // SAFETY: Terminating and freeing owned mpv handle on main thread.
            unsafe {
                (self.sym.mpv_terminate_destroy)(h);
            }
        }
    }

    pub fn load_file(&self, path: &str, start_secs: Option<f64>) {
        if let Some(pos) = start_secs
            && pos > 1.0
        {
            self.set_prop_string("start", &format!("{pos:.2}"));
        } else {
            self.set_prop_string("start", "none");
        }
        self.command(&["loadfile", path, "replace"]);
        self.set_flag("pause", false);
    }

    pub fn stop(&self) {
        self.command(&["stop"]);
    }

    pub fn toggle_pause(&self) {
        let cur = self.get_flag("pause");
        self.set_flag("pause", !cur);
    }

    pub fn seek_absolute(&self, secs: f64) {
        let s = format!("{:.3}", secs.max(0.0));
        self.command(&["seek", &s, "absolute"]);
    }

    pub fn seek_relative(&self, delta: f64) {
        let s = format!("{delta:.2}");
        self.command(&["seek", &s, "relative"]);
    }

    pub fn set_volume(&self, vol: f64) {
        self.set_double("volume", vol.clamp(0.0, 150.0));
    }

    pub fn set_mute(&self, muted: bool) {
        self.set_flag("mute", muted);
    }

    pub fn set_speed(&self, speed: f64) {
        self.set_double("speed", speed.clamp(0.25, 4.0));
    }

    pub fn set_hwdec(&self, enabled: bool) {
        self.set_prop_string("hwdec", if enabled { "auto-safe" } else { "no" });
    }

    pub fn set_sub_scale(&self, scale: f64) {
        self.set_double("sub-scale", scale.clamp(0.45, 2.0));
    }

    pub fn apply_auto_letterbox_sub(&self, win_w: f32, win_h: f32, vid_w: i64, vid_h: i64) {
        if win_h <= 1.0 || vid_w <= 0 || vid_h <= 0 {
            return;
        }
        let win_ar = win_w / win_h;
        let vid_ar = vid_w as f32 / vid_h as f32;
        if vid_ar > win_ar + 0.05 {
            let bar_frac = ((1.0 - win_ar / vid_ar) * 0.5).clamp(0.06, 0.25);
            let auto_scale = ((bar_frac * 0.72) / 0.135).clamp(0.50, 0.85);
            self.set_double("sub-scale", f64::from((auto_scale * 50.0).round() / 50.0));
            self.set_i64("sub-pos", 100);
            self.set_i64("sub-margin-y", 8);
        } else {
            self.set_double("sub-scale", 0.85);
            self.set_i64("sub-pos", 98);
            self.set_i64("sub-margin-y", 20);
        }
    }

    pub fn select_audio_track(&self, id: i64) {
        if id <= 0 {
            self.set_prop_string("aid", "no");
        } else {
            self.set_i64("aid", id);
        }
    }

    pub fn select_sub_track(&self, id: i64) {
        if id <= 0 {
            self.set_prop_string("sid", "no");
        } else {
            self.set_i64("sid", id);
        }
    }

    pub fn add_subtitle(&self, path: &str) {
        self.command(&["sub-add", path, "select"]);
    }

    pub fn query_tracks(&self) -> (Vec<TrackInfo>, Vec<TrackInfo>) {
        let count = self.get_i64("track-list/count").max(0);
        let mut audio = Vec::new();
        let mut subs = Vec::new();
        for i in 0..count {
            let ty = self.get_string(&format!("track-list/{i}/type"));
            let id = self.get_i64(&format!("track-list/{i}/id"));
            let lang = self.get_string(&format!("track-list/{i}/lang"));
            let title = self.get_string(&format!("track-list/{i}/title"));
            let codec = self.get_string(&format!("track-list/{i}/codec"));
            let selected = self.get_flag(&format!("track-list/{i}/selected"));
            let mut parts = Vec::new();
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
            let info = TrackInfo {
                id,
                label,
                selected,
            };
            if ty == "audio" {
                audio.push(info);
            } else if ty == "sub" {
                subs.push(info);
            }
        }
        (audio, subs)
    }

    pub fn poll_basic(&self) -> BasicState {
        BasicState {
            position: self.get_double("time-pos").max(0.0),
            duration: self.get_double("duration").max(0.0),
            paused: self.get_flag("pause"),
            volume: self.get_double("volume"),
            muted: self.get_flag("mute"),
        }
    }

    pub fn poll_full_telemetry(&self) -> MpvTelemetry {
        let container_fps = self.get_double("container-fps");
        MpvTelemetry {
            width: self.get_i64("video-params/w"),
            height: self.get_i64("video-params/h"),
            fps: if container_fps > 0.0 {
                container_fps
            } else {
                self.get_double("estimated-vf-fps")
            },
            video_codec: self.get_string("video-codec"),
            hwdec_current: self.get_string("hwdec-current"),
            dropped_frames: self.get_i64("frame-drop-count"),
            audio_codec: self.get_string("audio-codec-name"),
            current_ao: self.get_string("current-ao"),
            audio_channels: self.get_i64("audio-params/channel-count"),
            bitrate_mbps: self.get_double("video-bitrate") / 1_000_000.0,
            cache_secs: self.get_double("demuxer-cache-duration").max(0.0),
            colormatrix: self.get_string("video-params/colormatrix"),
            gamma: self.get_string("video-params/gamma"),
        }
    }

    fn command(&self, args: &[&str]) {
        let h = self.handle.get();
        if h.is_null() {
            return;
        }
        let Ok(c_args): Result<Vec<CString>, _> = args.iter().map(|s| CString::new(*s)).collect()
        else {
            return;
        };
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        // SAFETY: Null-terminated C string array passed to `mpv_command_async`.
        unsafe {
            let _ = (self.sym.mpv_command_async)(h, 0, ptrs.as_ptr());
        }
    }

    fn set_prop_string(&self, name: &str, val: &str) {
        let h = self.handle.get();
        if h.is_null() {
            return;
        }
        if let (Ok(k), Ok(v)) = (CString::new(name), CString::new(val)) {
            // SAFETY: Valid mpv handle and C strings.
            unsafe {
                let _ = (self.sym.mpv_set_property_string)(h, k.as_ptr(), v.as_ptr());
            }
        }
    }

    fn set_flag(&self, name: &str, val: bool) {
        let h = self.handle.get();
        if h.is_null() {
            return;
        }
        if let Ok(k) = CString::new(name) {
            let mut v: c_int = i32::from(val);
            // SAFETY: Valid mpv handle and stack `c_int`.
            unsafe {
                let _ = (self.sym.mpv_set_property)(
                    h,
                    k.as_ptr(),
                    MPV_FORMAT_FLAG,
                    (&raw mut v).cast(),
                );
            }
        }
    }

    fn set_double(&self, name: &str, mut val: f64) {
        let h = self.handle.get();
        if h.is_null() {
            return;
        }
        if let Ok(k) = CString::new(name) {
            // SAFETY: Valid mpv handle and stack `f64`.
            unsafe {
                let _ = (self.sym.mpv_set_property)(
                    h,
                    k.as_ptr(),
                    MPV_FORMAT_DOUBLE,
                    (&raw mut val).cast(),
                );
            }
        }
    }

    fn set_i64(&self, name: &str, mut val: i64) {
        let h = self.handle.get();
        if h.is_null() {
            return;
        }
        if let Ok(k) = CString::new(name) {
            // SAFETY: Valid mpv handle and stack `i64`.
            unsafe {
                let _ = (self.sym.mpv_set_property)(
                    h,
                    k.as_ptr(),
                    MPV_FORMAT_INT64,
                    (&raw mut val).cast(),
                );
            }
        }
    }

    fn get_flag(&self, name: &str) -> bool {
        let h = self.handle.get();
        if h.is_null() {
            return false;
        }
        if let Ok(k) = CString::new(name) {
            let mut out: c_int = 0;
            // SAFETY: Valid mpv handle and stack `c_int`.
            let rc = unsafe {
                (self.sym.mpv_get_property)(h, k.as_ptr(), MPV_FORMAT_FLAG, (&raw mut out).cast())
            };
            if rc >= 0 {
                return out != 0;
            }
        }
        false
    }

    fn get_double(&self, name: &str) -> f64 {
        let h = self.handle.get();
        if h.is_null() {
            return 0.0;
        }
        if let Ok(k) = CString::new(name) {
            let mut out: c_double = 0.0;
            // SAFETY: Valid mpv handle and stack `c_double`.
            let rc = unsafe {
                (self.sym.mpv_get_property)(h, k.as_ptr(), MPV_FORMAT_DOUBLE, (&raw mut out).cast())
            };
            if rc >= 0 {
                return out;
            }
        }
        0.0
    }

    fn get_i64(&self, name: &str) -> i64 {
        let h = self.handle.get();
        if h.is_null() {
            return 0;
        }
        if let Ok(k) = CString::new(name) {
            let mut out: i64 = 0;
            // SAFETY: Valid mpv handle and stack `i64`.
            let rc = unsafe {
                (self.sym.mpv_get_property)(h, k.as_ptr(), MPV_FORMAT_INT64, (&raw mut out).cast())
            };
            if rc >= 0 {
                return out;
            }
        }
        0
    }

    fn get_string(&self, name: &str) -> String {
        let h = self.handle.get();
        if h.is_null() {
            return String::new();
        }
        if let Ok(k) = CString::new(name) {
            // SAFETY: Valid mpv handle; returned string is freed with `mpv_free`.
            let ptr = unsafe { (self.sym.mpv_get_property_string)(h, k.as_ptr()) };
            if !ptr.is_null() {
                // SAFETY: Non-null NUL-terminated string allocated by libmpv.
                let s = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
                // SAFETY: Freeing libmpv-allocated string.
                unsafe { (self.sym.mpv_free)(ptr.cast()) };
                return s;
            }
        }
        String::new()
    }
}

impl Drop for MpvGlEngine {
    fn drop(&mut self) {
        // Never blindly free GL render_ctx without a verified current GLContext.
        // `unrealize` frees `render_ctx` first; then we terminate the mpv core handle safely.
        self.shutdown_core();
    }
}
