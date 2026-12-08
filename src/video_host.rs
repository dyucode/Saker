//! Cross-platform native video host abstraction + Windows zero-copy `vo=gpu-next` backdrop host.
//!
//! Extreme-Performance Windows 11 Architecture:
//! - Main GPUI window uses `WindowBackgroundAppearance::Transparent` (DirectComposition D3D11 SwapChain)
//!   and stays on top for all UI, Taskbar/Alt+Tab identity, drag-and-drop, and keyboard focus.
//! - Immediately underneath sits a borderless Win32 backdrop window (`video_hwnd`) hosting `libmpv`
//!   via `--wid=<video_hwnd>` with `vo=gpu-next` + `hwdec=d3d11va` + `d3d11-flip=yes`.
//! - **Hardware MPO / Independent Flip Pass-Through**: When all UI overlays auto-hide during immersive
//!   playback, we shrink the GPUI window's DWM composition region to 1x1 px (`SetWindowRgn`) WITHOUT
//!   hiding the window (so Taskbar icon & keyboard focus are 100% preserved!). Windows DWM then sees
//!   the video SwapChain completely uncovered and promotes it straight to Hardware MPO direct scanout.
//!   The instant the mouse moves or clicks over the video, `video_backdrop_wndproc` restores the full
//!   GPUI region in <0.1ms and wakes the UI.
//! - Includes Windows MMCSS (`AvSetMmThreadCharacteristicsW("Playback")`) and anti-sleep power control.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

#[cfg(target_os = "windows")]
use windows_sys::Win32::{
    Foundation::{FILETIME, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        BLACK_BRUSH, ClientToScreen, CreateRectRgn, GetStockObject, SetWindowRgn,
    },
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW},
        Power::{
            ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        },
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
            GWLP_USERDATA, GetClientRect, GetWindowLongPtrW, IsIconic, IsWindowVisible,
            MA_NOACTIVATE, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
            SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_ACTIVATE, WM_DESTROY,
            WM_EXITSIZEMOVE, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL,
            WM_MOVE, WM_SHOWWINDOW, WM_SIZE, WM_WINDOWPOSCHANGED, WNDCLASSW, WS_CLIPSIBLINGS,
            WS_EX_NOACTIVATE, WS_EX_NOPARENTNOTIFY, WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
};

const SUBCLASS_ID: usize = 0x5645_4C4F; // "VELO"

#[cfg(target_os = "windows")]
struct SharedHostState {
    gpui_hwnd: HWND,
    video_hwnd: HWND,
    visible: AtomicBool,
    mpo_passthrough: AtomicBool,
    wake_requested: AtomicBool,
    click_requested: AtomicBool,
    last_mouse_packed: AtomicI32,
}

/// Platform-abstracted native video surface host (Windows D3D11/MPO today; macOS Metal / Linux Vulkan ready).
pub struct NativeVideoHost {
    #[cfg(target_os = "windows")]
    state: Arc<SharedHostState>,
    #[cfg(target_os = "windows")]
    state_raw: *const SharedHostState,
}

unsafe impl Send for NativeVideoHost {}
unsafe impl Sync for NativeVideoHost {}

impl NativeVideoHost {
    #[cfg(target_os = "windows")]
    pub fn attach_to_gpui_window(gpui_hwnd_raw: isize) -> Result<Self, String> {
        let gpui_hwnd = gpui_hwnd_raw as HWND;
        if gpui_hwnd.is_null() {
            return Err("Invalid GPUI HWND (null)".into());
        }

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

        let state = Arc::new(SharedHostState {
            gpui_hwnd,
            video_hwnd,
            visible: AtomicBool::new(false),
            mpo_passthrough: AtomicBool::new(false),
            wake_requested: AtomicBool::new(false),
            click_requested: AtomicBool::new(false),
            last_mouse_packed: AtomicI32::new(i32::MIN),
        });
        let state_raw = Arc::into_raw(state.clone());

        unsafe {
            SetWindowLongPtrW(video_hwnd, GWLP_USERDATA, state_raw as isize);
        }

        let ok = unsafe {
            SetWindowSubclass(
                gpui_hwnd,
                Some(gpui_sync_subclass_proc),
                SUBCLASS_ID,
                state_raw as usize,
            )
        };
        if ok == 0 {
            unsafe {
                SetWindowLongPtrW(video_hwnd, GWLP_USERDATA, 0);
                let _ = Arc::from_raw(state_raw);
                DestroyWindow(video_hwnd);
            }
            return Err("SetWindowSubclass failed on GPUI window".into());
        }

        Ok(Self { state, state_raw })
    }

    pub fn wid(&self) -> i64 {
        #[cfg(target_os = "windows")]
        {
            self.state.video_hwnd as isize as i64
        }
        #[cfg(not(target_os = "windows"))]
        {
            0
        }
    }

    pub fn set_visible(&self, show: bool) {
        #[cfg(target_os = "windows")]
        {
            let prev = self.state.visible.swap(show, Ordering::SeqCst);
            if !show {
                self.set_mpo_passthrough(false);
            }
            if prev != show || show {
                unsafe { sync_video_backdrop(self.state.gpui_hwnd, self.state.video_hwnd, show) };
            }
        }
    }

    /// Shrinks GPUI's DWM region to 1x1 px during pure immersive playback so Windows DWM promotes
    /// `video_hwnd` straight to Hardware MPO / Independent Flip (0 alpha-blending overhead), while
    /// keeping Taskbar presence and keyboard focus 100% intact.
    pub fn set_mpo_passthrough(&self, enable: bool) {
        #[cfg(target_os = "windows")]
        {
            let prev = self.state.mpo_passthrough.swap(enable, Ordering::SeqCst);
            if prev == enable {
                return;
            }
            unsafe {
                if enable {
                    self.state.last_mouse_packed.store(i32::MIN, Ordering::Relaxed);
                    let rgn = CreateRectRgn(0, 0, 1, 1);
                    if !rgn.is_null() {
                        SetWindowRgn(self.state.gpui_hwnd, rgn, 1);
                    }
                } else {
                    SetWindowRgn(self.state.gpui_hwnd, std::ptr::null_mut(), 1);
                }
            }
        }
    }

    /// Returns `(wake_chrome, toggle_pause)` if user interacted with the raw video surface during MPO mode.
    pub fn poll_wake_events(&self) -> (bool, bool) {
        #[cfg(target_os = "windows")]
        {
            let wake = self.state.wake_requested.swap(false, Ordering::AcqRel);
            let click = self.state.click_requested.swap(false, Ordering::AcqRel);
            (wake, click)
        }
        #[cfg(not(target_os = "windows"))]
        {
            (false, false)
        }
    }

    pub fn sync_now(&self) {
        #[cfg(target_os = "windows")]
        {
            let show = self.state.visible.load(Ordering::SeqCst);
            unsafe {
                sync_video_backdrop(self.state.gpui_hwnd, self.state.video_hwnd, show);
            }
        }
    }
}

impl Drop for NativeVideoHost {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        unsafe {
            SetWindowRgn(self.state.gpui_hwnd, std::ptr::null_mut(), 0);
            let _ = RemoveWindowSubclass(
                self.state.gpui_hwnd,
                Some(gpui_sync_subclass_proc),
                SUBCLASS_ID,
            );
            SetWindowLongPtrW(self.state.video_hwnd, GWLP_USERDATA, 0);
            if !self.state.video_hwnd.is_null() {
                DestroyWindow(self.state.video_hwnd);
            }
            if !self.state_raw.is_null() {
                let _ = Arc::from_raw(self.state_raw);
                self.state_raw = std::ptr::null();
            }
            set_display_keep_awake(false);
        }
    }
}

/// Prevent Windows display sleep during active playback; release immediately when paused/idle.
pub fn set_display_keep_awake(keep_awake: bool) {
    #[cfg(target_os = "windows")]
    unsafe {
        if keep_awake {
            SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
        } else {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

/// Registers the calling thread with Windows Multimedia Class Scheduler Service (MMCSS "Playback")
/// for rock-solid, low-jitter frame pacing even under background system load.
pub struct MmcssGuard {
    #[cfg(target_os = "windows")]
    task_handle: *mut std::ffi::c_void,
    #[cfg(target_os = "windows")]
    revert_fn: Option<unsafe extern "system" fn(*mut std::ffi::c_void) -> i32>,
}

impl MmcssGuard {
    pub fn register_playback() -> Self {
        #[cfg(target_os = "windows")]
        unsafe {
            let dll_name: Vec<u16> = "avrt.dll\0".encode_utf16().collect();
            let hmod = LoadLibraryW(dll_name.as_ptr());
            if hmod.is_null() {
                return Self { task_handle: std::ptr::null_mut(), revert_fn: None };
            }
            let reg_proc = GetProcAddress(hmod, b"AvSetMmThreadCharacteristicsW\0".as_ptr());
            let rev_proc = GetProcAddress(hmod, b"AvRevertMmThreadCharacteristics\0".as_ptr());
            if let (Some(reg), Some(rev)) = (reg_proc, rev_proc) {
                let reg_fn: unsafe extern "system" fn(*const u16, *mut u32) -> *mut std::ffi::c_void =
                    std::mem::transmute(reg);
                let rev_fn: unsafe extern "system" fn(*mut std::ffi::c_void) -> i32 =
                    std::mem::transmute(rev);
                let task_name: Vec<u16> = "Playback\0".encode_utf16().collect();
                let mut task_idx: u32 = 0;
                let handle = reg_fn(task_name.as_ptr(), &mut task_idx);
                return Self {
                    task_handle: handle,
                    revert_fn: Some(rev_fn),
                };
            }
            Self { task_handle: std::ptr::null_mut(), revert_fn: None }
        }
        #[cfg(not(target_os = "windows"))]
        Self {}
    }
}

impl Drop for MmcssGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if !self.task_handle.is_null() {
            if let Some(rev) = self.revert_fn {
                unsafe { rev(self.task_handle) };
            }
        }
    }
}

#[cfg(target_os = "windows")]
unsafe fn query_client_screen_rect(hwnd: HWND) -> (i32, i32, i32, i32) {
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(hwnd, &mut rc) };
    let mut tl = POINT { x: rc.left, y: rc.top };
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
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_MOUSEMOVE => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const SharedHostState;
            if !ptr.is_null() {
                let state = unsafe { &*ptr };
                if state.mpo_passthrough.load(Ordering::Relaxed) {
                    let packed = lparam as i32;
                    let prev = state.last_mouse_packed.swap(packed, Ordering::Relaxed);
                    // Ignore first synthetic WM_MOUSEMOVE; wake immediately on real cursor movement!
                    if prev != i32::MIN && prev != packed {
                        state.mpo_passthrough.store(false, Ordering::SeqCst);
                        unsafe { SetWindowRgn(state.gpui_hwnd, std::ptr::null_mut(), 1) };
                        state.wake_requested.store(true, Ordering::Release);
                    }
                }
            }
        }
        WM_LBUTTONDOWN | WM_MOUSEWHEEL => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const SharedHostState;
            if !ptr.is_null() {
                let state = unsafe { &*ptr };
                if state.mpo_passthrough.swap(false, Ordering::SeqCst) {
                    unsafe { SetWindowRgn(state.gpui_hwnd, std::ptr::null_mut(), 1) };
                }
                state.wake_requested.store(true, Ordering::Release);
                if msg == WM_LBUTTONDOWN {
                    state.click_requested.store(true, Ordering::Release);
                }
            }
        }
        _ => {}
    }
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
        let state = unsafe { &*(ref_data as *const SharedHostState) };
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
