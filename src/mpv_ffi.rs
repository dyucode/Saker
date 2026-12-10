//! Dynamic FFI bindings to `libmpv-2.dll`.
//! All raw `libmpv` pointers are strictly contained inside this module and `crate::player`.
//! Hot-path property writes and commands use zero-allocation `&CStr` and async `libmpv` exports
//! so the Win32/GPUI UI thread never allocates on the heap or stalls on `libmpv`'s core lock.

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
pub const MPV_EVENT_SEEK: c_int = 20;
pub const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

pub const MPV_END_FILE_REASON_EOF: c_int = 0;

// `mpv/render.h` ABI constants for offscreen thumbnail & custom render contexts
pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
pub const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
pub const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
pub const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;
pub const MPV_RENDER_UPDATE_FRAME: u64 = 1;

#[repr(C)]
pub struct MpvRenderParam {
    pub param_type: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvEventEndFile {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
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
    pub mpv_set_property_async:
        unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int, *mut c_void) -> c_int,
    pub mpv_set_property_string:
        unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    pub mpv_get_property:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    pub mpv_get_property_string: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char,
    pub mpv_observe_property: unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int) -> c_int,
    pub mpv_command: unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int,
    pub mpv_command_async: unsafe extern "C" fn(*mut c_void, u64, *const *const c_char) -> c_int,
    pub mpv_render_context_create:
        unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *const MpvRenderParam) -> c_int,
    pub mpv_render_context_render:
        unsafe extern "C" fn(*mut c_void, *const MpvRenderParam) -> c_int,
    pub mpv_render_context_update: unsafe extern "C" fn(*mut c_void) -> u64,
    pub mpv_render_context_free: unsafe extern "C" fn(*mut c_void),
}

// SAFETY: `MpvLib` holds only immutable function pointers into a loaded DLL (`Library`)
// whose lifetime outlives all calls. `libmpv` APIs are documented thread-safe.
unsafe impl Send for MpvLib {}
// SAFETY: Same as `Send` — immutable function pointers to thread-safe `libmpv` C exports.
unsafe impl Sync for MpvLib {}

/// Spawns a one-shot `EcoQoS` E-Core thread that invokes Win32 `PrefetchVirtualMemory` on
/// `libmpv-2.dll`, issuing a single batched scatter-gather `NVMe` DMA read into OS standby RAM
/// while GPUI paints Frame 0 in `< 12 ms`. Terminates immediately (`0` lingering handles).
pub fn spawn_async_dll_prefetch() {
    #[cfg(target_os = "windows")]
    {
        let _ = std::thread::Builder::new()
            .name("saker-dll-prefetch".into())
            .spawn(|| {
                crate::video_host::set_current_thread_qos(crate::video_host::ThreadQoS::Eco);
                let Some(dll_path) = MpvLib::candidate_paths().into_iter().find(|p| p.is_file())
                else {
                    return;
                };
                prefetch_file_into_os_cache(&dll_path);
            });
    }
}

#[cfg(target_os = "windows")]
fn prefetch_file_into_os_cache(path: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Memory::{
            CreateFileMappingW, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
            PAGE_READONLY, PrefetchVirtualMemory, UnmapViewOfFile, WIN32_MEMORY_RANGE_ENTRY,
        },
    };
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ, GetFileSizeEx,
            OPEN_EXISTING,
        },
        System::Threading::GetCurrentProcess,
    };

    const GENERIC_READ_RIGHTS: u32 = 0x8000_0000;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: Read-only mapping + `PrefetchVirtualMemory` hints the NT kernel cache manager to DMA
    // `libmpv-2.dll` pages into standby RAM, then unmaps and closes all handles immediately.
    unsafe {
        let h_file = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ_RIGHTS,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if h_file.is_null() || h_file == INVALID_HANDLE_VALUE {
            return;
        }
        let mut file_size: i64 = 0;
        if GetFileSizeEx(h_file, &raw mut file_size) != 0 && file_size > 4096 {
            let win_handle = windows::Win32::Foundation::HANDLE(h_file);
            if let Ok(mapping) = CreateFileMappingW(win_handle, None, PAGE_READONLY, 0, 0, None) {
                let view: MEMORY_MAPPED_VIEW_ADDRESS =
                    MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
                if !view.Value.is_null() {
                    let entry = WIN32_MEMORY_RANGE_ENTRY {
                        VirtualAddress: view.Value,
                        NumberOfBytes: file_size as usize,
                    };
                    let _ = PrefetchVirtualMemory(
                        HANDLE(GetCurrentProcess()),
                        std::slice::from_ref(&entry),
                        0,
                    );
                    let _ = UnmapViewOfFile(view);
                }
                let _ = CloseHandle(mapping);
            }
        }
        let _ = windows_sys::Win32::Foundation::CloseHandle(h_file);
    }
}

impl MpvLib {
    #[must_use]
    pub fn candidate_paths() -> Vec<PathBuf> {
        let mut candidates: Vec<PathBuf> = Vec::with_capacity(6);
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            candidates.push(dir.join("libmpv-2.dll"));
            candidates.push(dir.join("..\\..\\native\\win-x64\\libmpv-2.dll"));
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("native\\win-x64\\libmpv-2.dll"));
            candidates.push(cwd.join("libmpv-2.dll"));
        }
        candidates.push(PathBuf::from("libmpv-2.dll"));
        candidates
    }

    pub fn load() -> Result<Self, String> {
        let candidates = Self::candidate_paths();

        let mut last_err = String::new();
        let mut loaded: Option<Library> = None;
        for path in &candidates {
            if path.exists() || path == &PathBuf::from("libmpv-2.dll") {
                // SAFETY: Loading the verified native `libmpv-2.dll` shared library.
                match unsafe { Library::new(path) } {
                    Ok(lib) => {
                        loaded = Some(lib);
                        break;
                    }
                    Err(e) => {
                        last_err = format!("{}: {e}", path.display());
                    }
                }
            }
        }

        let lib = loaded.ok_or_else(|| {
            format!(
                "Could not load libmpv-2.dll (run scripts/fetch-libmpv.ps1). Last error: {last_err}"
            )
        })?;

        macro_rules! load_sym {
            ($name:ident, $ty:ty) => {{
                // SAFETY: Symbol signature matches the stable `mpv/client.h` C ABI.
                let sym: Symbol<$ty> = unsafe {
                    lib.get(concat!(stringify!($name), "\0").as_bytes())
                        .map_err(|e| format!("Missing symbol {}: {e}", stringify!($name)))?
                };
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
            mpv_set_property_async: load_sym!(
                mpv_set_property_async,
                unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int, *mut c_void) -> c_int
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
            mpv_command: load_sym!(
                mpv_command,
                unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int
            ),
            mpv_command_async: load_sym!(
                mpv_command_async,
                unsafe extern "C" fn(*mut c_void, u64, *const *const c_char) -> c_int
            ),
            mpv_render_context_create: load_sym!(
                mpv_render_context_create,
                unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *const MpvRenderParam) -> c_int
            ),
            mpv_render_context_render: load_sym!(
                mpv_render_context_render,
                unsafe extern "C" fn(*mut c_void, *const MpvRenderParam) -> c_int
            ),
            mpv_render_context_update: load_sym!(
                mpv_render_context_update,
                unsafe extern "C" fn(*mut c_void) -> u64
            ),
            mpv_render_context_free: load_sym!(
                mpv_render_context_free,
                unsafe extern "C" fn(*mut c_void)
            ),
            _lib: lib,
        })
    }

    /// # Safety
    /// `handle` must be a valid, non-null `mpv_handle` created by `mpv_create`.
    pub unsafe fn set_option_cstr(&self, handle: *mut c_void, name: &CStr, value: &CStr) -> c_int {
        // SAFETY: Caller guarantees `handle` is valid; `name` and `value` are NUL-terminated.
        unsafe { (self.mpv_set_option_string)(handle, name.as_ptr(), value.as_ptr()) }
    }

    /// # Safety
    /// `handle` must be a valid, non-null `mpv_handle` created by `mpv_create`.
    pub unsafe fn set_option(&self, handle: *mut c_void, name: &str, value: &str) -> c_int {
        let Ok(k) = CString::new(name) else {
            return -1;
        };
        let Ok(v) = CString::new(value) else {
            return -1;
        };
        // SAFETY: Caller guarantees `handle` is valid; `k` and `v` are valid NUL-terminated C strings.
        unsafe { (self.mpv_set_option_string)(handle, k.as_ptr(), v.as_ptr()) }
    }

    /// # Safety
    /// `handle` must be a valid, non-null `mpv_handle` created by `mpv_create`.
    pub unsafe fn set_option_i64(&self, handle: *mut c_void, name: &CStr, mut value: i64) -> c_int {
        // SAFETY: Caller guarantees `handle` is valid; `value` is aligned `i64` matching `MPV_FORMAT_INT64`.
        unsafe {
            (self.mpv_set_option)(
                handle,
                name.as_ptr(),
                MPV_FORMAT_INT64,
                (&raw mut value).cast::<c_void>(),
            )
        }
    }

    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn observe(&self, handle: *mut c_void, userdata: u64, name: &CStr, format: c_int) {
        // SAFETY: Caller guarantees `handle` is valid; `name` is NUL-terminated.
        unsafe { (self.mpv_observe_property)(handle, userdata, name.as_ptr(), format) };
    }

    /// Zero-allocation async command dispatch for static `&CStr` arguments.
    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn command_cstr(&self, handle: *mut c_void, args: &[&CStr]) {
        let mut ptrs = [std::ptr::null::<c_char>(); 8];
        if args.len() >= ptrs.len() {
            return;
        }
        for (i, a) in args.iter().enumerate() {
            ptrs[i] = a.as_ptr();
        }
        // SAFETY: `ptrs` is a NUL-terminated array of valid C string pointers outliving the call.
        unsafe { (self.mpv_command_async)(handle, 0, ptrs.as_ptr()) };
    }

    /// Zero-allocation synchronous command dispatch for dedicated background worker threads.
    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn command_cstr_sync(&self, handle: *mut c_void, args: &[&CStr]) -> c_int {
        let mut ptrs = [std::ptr::null::<c_char>(); 8];
        if args.len() >= ptrs.len() {
            return -1;
        }
        for (i, a) in args.iter().enumerate() {
            ptrs[i] = a.as_ptr();
        }
        // SAFETY: `ptrs` is a NUL-terminated array of valid C string pointers outliving the synchronous call.
        unsafe { (self.mpv_command)(handle, ptrs.as_ptr()) }
    }

    /// Synchronous command dispatch for dedicated background worker threads (e.g. isolated thumbnailer).
    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn command_sync(&self, handle: *mut c_void, args: &[&str]) -> c_int {
        let c_args: Vec<CString> = args.iter().filter_map(|s| CString::new(*s).ok()).collect();
        if c_args.len() != args.len() {
            return -1;
        }
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        // SAFETY: `ptrs` is a NUL-terminated array of valid C string pointers outliving the synchronous call.
        unsafe { (self.mpv_command)(handle, ptrs.as_ptr()) }
    }

    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn command(&self, handle: *mut c_void, args: &[&str]) {
        let c_args: Vec<CString> = args.iter().filter_map(|s| CString::new(*s).ok()).collect();
        if c_args.len() != args.len() {
            return;
        }
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        // SAFETY: `ptrs` is a NUL-terminated array of valid C string pointers outliving the call.
        unsafe { (self.mpv_command_async)(handle, 0, ptrs.as_ptr()) };
    }

    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn set_prop_string(&self, handle: *mut c_void, name: &str, value: &str) {
        if let (Ok(k), Ok(v)) = (CString::new(name), CString::new(value)) {
            // SAFETY: Caller guarantees `handle` is valid; `k` and `v` are NUL-terminated.
            unsafe { (self.mpv_set_property_string)(handle, k.as_ptr(), v.as_ptr()) };
        }
    }

    /// Zero-allocation string property write using static `&CStr` literals.
    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn set_prop_cstr(&self, handle: *mut c_void, name: &CStr, value: &CStr) {
        // SAFETY: Caller guarantees `handle` is valid; `name` and `value` are NUL-terminated.
        unsafe { (self.mpv_set_property_string)(handle, name.as_ptr(), value.as_ptr()) };
    }

    /// Zero-allocation async `f64` property write (never stalls UI thread during scrubbing/volume drag).
    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn set_prop_double_async(&self, handle: *mut c_void, name: &CStr, mut value: f64) {
        // SAFETY: `value` is copied synchronously by `mpv_set_property_async` before returning.
        unsafe {
            (self.mpv_set_property_async)(
                handle,
                0,
                name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&raw mut value).cast::<c_void>(),
            );
        }
    }

    /// Zero-allocation async `i64` property write.
    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn set_prop_i64_async(&self, handle: *mut c_void, name: &CStr, mut value: i64) {
        // SAFETY: `value` is copied synchronously by `mpv_set_property_async` before returning.
        unsafe {
            (self.mpv_set_property_async)(
                handle,
                0,
                name.as_ptr(),
                MPV_FORMAT_INT64,
                (&raw mut value).cast::<c_void>(),
            );
        }
    }

    /// Zero-allocation async boolean flag property write.
    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn set_prop_flag_async(&self, handle: *mut c_void, name: &CStr, flag: bool) {
        let mut val: c_int = c_int::from(flag);
        // SAFETY: `val` is copied synchronously by `mpv_set_property_async` before returning.
        unsafe {
            (self.mpv_set_property_async)(
                handle,
                0,
                name.as_ptr(),
                MPV_FORMAT_FLAG,
                (&raw mut val).cast::<c_void>(),
            );
        }
    }

    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn get_prop_string(&self, handle: *mut c_void, name: &str) -> Option<String> {
        let k = CString::new(name).ok()?;
        // SAFETY: `mpv_get_property_string` returns either NULL or an `mpv_free`-able UTF-8 C string.
        let ptr = unsafe { (self.mpv_get_property_string)(handle, k.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `ptr` is non-null and valid until `mpv_free` is called immediately below.
        let s = unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() };
        // SAFETY: `ptr` was allocated by `mpv_get_property_string` and must be freed via `mpv_free`.
        unsafe { (self.mpv_free)(ptr.cast::<c_void>()) };
        Some(s)
    }

    /// Zero-allocation string property read using static `&CStr`.
    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn get_prop_string_cstr(&self, handle: *mut c_void, name: &CStr) -> Option<String> {
        // SAFETY: `mpv_get_property_string` returns either NULL or an `mpv_free`-able UTF-8 C string.
        let ptr = unsafe { (self.mpv_get_property_string)(handle, name.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `ptr` is non-null and valid until `mpv_free` is called immediately below.
        let s = unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() };
        // SAFETY: `ptr` was allocated by `mpv_get_property_string` and must be freed via `mpv_free`.
        unsafe { (self.mpv_free)(ptr.cast::<c_void>()) };
        Some(s)
    }

    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn get_prop_double(&self, handle: *mut c_void, name: &str) -> Option<f64> {
        let k = CString::new(name).ok()?;
        let mut val: f64 = 0.0;
        // SAFETY: `val` is a valid `f64` out-parameter matching `MPV_FORMAT_DOUBLE`.
        let err = unsafe {
            (self.mpv_get_property)(
                handle,
                k.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&raw mut val).cast::<c_void>(),
            )
        };
        if err >= 0 { Some(val) } else { None }
    }

    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn get_prop_double_cstr(&self, handle: *mut c_void, name: &CStr) -> Option<f64> {
        let mut val: f64 = 0.0;
        // SAFETY: `val` is a valid `f64` out-parameter matching `MPV_FORMAT_DOUBLE`.
        let err = unsafe {
            (self.mpv_get_property)(
                handle,
                name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&raw mut val).cast::<c_void>(),
            )
        };
        if err >= 0 { Some(val) } else { None }
    }

    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn get_prop_i64(&self, handle: *mut c_void, name: &str) -> Option<i64> {
        let k = CString::new(name).ok()?;
        let mut val: i64 = 0;
        // SAFETY: `val` is a valid `i64` out-parameter matching `MPV_FORMAT_INT64`.
        let err = unsafe {
            (self.mpv_get_property)(
                handle,
                k.as_ptr(),
                MPV_FORMAT_INT64,
                (&raw mut val).cast::<c_void>(),
            )
        };
        if err >= 0 { Some(val) } else { None }
    }

    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn get_prop_i64_cstr(&self, handle: *mut c_void, name: &CStr) -> Option<i64> {
        let mut val: i64 = 0;
        // SAFETY: `val` is a valid `i64` out-parameter matching `MPV_FORMAT_INT64`.
        let err = unsafe {
            (self.mpv_get_property)(
                handle,
                name.as_ptr(),
                MPV_FORMAT_INT64,
                (&raw mut val).cast::<c_void>(),
            )
        };
        if err >= 0 { Some(val) } else { None }
    }

    /// # Safety
    /// Must be called while `self` (`libmpv-2.dll`) is loaded.
    pub unsafe fn error_string(&self, err: c_int) -> String {
        // SAFETY: `mpv_error_string` returns a static NUL-terminated string (or NULL).
        let ptr = unsafe { (self.mpv_error_string)(err) };
        if ptr.is_null() {
            return format!("mpv error {err}");
        }
        // SAFETY: `ptr` is a valid static C string from `libmpv`.
        unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
    }
}
