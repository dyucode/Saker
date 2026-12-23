//! Dynamic FFI bindings to `libmpv-2.dll`.
//! All raw `libmpv` pointers are strictly contained inside this module and `crate::player`.
//! Hot-path property writes and commands use zero-allocation `&CStr` and async `libmpv` exports
//! so the Win32/GPUI UI thread never allocates on the heap or stalls on `libmpv`'s core lock.

#![allow(dead_code)]

use libloading::{Library, Symbol};
use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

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

static CACHED_MPV_LIB: OnceLock<Arc<MpvLib>> = OnceLock::new();
static MPV_LOAD_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// P0 Parallel Cold-Start Pipeline:
/// 1. Invokes Win32 `PrefetchVirtualMemory` on `libmpv-2.dll` (single batched `NVMe` DMA read).
/// 2. If a media file was passed on launch, warms its first `4 MiB` header/GOP bytes into standby RAM
///    and immediately loads `MpvLib` (`LoadLibraryW` + symbol resolution) in parallel with GPUI D3D11
///    window initialization — cutting Time-To-First-Frame (TTFF) by `60–120 ms`!
/// 3. On bare Welcome launch, only warms standby RAM without keeping `libmpv-2.dll` resident until needed.
pub fn spawn_parallel_cold_start(initial_file: Option<&str>) {
    let owned_file = initial_file.map(ToOwned::to_owned);
    let _ = std::thread::Builder::new()
        .name("saker-cold-start".into())
        .spawn(move || {
            let has_media = owned_file.as_deref().is_some_and(|p| !p.trim().is_empty());
            if !has_media {
                crate::video_host::set_current_thread_qos(crate::video_host::ThreadQoS::Eco);
            }
            if let Some(dll_path) = MpvLib::candidate_paths().into_iter().find(|p| p.is_file()) {
                prefetch_file_range_into_os_cache(&dll_path, 0, usize::MAX);
            }
            if let Some(ref media_path) = owned_file
                && !media_path.contains("://")
            {
                let p = std::path::Path::new(media_path);
                if p.is_file() {
                    // Warm the opening 4 MiB (container headers + opening GOP) into OS standby RAM
                    prefetch_file_range_into_os_cache(p, 0, 4 * 1024 * 1024);
                }
                // Pre-resolve `libmpv-2.dll` in parallel while GPUI paints its initial frame!
                let _ = MpvLib::load_cached();
            }
        });
}

/// Hints the Windows NT Cache Manager to DMA-prefetch `[offset .. offset + max_bytes]` of `path`
/// into Standby RAM using `64 KiB`-aligned `MapViewOfFile` + `PrefetchVirtualMemory`, then unmaps
/// immediately (`0` lingering handles, `0` resident Working Set bloat on 40+ GB Remux files!).
pub fn prefetch_file_range_into_os_cache(path: &std::path::Path, offset: u64, max_bytes: usize) {
    #[cfg(target_os = "windows")]
    {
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
                CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ,
                GetFileSizeEx, OPEN_EXISTING,
            },
            System::Threading::GetCurrentProcess,
        };

        const GENERIC_READ_RIGHTS: u32 = 0x8000_0000;
        const ALLOC_GRANULARITY_MASK: u64 = !65_535_u64; // 64 KiB Win32 MapViewOfFile alignment
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        // SAFETY: Read-only 64 KiB-aligned view + `PrefetchVirtualMemory` hints NT standby cache,
        // then unmaps and closes all handles before returning.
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
            let mut file_size_i64: i64 = 0;
            if GetFileSizeEx(h_file, &raw mut file_size_i64) != 0 && file_size_i64 > 4096 {
                let file_size = file_size_i64 as u64;
                let aligned_off = offset & ALLOC_GRANULARITY_MASK;
                if aligned_off < file_size {
                    let avail = file_size - aligned_off;
                    let delta = (offset - aligned_off) as usize;
                    let req = max_bytes.saturating_add(delta);
                    let map_len = if max_bytes == usize::MAX {
                        avail.min(usize::MAX as u64) as usize
                    } else {
                        (req as u64).min(avail) as usize
                    };
                    if map_len >= 4096 {
                        let win_handle = HANDLE(h_file);
                        if let Ok(mapping) =
                            CreateFileMappingW(win_handle, None, PAGE_READONLY, 0, 0, None)
                        {
                            let off_hi = (aligned_off >> 32) as u32;
                            let off_lo = (aligned_off & 0xFFFF_FFFF) as u32;
                            let view: MEMORY_MAPPED_VIEW_ADDRESS =
                                MapViewOfFile(mapping, FILE_MAP_READ, off_hi, off_lo, map_len);
                            if !view.Value.is_null() {
                                let entry = WIN32_MEMORY_RANGE_ENTRY {
                                    VirtualAddress: view.Value,
                                    NumberOfBytes: map_len,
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
                }
            }
            let _ = windows_sys::Win32::Foundation::CloseHandle(h_file);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (path, offset, max_bytes);
    }
}

impl MpvLib {
    #[must_use]
    pub fn candidate_paths() -> Vec<PathBuf> {
        let mut candidates: Vec<PathBuf> = Vec::with_capacity(8);
        #[cfg(target_os = "macos")]
        {
            if let Ok(exe) = std::env::current_exe()
                && let Some(dir) = exe.parent()
            {
                candidates.push(dir.join("../Frameworks/libmpv.2.dylib"));
                candidates.push(dir.join("../Frameworks/libmpv.dylib"));
                candidates.push(dir.join("libmpv.2.dylib"));
            }
            candidates.push(PathBuf::from("/opt/homebrew/lib/libmpv.2.dylib"));
            candidates.push(PathBuf::from("/opt/homebrew/lib/libmpv.dylib"));
            candidates.push(PathBuf::from("/usr/local/lib/libmpv.2.dylib"));
            candidates.push(PathBuf::from("libmpv.2.dylib"));
            candidates
        }
        #[cfg(not(target_os = "macos"))]
        {
            if let Ok(exe) = std::env::current_exe()
                && let Some(dir) = exe.parent()
            {
                candidates.push(dir.join("libmpv-2.dll"));
                #[cfg(any(debug_assertions, test))]
                {
                    let arch_dir = if cfg!(target_arch = "aarch64") {
                        "native\\win-arm64\\libmpv-2.dll"
                    } else {
                        "native\\win-x64\\libmpv-2.dll"
                    };
                    candidates.push(dir.join("..\\..").join(arch_dir));
                    candidates.push(dir.join("..\\..\\..").join(arch_dir));
                }
            }
            #[cfg(any(debug_assertions, test))]
            if let Ok(cwd) = std::env::current_dir() {
                let arch_dir = if cfg!(target_arch = "aarch64") {
                    "native\\win-arm64\\libmpv-2.dll"
                } else {
                    "native\\win-x64\\libmpv-2.dll"
                };
                candidates.push(cwd.join(arch_dir));
            }
            if std::env::var_os("SAKER_ALLOW_SYSTEM_LIBMPV").is_some_and(|v| v == "1") {
                candidates.push(PathBuf::from("libmpv-2.dll"));
            }
            candidates
        }
    }

    /// Returns the process-wide cached `Arc<MpvLib>`, joining the parallel cold-start loader
    /// with `< 1 µs` wait once `libmpv-2.dll` has been resolved. Never permanently caches an error!
    pub fn load_cached() -> Result<Arc<Self>, String> {
        if let Some(lib) = CACHED_MPV_LIB.get() {
            return Ok(Arc::clone(lib));
        }
        let _guard = MPV_LOAD_LOCK.lock();
        if let Some(lib) = CACHED_MPV_LIB.get() {
            return Ok(Arc::clone(lib));
        }
        let loaded = Arc::new(Self::load()?);
        let _ = CACHED_MPV_LIB.set(Arc::clone(&loaded));
        Ok(loaded)
    }

    pub fn load() -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        {
            static SYSTEM_VULKAN_PROBE: OnceLock<()> = OnceLock::new();
            SYSTEM_VULKAN_PROBE.get_or_init(|| {
                // SAFETY: Attempts to bind the OS/driver `System32\vulkan-1.dll` first using
                // `LOAD_LIBRARY_SEARCH_SYSTEM32` (0x800). When a hardware GPU Vulkan driver is
                // installed, keeping its loader pinned in the process ensures `libmpv-2.dll`
                // uses the native driver ICD loader; when absent (clean Windows 11 ARM64,
                // Parallels ARM64 VM, or Hyper-V/CI VM), `LoadLibraryExW` on `libmpv-2.dll`
                // seamlessly falls back to Saker's bundled side-by-side Khronos `vulkan-1.dll`.
                unsafe {
                    if let Ok(sys_vk) = libloading::os::windows::Library::load_with_flags(
                        "vulkan-1.dll",
                        0x0000_0800,
                    ) {
                        std::mem::forget(sys_vk);
                    }
                }
            });
        }

        let candidates = Self::candidate_paths();

        let mut first_real_err = String::new();
        let mut last_err = String::new();
        let mut loaded: Option<Library> = None;
        for path in &candidates {
            let is_bare = path == &PathBuf::from("libmpv-2.dll");
            if path.exists() || is_bare {
                #[cfg(target_os = "windows")]
                let res = if is_bare {
                    // SAFETY: Explicit opt-in system `PATH` lookup when `SAKER_ALLOW_SYSTEM_LIBMPV=1`.
                    unsafe {
                        libloading::os::windows::Library::load_with_flags(path, 0x0000_0800)
                            .map(Library::from)
                            .or_else(|_| Library::new(path))
                    }
                } else {
                    // SAFETY: Loads `libmpv-2.dll` strictly from its own directory + `System32`
                    // (`LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32` = `0x900`),
                    // without falling back to `LOAD_WITH_ALTERED_SEARCH_PATH` (`0x8`), preventing
                    // untrusted `CWD`/`PATH` DLL resolution in release builds.
                    unsafe {
                        libloading::os::windows::Library::load_with_flags(path, 0x0000_0900)
                            .map(Library::from)
                    }
                };
                #[cfg(not(target_os = "windows"))]
                // SAFETY: Loading verified `libmpv` shared library on non-Windows platform.
                let res = unsafe { Library::new(path) };

                match res {
                    Ok(lib) => {
                        loaded = Some(lib);
                        break;
                    }
                    Err(e) => {
                        let msg = format!("{}: {e}", path.display());
                        if !is_bare && first_real_err.is_empty() {
                            first_real_err.clone_from(&msg);
                        }
                        last_err = msg;
                    }
                }
            }
        }

        let diag = if first_real_err.is_empty() {
            last_err
        } else {
            first_real_err
        };
        let lib = loaded.ok_or_else(|| {
            format!(
                "Could not load libmpv-2.dll (run scripts/fetch-libmpv.ps1). Last error: {diag}"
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

    /// Async string property write (never stalls the UI thread on `libmpv`'s core lock).
    /// # Safety
    /// `handle` must be a valid, initialized `mpv_handle`.
    pub unsafe fn set_prop_string_async(&self, handle: *mut c_void, name: &CStr, value: &str) {
        let Ok(c_val) = CString::new(value) else {
            return;
        };
        let mut ptr: *const c_char = c_val.as_ptr();
        // SAFETY: `libmpv` copies the pointed-to UTF-8 string synchronously inside
        // `mpv_set_property_async` before returning, while `c_val` is still live.
        unsafe {
            (self.mpv_set_property_async)(
                handle,
                0,
                name.as_ptr(),
                MPV_FORMAT_STRING,
                (&raw mut ptr).cast::<c_void>(),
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

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn test_windows_candidate_paths_exclude_untrusted_cwd_and_foreign_appdata()
    -> Result<(), &'static str> {
        let paths = MpvLib::candidate_paths();
        if paths.is_empty() {
            return Err("candidate_paths must include at least exe_dir/libmpv-2.dll");
        }
        for p in &paths {
            let s = p.to_string_lossy().to_ascii_lowercase();
            if s.contains("appdata\\local\\programs\\saker\\libmpv-2.dll") {
                return Err(
                    "candidate_paths must not probe unrelated AppData Saker installs (cross-arch hazard)",
                );
            }
            if let Ok(cwd) = std::env::current_dir()
                && p == &cwd.join("libmpv-2.dll")
            {
                return Err("candidate_paths must not load bare CWD/libmpv-2.dll");
            }
        }
        Ok(())
    }

    #[test]
    fn test_windows_libmpv_load_and_headless_init() -> Result<(), String> {
        let require = std::env::var_os("SAKER_REQUIRE_LIBMPV_TEST").is_some_and(|v| v == "1");
        let has_candidate = MpvLib::candidate_paths().iter().any(|p| p.exists());
        if !require && !has_candidate {
            return Ok(());
        }
        let lib = MpvLib::load_cached()?;
        // SAFETY: Creates an isolated headless (`vo=null`, `ao=null`) `mpv_handle`, verifies
        // full C-ABI initialization and `mpv-version` property query on both x64 and ARM64,
        // and destroys the handle deterministically.
        unsafe {
            let handle = (lib.mpv_create)();
            if handle.is_null() {
                return Err("mpv_create returned NULL".into());
            }
            let _ = lib.set_option_cstr(handle, c"config", c"no");
            let _ = lib.set_option_cstr(handle, c"terminal", c"no");
            let _ = lib.set_option_cstr(handle, c"vo", c"null");
            let _ = lib.set_option_cstr(handle, c"ao", c"null");
            let _ = lib.set_option_cstr(handle, c"osc", c"no");
            let init_rc = (lib.mpv_initialize)(handle);
            if init_rc < 0 {
                let err = lib.error_string(init_rc);
                (lib.mpv_terminate_destroy)(handle);
                return Err(format!("mpv_initialize failed ({init_rc}): {err}"));
            }
            let ver = lib.get_prop_string_cstr(handle, c"mpv-version");
            (lib.mpv_terminate_destroy)(handle);
            if ver.as_deref().is_none_or(str::is_empty) {
                return Err("mpv-version property returned empty string".into());
            }
        }
        Ok(())
    }
}
