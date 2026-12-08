//! Cross-platform native video host abstraction + Windows zero-copy `vo=gpu-next` backdrop host.
//!
//! Architecture on Windows 11:
//! - The main GPUI window uses `WindowBackgroundAppearance::Transparent` (DirectComposition D3D11 SwapChain)
//!   and stays on top to handle ALL user input (clicks, keyboard, drag-and-drop, focus, taskbar, 120fps UI).
//! - Immediately underneath it in Z-order sits a lightweight borderless Win32 backdrop window (`video_hwnd`)
//!   that hosts `libmpv` directly via `--wid=<video_hwnd>` with `vo=gpu-next` + `hwdec=d3d11va` (true zero-copy
//!   GPU-to-GPU rendering, native HDR10 passthrough, libplacebo tone-mapping, and GLSL shaders).
//! - A `SetWindowSubclass` hook on the GPUI HWND synchronizes position, size, minimize/restore, fullscreen,
//!   and Z-order in the exact same Win32 message tick (0-frame lag).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[cfg(target_os = "windows")]
use windows_sys::Win32::{
    Foundation::{FILETIME, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{BLACK_BRUSH, ClientToScreen, GetStockObject},
    System::{
        LibraryLoader::GetModuleHandleW,
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
            GetClientRect, IsIconic, IsWindowVisible, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
            SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WM_ACTIVATE, WM_DESTROY,
            WM_EXITSIZEMOVE, WM_MOVE, WM_SHOWWINDOW, WM_SIZE, WM_WINDOWPOSCHANGED, WNDCLASSW,
            WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_NOPARENTNOTIFY, WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
};

const SUBCLASS_ID: usize = 0x5645_4C4F; // "VELO"

#[cfg(target_os = "windows")]
struct SubclassState {
    video_hwnd: HWND,
    visible: Arc<AtomicBool>,
}

/// Platform-abstracted native video surface host (Windows D3D11 today; macOS Metal / Linux Vulkan ready).
pub struct NativeVideoHost {
    #[cfg(target_os = "windows")]
    gpui_hwnd: HWND,
    #[cfg(target_os = "windows")]
    video_hwnd: HWND,
    visible: Arc<AtomicBool>,
    #[cfg(target_os = "windows")]
    subclass_state_ptr: *mut SubclassState,
}

unsafe impl Send for NativeVideoHost {}
unsafe impl Sync for NativeVideoHost {}

impl NativeVideoHost {
    /// Creates a zero-copy native backdrop window synced 1:1 underneath the given GPUI window handle.
    #[cfg(target_os = "windows")]
    pub fn attach_to_gpui_window(gpui_hwnd_raw: isize) -> Result<Self, String> {
        let gpui_hwnd = gpui_hwnd_raw as HWND;
        if gpui_hwnd.is_null() {
            return Err("Invalid GPUI HWND (null)".into());
        }

        let visible = Arc::new(AtomicBool::new(false));

        let video_hwnd = unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null());
            let class_name: Vec<u16> = "VeloMpvVideoBackdrop\0".encode_utf16().collect();

            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(video_backdrop_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: GetStockObject(BLACK_BRUSH),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            let _ = RegisterClassW(&wc);

            let (x, y, w, h) = query_client_screen_rect(gpui_hwnd);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOPARENTNOTIFY,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_POPUP | WS_CLIPSIBLINGS,
                x,
                y,
                w.max(160),
                h.max(90),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return Err("CreateWindowExW failed for VeloMpvVideoBackdrop".into());
            }
            ShowWindow(hwnd, SW_HIDE);
            hwnd
        };

        let state = Box::new(SubclassState {
            video_hwnd,
            visible: visible.clone(),
        });
        let state_ptr = Box::into_raw(state);

        let ok = unsafe {
            SetWindowSubclass(
                gpui_hwnd,
                Some(gpui_sync_subclass_proc),
                SUBCLASS_ID,
                state_ptr as usize,
            )
        };
        if ok == 0 {
            unsafe {
                let _ = Box::from_raw(state_ptr);
                DestroyWindow(video_hwnd);
            }
            return Err("SetWindowSubclass failed on GPUI window".into());
        }

        Ok(Self {
            gpui_hwnd,
            video_hwnd,
            visible,
            subclass_state_ptr: state_ptr,
        })
    }

    /// Raw window handle value suitable for `libmpv`'s `wid` option.
    pub fn wid(&self) -> i64 {
        #[cfg(target_os = "windows")]
        {
            self.video_hwnd as isize as i64
        }
        #[cfg(not(target_os = "windows"))]
        {
            0
        }
    }

    /// Show or hide the video backdrop (hidden on Welcome screen, shown during active playback).
    pub fn set_visible(&self, show: bool) {
        let prev = self.visible.swap(show, Ordering::SeqCst);
        #[cfg(target_os = "windows")]
        if prev != show || show {
            unsafe { sync_video_backdrop(self.gpui_hwnd, self.video_hwnd, show) };
        }
    }

    /// Force an immediate geometry & Z-order sync (e.g. after toggling fullscreen).
    pub fn sync_now(&self) {
        let show = self.visible.load(Ordering::SeqCst);
        #[cfg(target_os = "windows")]
        unsafe {
            sync_video_backdrop(self.gpui_hwnd, self.video_hwnd, show);
        }
    }
}

impl Drop for NativeVideoHost {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        unsafe {
            let _ = RemoveWindowSubclass(self.gpui_hwnd, Some(gpui_sync_subclass_proc), SUBCLASS_ID);
            if !self.video_hwnd.is_null() {
                DestroyWindow(self.video_hwnd);
            }
            if !self.subclass_state_ptr.is_null() {
                let _ = Box::from_raw(self.subclass_state_ptr);
                self.subclass_state_ptr = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(target_os = "windows")]
unsafe fn query_client_screen_rect(hwnd: HWND) -> (i32, i32, i32, i32) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe { GetClientRect(hwnd, &mut rc) };
    let mut tl = POINT {
        x: rc.left,
        y: rc.top,
    };
    unsafe { ClientToScreen(hwnd, &mut tl) };
    let w = (rc.right - rc.left).max(0);
    let h = (rc.bottom - rc.top).max(0);
    (tl.x, tl.y, w, h)
}

#[cfg(target_os = "windows")]
unsafe fn sync_video_backdrop(gpui_hwnd: HWND, video_hwnd: HWND, visible: bool) {
    if gpui_hwnd.is_null() || video_hwnd.is_null() {
        return;
    }
    let gpui_visible = unsafe { IsWindowVisible(gpui_hwnd) != 0 };
    let gpui_minimized = unsafe { IsIconic(gpui_hwnd) != 0 };

    if !visible || !gpui_visible || gpui_minimized {
        unsafe { ShowWindow(video_hwnd, SW_HIDE) };
        return;
    }

    let (x, y, w, h) = unsafe { query_client_screen_rect(gpui_hwnd) };
    if w <= 0 || h <= 0 {
        unsafe { ShowWindow(video_hwnd, SW_HIDE) };
        return;
    }

    // Place video_hwnd immediately BELOW gpui_hwnd in Z-order with zero focus stealing!
    unsafe {
        if IsWindowVisible(video_hwnd) == 0 {
            ShowWindow(video_hwnd, SW_SHOWNOACTIVATE);
        }
        SetWindowPos(
            video_hwnd,
            gpui_hwnd,
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn video_backdrop_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn gpui_sync_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid_subclass: usize,
    ref_data: usize,
) -> LRESULT {
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if ref_data != 0 {
        let state = unsafe { &*(ref_data as *const SubclassState) };
        match msg {
            WM_WINDOWPOSCHANGED | WM_SIZE | WM_MOVE | WM_SHOWWINDOW | WM_ACTIVATE
            | WM_EXITSIZEMOVE => {
                let show = state.visible.load(Ordering::Relaxed);
                unsafe { sync_video_backdrop(hwnd, state.video_hwnd, show) };
            }
            WM_DESTROY => {
                unsafe { ShowWindow(state.video_hwnd, SW_HIDE) };
            }
            _ => {}
        }
    }
    result
}

/// Lightweight process resource sampler (CPU % and Working Set MB) for live `Stats for Nerds`.
pub struct ProcessMetricsSampler {
    last_wall: std::time::Instant,
    last_cpu_100ns: u64,
    cpu_cores: f64,
}

impl ProcessMetricsSampler {
    pub fn new() -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get() as f64)
            .unwrap_or(1.0);
        Self {
            last_wall: std::time::Instant::now(),
            last_cpu_100ns: Self::read_cpu_100ns(),
            cpu_cores: cores,
        }
    }

    pub fn sample(&mut self) -> (f32, f32) {
        let now = std::time::Instant::now();
        let elapsed_secs = now.duration_since(self.last_wall).as_secs_f64();
        let cur_cpu = Self::read_cpu_100ns();
        let cpu_pct = if elapsed_secs > 0.05 && cur_cpu >= self.last_cpu_100ns {
            let delta_secs = (cur_cpu - self.last_cpu_100ns) as f64 / 10_000_000.0;
            ((delta_secs / (elapsed_secs * self.cpu_cores)) * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };
        self.last_wall = now;
        self.last_cpu_100ns = cur_cpu;

        let ram_mb = Self::read_working_set_mb();
        (cpu_pct, ram_mb)
    }

    #[cfg(target_os = "windows")]
    fn read_cpu_100ns() -> u64 {
        unsafe {
            let mut creation = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let mut exit = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let mut kernel = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let mut user = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            if GetProcessTimes(GetCurrentProcess(), &mut creation, &mut exit, &mut kernel, &mut user) != 0 {
                let k = ((kernel.dwHighDateTime as u64) << 32) | (kernel.dwLowDateTime as u64);
                let u = ((user.dwHighDateTime as u64) << 32) | (user.dwLowDateTime as u64);
                return k + u;
            }
            0
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn read_cpu_100ns() -> u64 {
        0
    }

    #[cfg(target_os = "windows")]
    fn read_working_set_mb() -> f32 {
        unsafe {
            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
                return (pmc.WorkingSetSize as f64 / (1024.0 * 1024.0)) as f32;
            }
            0.0
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn read_working_set_mb() -> f32 {
        0.0
    }
}
