#![allow(dead_code)]

use libloading::{Library, Symbol};
use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::path::PathBuf;

pub const MPV_FORMAT_NONE: c_int = 0;
pub const MPV_FORMAT_STRING: c_int = 1;
pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_INT64: c_int = 4;
pub const MPV_FORMAT_DOUBLE: c_int = 5;

pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_START_FILE: c_int = 6;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
pub const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
pub const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
pub const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;

pub const MPV_RENDER_UPDATE_FRAME: u64 = 1 << 0;

#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvEventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvRenderParam {
    pub param_type: c_int,
    pub data: *mut c_void,
}

pub type MpvRenderUpdateFn = unsafe extern "C" fn(cb_ctx: *mut c_void);

pub struct MpvLib {
    _lib: Library,
    pub mpv_create: unsafe extern "C" fn() -> *mut c_void,
    pub mpv_initialize: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub mpv_terminate_destroy: unsafe extern "C" fn(*mut c_void),
    pub mpv_wakeup: unsafe extern "C" fn(*mut c_void),
    pub mpv_wait_event: unsafe extern "C" fn(*mut c_void, c_double) -> *const MpvEvent,
    pub mpv_free: unsafe extern "C" fn(*mut c_void),
    pub mpv_error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    pub mpv_set_option_string:
        unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    pub mpv_set_property:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    pub mpv_set_property_string:
        unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    pub mpv_get_property_string: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char,
    pub mpv_observe_property:
        unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int) -> c_int,
    pub mpv_command_async: unsafe extern "C" fn(*mut c_void, u64, *const *const c_char) -> c_int,
    pub mpv_render_context_create:
        unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *const MpvRenderParam) -> c_int,
    pub mpv_render_context_free: unsafe extern "C" fn(*mut c_void),
    pub mpv_render_context_set_update_callback:
        unsafe extern "C" fn(*mut c_void, Option<MpvRenderUpdateFn>, *mut c_void),
    pub mpv_render_context_update: unsafe extern "C" fn(*mut c_void) -> u64,
    pub mpv_render_context_render:
        unsafe extern "C" fn(*mut c_void, *const MpvRenderParam) -> c_int,
}

unsafe impl Send for MpvLib {}
unsafe impl Sync for MpvLib {}

impl MpvLib {
    pub fn load() -> Result<Self, String> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("libmpv-2.dll"));
                candidates.push(dir.join("..\\..\\native\\win-x64\\libmpv-2.dll"));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("native\\win-x64\\libmpv-2.dll"));
            candidates.push(cwd.join("libmpv-2.dll"));
        }
        candidates.push(PathBuf::from("libmpv-2.dll"));

        let mut last_err = String::new();
        let mut loaded: Option<Library> = None;
        for path in &candidates {
            if path.exists() || path == &PathBuf::from("libmpv-2.dll") {
                match unsafe { Library::new(path) } {
                    Ok(lib) => {
                        loaded = Some(lib);
                        break;
                    }
                    Err(e) => {
                        last_err = format!("{}: {}", path.display(), e);
                    }
                }
            }
        }

        let lib = loaded.ok_or_else(|| {
            format!(
                "Could not load libmpv-2.dll (run scripts/fetch-libmpv.ps1). Last error: {last_err}"
            )
        })?;

        unsafe {
            macro_rules! load_sym {
                ($name:ident, $ty:ty) => {{
                    let sym: Symbol<$ty> = lib
                        .get(concat!(stringify!($name), "\0").as_bytes())
                        .map_err(|e| format!("Missing symbol {}: {e}", stringify!($name)))?;
                    *sym
                }};
            }

            let mpv_create = load_sym!(mpv_create, unsafe extern "C" fn() -> *mut c_void);
            let mpv_initialize =
                load_sym!(mpv_initialize, unsafe extern "C" fn(*mut c_void) -> c_int);
            let mpv_terminate_destroy =
                load_sym!(mpv_terminate_destroy, unsafe extern "C" fn(*mut c_void));
            let mpv_wakeup = load_sym!(mpv_wakeup, unsafe extern "C" fn(*mut c_void));
            let mpv_wait_event = load_sym!(
                mpv_wait_event,
                unsafe extern "C" fn(*mut c_void, c_double) -> *const MpvEvent
            );
            let mpv_free = load_sym!(mpv_free, unsafe extern "C" fn(*mut c_void));
            let mpv_error_string =
                load_sym!(mpv_error_string, unsafe extern "C" fn(c_int) -> *const c_char);
            let mpv_set_option_string = load_sym!(
                mpv_set_option_string,
                unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int
            );
            let mpv_set_property = load_sym!(
                mpv_set_property,
                unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int
            );
            let mpv_set_property_string = load_sym!(
                mpv_set_property_string,
                unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int
            );
            let mpv_get_property_string = load_sym!(
                mpv_get_property_string,
                unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char
            );
            let mpv_observe_property = load_sym!(
                mpv_observe_property,
                unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int) -> c_int
            );
            let mpv_command_async = load_sym!(
                mpv_command_async,
                unsafe extern "C" fn(*mut c_void, u64, *const *const c_char) -> c_int
            );
            let mpv_render_context_create = load_sym!(
                mpv_render_context_create,
                unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *const MpvRenderParam) -> c_int
            );
            let mpv_render_context_free =
                load_sym!(mpv_render_context_free, unsafe extern "C" fn(*mut c_void));
            let mpv_render_context_set_update_callback = load_sym!(
                mpv_render_context_set_update_callback,
                unsafe extern "C" fn(*mut c_void, Option<MpvRenderUpdateFn>, *mut c_void)
            );
            let mpv_render_context_update = load_sym!(
                mpv_render_context_update,
                unsafe extern "C" fn(*mut c_void) -> u64
            );
            let mpv_render_context_render = load_sym!(
                mpv_render_context_render,
                unsafe extern "C" fn(*mut c_void, *const MpvRenderParam) -> c_int
            );

            Ok(Self {
                _lib: lib,
                mpv_create,
                mpv_initialize,
                mpv_terminate_destroy,
                mpv_wakeup,
                mpv_wait_event,
                mpv_free,
                mpv_error_string,
                mpv_set_option_string,
                mpv_set_property,
                mpv_set_property_string,
                mpv_get_property_string,
                mpv_observe_property,
                mpv_command_async,
                mpv_render_context_create,
                mpv_render_context_free,
                mpv_render_context_set_update_callback,
                mpv_render_context_update,
                mpv_render_context_render,
            })
        }
    }

    pub unsafe fn set_option(&self, ctx: *mut c_void, key: &str, val: &str) -> c_int {
        let Ok(k) = CString::new(key) else { return -4 };
        let Ok(v) = CString::new(val) else { return -4 };
        unsafe { (self.mpv_set_option_string)(ctx, k.as_ptr(), v.as_ptr()) }
    }

    pub unsafe fn set_property_str(&self, ctx: *mut c_void, key: &str, val: &str) -> c_int {
        let Ok(k) = CString::new(key) else { return -4 };
        let Ok(v) = CString::new(val) else { return -4 };
        unsafe { (self.mpv_set_property_string)(ctx, k.as_ptr(), v.as_ptr()) }
    }

    pub unsafe fn set_property_flag(&self, ctx: *mut c_void, key: &str, flag: bool) -> c_int {
        let Ok(k) = CString::new(key) else { return -4 };
        let mut v: c_int = if flag { 1 } else { 0 };
        unsafe { (self.mpv_set_property)(ctx, k.as_ptr(), MPV_FORMAT_FLAG, &mut v as *mut _ as *mut c_void) }
    }

    pub unsafe fn set_property_double(&self, ctx: *mut c_void, key: &str, val: f64) -> c_int {
        let Ok(k) = CString::new(key) else { return -4 };
        let mut v = val;
        unsafe { (self.mpv_set_property)(ctx, k.as_ptr(), MPV_FORMAT_DOUBLE, &mut v as *mut _ as *mut c_void) }
    }

    pub unsafe fn observe(&self, ctx: *mut c_void, userdata: u64, key: &str, format: c_int) -> c_int {
        let Ok(k) = CString::new(key) else { return -4 };
        unsafe { (self.mpv_observe_property)(ctx, userdata, k.as_ptr(), format) }
    }

    pub unsafe fn command_async(&self, ctx: *mut c_void, args: &[&str]) -> c_int {
        let cstrings: Vec<CString> = args.iter().filter_map(|s| CString::new(*s).ok()).collect();
        let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe { (self.mpv_command_async)(ctx, 0, ptrs.as_ptr()) }
    }

    pub unsafe fn error_string(&self, err: c_int) -> String {
        let ptr = unsafe { (self.mpv_error_string)(err) };
        if ptr.is_null() {
            format!("mpv error {err}")
        } else {
            unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
        }
    }
}
