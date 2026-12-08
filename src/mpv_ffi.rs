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

pub struct MpvLib {
    _lib: Library,
    pub mpv_create: unsafe extern "C" fn() -> *mut c_void,
    pub mpv_initialize: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub mpv_terminate_destroy: unsafe extern "C" fn(*mut c_void),
    pub mpv_wakeup: unsafe extern "C" fn(*mut c_void),
    pub mpv_wait_event: unsafe extern "C" fn(*mut c_void, c_double) -> *const MpvEvent,
    pub mpv_free: unsafe extern "C" fn(*mut c_void),
    pub mpv_error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    pub mpv_set_option:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    pub mpv_set_option_string:
        unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    pub mpv_set_property:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    pub mpv_set_property_string:
        unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    pub mpv_get_property:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    pub mpv_get_property_string: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char,
    pub mpv_observe_property:
        unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int) -> c_int,
    pub mpv_command_async: unsafe extern "C" fn(*mut c_void, u64, *const *const c_char) -> c_int,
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

            Ok(Self {
                mpv_create: load_sym!(mpv_create, unsafe extern "C" fn() -> *mut c_void),
                mpv_initialize: load_sym!(mpv_initialize, unsafe extern "C" fn(*mut c_void) -> c_int),
                mpv_terminate_destroy: load_sym!(
                    mpv_terminate_destroy,
                    unsafe extern "C" fn(*mut c_void)
                ),
                mpv_wakeup: load_sym!(mpv_wakeup, unsafe extern "C" fn(*mut c_void)),
                mpv_wait_event: load_sym!(
                    mpv_wait_event,
                    unsafe extern "C" fn(*mut c_void, c_double) -> *const MpvEvent
                ),
                mpv_free: load_sym!(mpv_free, unsafe extern "C" fn(*mut c_void)),
                mpv_error_string: load_sym!(
                    mpv_error_string,
                    unsafe extern "C" fn(c_int) -> *const c_char
                ),
                mpv_set_option: load_sym!(
                    mpv_set_option,
                    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int
                ),
                mpv_set_option_string: load_sym!(
                    mpv_set_option_string,
                    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int
                ),
                mpv_set_property: load_sym!(
                    mpv_set_property,
                    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int
                ),
                mpv_set_property_string: load_sym!(
                    mpv_set_property_string,
                    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int
                ),
                mpv_get_property: load_sym!(
                    mpv_get_property,
                    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int
                ),
                mpv_get_property_string: load_sym!(
                    mpv_get_property_string,
                    unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char
                ),
                mpv_observe_property: load_sym!(
                    mpv_observe_property,
                    unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int) -> c_int
                ),
                mpv_command_async: load_sym!(
                    mpv_command_async,
                    unsafe extern "C" fn(*mut c_void, u64, *const *const c_char) -> c_int
                ),
                _lib: lib,
            })
        }
    }

    pub unsafe fn set_option(&self, handle: *mut c_void, name: &str, value: &str) -> c_int {
        let Ok(k) = CString::new(name) else { return -1; };
        let Ok(v) = CString::new(value) else { return -1; };
        unsafe { (self.mpv_set_option_string)(handle, k.as_ptr(), v.as_ptr()) }
    }

    pub unsafe fn set_option_i64(&self, handle: *mut c_void, name: &str, mut value: i64) -> c_int {
        let Ok(k) = CString::new(name) else { return -1; };
        unsafe {
            (self.mpv_set_option)(
                handle,
                k.as_ptr(),
                MPV_FORMAT_INT64,
                &mut value as *mut i64 as *mut c_void,
            )
        }
    }

    pub unsafe fn observe(&self, handle: *mut c_void, userdata: u64, name: &str, format: c_int) {
        if let Ok(k) = CString::new(name) {
            unsafe { (self.mpv_observe_property)(handle, userdata, k.as_ptr(), format) };
        }
    }

    pub unsafe fn command(&self, handle: *mut c_void, args: &[&str]) {
        let c_args: Vec<CString> = args.iter().filter_map(|s| CString::new(*s).ok()).collect();
        if c_args.len() != args.len() {
            return;
        }
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe { (self.mpv_command_async)(handle, 0, ptrs.as_ptr()) };
    }

    pub unsafe fn set_prop_string(&self, handle: *mut c_void, name: &str, value: &str) {
        if let (Ok(k), Ok(v)) = (CString::new(name), CString::new(value)) {
            unsafe { (self.mpv_set_property_string)(handle, k.as_ptr(), v.as_ptr()) };
        }
    }

    pub unsafe fn set_prop_double(&self, handle: *mut c_void, name: &str, mut value: f64) {
        if let Ok(k) = CString::new(name) {
            unsafe {
                (self.mpv_set_property)(
                    handle,
                    k.as_ptr(),
                    MPV_FORMAT_DOUBLE,
                    &mut value as *mut f64 as *mut c_void,
                );
            }
        }
    }

    pub unsafe fn set_prop_flag(&self, handle: *mut c_void, name: &str, flag: bool) {
        if let Ok(k) = CString::new(name) {
            let mut val: c_int = if flag { 1 } else { 0 };
            unsafe {
                (self.mpv_set_property)(
                    handle,
                    k.as_ptr(),
                    MPV_FORMAT_FLAG,
                    &mut val as *mut c_int as *mut c_void,
                );
            }
        }
    }

    pub unsafe fn get_prop_string(&self, handle: *mut c_void, name: &str) -> Option<String> {
        let k = CString::new(name).ok()?;
        let ptr = unsafe { (self.mpv_get_property_string)(handle, k.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        let s = unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() };
        unsafe { (self.mpv_free)(ptr as *mut c_void) };
        Some(s)
    }

    pub unsafe fn get_prop_double(&self, handle: *mut c_void, name: &str) -> Option<f64> {
        let k = CString::new(name).ok()?;
        let mut val: f64 = 0.0;
        let err = unsafe {
            (self.mpv_get_property)(
                handle,
                k.as_ptr(),
                MPV_FORMAT_DOUBLE,
                &mut val as *mut f64 as *mut c_void,
            )
        };
        if err >= 0 { Some(val) } else { None }
    }

    pub unsafe fn get_prop_i64(&self, handle: *mut c_void, name: &str) -> Option<i64> {
        let k = CString::new(name).ok()?;
        let mut val: i64 = 0;
        let err = unsafe {
            (self.mpv_get_property)(
                handle,
                k.as_ptr(),
                MPV_FORMAT_INT64,
                &mut val as *mut i64 as *mut c_void,
            )
        };
        if err >= 0 { Some(val) } else { None }
    }

    pub unsafe fn error_string(&self, err: c_int) -> String {
        let ptr = unsafe { (self.mpv_error_string)(err) };
        if ptr.is_null() {
            return format!("mpv error {err}");
        }
        unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
    }
}
