//! Cross-platform native video host abstraction + Windows zero-copy `vo=gpu-next` backdrop host.
//!
//! Extreme-Performance Windows 11 Architecture:
//! - Lazily attached ONLY when media actually opens, so Welcome mode holds zero D3D11 backdrop HWND.
//! - Main GPUI window uses `WindowBackgroundAppearance::Transparent` (`DirectComposition` D3D11 `SwapChain`).
//! - Immediately underneath sits a borderless Win32 backdrop window (`video_hwnd`) hosting `libmpv`
//!   via `--wid=<video_hwnd>` with `vo=gpu-next` + `hwdec=d3d11va` + `d3d11-flip=yes`.
//! - Caches last committed `(x, y, w, h, visible)` so redundant Win32 messages issue ZERO `SetWindowPos` calls.
//! - For audio-only files (MP3/FLAC), `set_visible(false)` hides `video_hwnd` completely so audio runs
//!   with 0% video GPU overhead.
//! - Includes Windows MMCSS (`AvSetMmThreadCharacteristicsW("Playback")`) and anti-sleep power control.

use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(target_os = "windows")]
use windows_sys::Win32::{
    Foundation::{FILETIME, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{BLACK_BRUSH, ClientToScreen, GetStockObject, ScreenToClient},
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW},
        Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
            GetClientRect, GetPropW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, HTCAPTION,
            HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindowVisible, IsZoomed, MA_NOACTIVATE,
            PostMessageW, PostQuitMessage, RegisterClassW, RemovePropW, SC_MOVE, SM_CXSCREEN,
            SM_CYSCREEN, SPI_GETWORKAREA, SW_HIDE, SW_MAXIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
            SetForegroundWindow, SetPropW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
            ShowWindowAsync, SystemParametersInfoW, WM_ACTIVATE, WM_ACTIVATEAPP, WM_CLOSE,
            WM_DESTROY, WM_EXITSIZEMOVE, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
            WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_MOVE, WM_NCDESTROY, WM_NCLBUTTONDOWN,
            WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SHOWWINDOW, WM_SIZE, WM_SYSCOMMAND,
            WM_WINDOWPOSCHANGED, WNDCLASSW, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE,
            WS_EX_NOPARENTNOTIFY, WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
};

const SUBCLASS_ID: usize = 0x5341_4B52; // "SAKR"

#[derive(Clone, Copy, Debug)]
pub enum WakeSignal {
    StateChanged,
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct CachedBackdropGeom {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    shown: bool,
}

#[cfg(target_os = "windows")]
struct SharedHostState {
    gpui_hwnd: HWND,
    video_hwnd: HWND,
    visible: AtomicBool,
    cached_geom: Mutex<CachedBackdropGeom>,
    saved_normal_rect: Mutex<Option<RECT>>,
}

#[cfg(target_os = "windows")]
// SAFETY: Win32 HWNDs are thread-safe handles when used with `SetWindowPos`/`ShowWindow`;
// all mutable fields inside `SharedHostState` use atomics or `Mutex`.
unsafe impl Send for SharedHostState {}

#[cfg(target_os = "windows")]
// SAFETY: Same as `Send`.
unsafe impl Sync for SharedHostState {}

pub struct NativeVideoHost {
    #[cfg(target_os = "windows")]
    state: Arc<SharedHostState>,
    #[cfg(target_os = "windows")]
    state_raw: *const SharedHostState,
}

// SAFETY: `NativeVideoHost` wraps synchronized `Arc<SharedHostState>`.
unsafe impl Send for NativeVideoHost {}
// SAFETY: Same as `Send`.
unsafe impl Sync for NativeVideoHost {}

impl NativeVideoHost {
    #[cfg(target_os = "windows")]
    pub fn attach_to_gpui_window(gpui_hwnd_raw: isize) -> Result<Self, String> {
        let gpui_hwnd = gpui_hwnd_raw as HWND;
        if gpui_hwnd.is_null() {
            return Err("Invalid GPUI HWND (null)".into());
        }

        // SAFETY: Standard Win32 window class registration and borderless popup backdrop creation.
        let video_hwnd = unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null());
            let class_name: Vec<u16> = "SakerVideoBackdrop\0".encode_utf16().collect();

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
            let _ = RegisterClassW(&raw const wc);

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
                return Err("CreateWindowExW failed for SakerVideoBackdrop".into());
            }
            ShowWindow(hwnd, SW_HIDE);
            hwnd
        };

        let state = Arc::new(SharedHostState {
            gpui_hwnd,
            video_hwnd,
            visible: AtomicBool::new(false),
            cached_geom: Mutex::new(CachedBackdropGeom::default()),
            saved_normal_rect: Mutex::new(None),
        });
        let state_raw = Arc::into_raw(state.clone());

        // SAFETY: `state_raw` stays alive until `Drop` clears `GWLP_USERDATA` and unhooks the subclass.
        unsafe {
            SetWindowLongPtrW(video_hwnd, GWLP_USERDATA, state_raw as isize);
        }

        // SAFETY: `gpui_hwnd` is valid on the UI thread; `state_raw` outlives the subclass hook.
        let ok = unsafe {
            SetWindowSubclass(
                gpui_hwnd,
                Some(gpui_sync_subclass_proc),
                SUBCLASS_ID,
                state_raw as usize,
            )
        };
        if ok == 0 {
            // SAFETY: Clean up raw Arc pointer and backdrop HWND on subclass registration failure.
            unsafe {
                SetWindowLongPtrW(video_hwnd, GWLP_USERDATA, 0);
                let _ = Arc::from_raw(state_raw);
                DestroyWindow(video_hwnd);
            }
            return Err("SetWindowSubclass failed on GPUI window".into());
        }

        Ok(Self { state, state_raw })
    }

    #[must_use]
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
            if prev != show || show {
                // SAFETY: Both HWNDs are owned by this process and valid until `Drop`.
                unsafe { sync_video_backdrop(&self.state, show, true) };
            }
        }
    }

    /// Restores the main window if minimized and brings Saker cleanly to the foreground.
    pub fn bring_to_front(&self) {
        #[cfg(target_os = "windows")]
        {
            bring_hwnd_to_front(self.state.gpui_hwnd as isize);
            self.sync_now();
        }
    }

    /// Immediately hides both windows and posts clean Win32 quit during graceful app exit.
    pub fn shutdown_hide(&self) {
        #[cfg(target_os = "windows")]
        {
            self.state.visible.store(false, Ordering::SeqCst);
            // SAFETY: Valid HWNDs owned by this process; `ShowWindowAsync` on `gpui_hwnd` avoids
            // synchronous `WM_SHOWWINDOW`/`WM_ACTIVATE` re-entrancy into GPUI during `on_mouse_down`.
            unsafe {
                ShowWindow(self.state.video_hwnd, SW_HIDE);
                ShowWindowAsync(self.state.gpui_hwnd, SW_HIDE);
                PostQuitMessage(0);
            }
            set_display_keep_awake(false);
        }
    }

    /// Returns a Send closure to apply Picture-in-Picture outside GPUI's `AppCell` borrow so
    /// Win32 `WM_SIZE` synchronously triggers `window.bounds_changed(cx)` with zero re-entrancy!
    pub fn deferred_pip_setter(&self) -> impl FnOnce(bool) + Send + 'static {
        let state = self.state.clone();
        move |enable| {
            Self::apply_pip_on_state(&state, enable);
        }
    }

    #[cfg(target_os = "windows")]
    fn apply_pip_on_state(state: &SharedHostState, enable: bool) {
        let hwnd = state.gpui_hwnd;
        // SAFETY: `hwnd` is the valid main GPUI window; standard Win32 `SetWindowPos` positioning.
        unsafe {
            if enable {
                if IsZoomed(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if GetWindowRect(hwnd, &raw mut rc) != 0 {
                    *state.saved_normal_rect.lock() = Some(rc);
                }
                let scale = query_hwnd_scale_factor(hwnd);
                let screen_w = GetSystemMetrics(SM_CXSCREEN).max(800);
                let screen_h = GetSystemMetrics(SM_CYSCREEN).max(600);
                let pip_w = (480.0 * scale).round() as i32;
                let pip_h = (270.0 * scale).round() as i32;
                let x = (screen_w - pip_w - (24.0 * scale).round() as i32).max(20);
                let y = (screen_h - pip_h - (64.0 * scale).round() as i32).max(20);
                SetWindowPos(hwnd, HWND_TOPMOST, x, y, pip_w, pip_h, SWP_SHOWWINDOW);
                if !state.video_hwnd.is_null() {
                    SetWindowPos(
                        state.video_hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            } else {
                if !state.video_hwnd.is_null() {
                    SetWindowPos(
                        state.video_hwnd,
                        HWND_NOTOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                let saved = state.saved_normal_rect.lock().take();
                if let Some(rc) = saved {
                    SetWindowPos(
                        hwnd,
                        HWND_NOTOPMOST,
                        rc.left,
                        rc.top,
                        (rc.right - rc.left).max(700),
                        (rc.bottom - rc.top).max(420),
                        SWP_SHOWWINDOW,
                    );
                } else {
                    SetWindowPos(hwnd, HWND_NOTOPMOST, 160, 100, 1180, 680, SWP_SHOWWINDOW);
                }
            }
            let show = state.visible.load(Ordering::SeqCst);
            sync_video_backdrop(state, show, true);
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn apply_pip_on_state(_state: &SharedHostState, _enable: bool) {}

    pub fn sync_now(&self) {
        #[cfg(target_os = "windows")]
        {
            let show = self.state.visible.load(Ordering::SeqCst);
            // SAFETY: Both HWNDs are valid until `Drop`.
            unsafe {
                sync_video_backdrop(&self.state, show, true);
            }
        }
    }
}

impl Drop for NativeVideoHost {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        // SAFETY: Deterministic teardown: unhook subclass, destroy backdrop HWND, reclaim raw `Arc`.
        unsafe {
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

/// Brings a GPUI window to the foreground even before `NativeVideoHost` is lazily created.
pub fn bring_hwnd_to_front(gpui_hwnd_raw: isize) {
    #[cfg(target_os = "windows")]
    {
        let hwnd = gpui_hwnd_raw as HWND;
        if hwnd.is_null() {
            return;
        }
        // SAFETY: Standard Win32 foreground activation on our own main HWND.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = gpui_hwnd_raw;
    }
}

/// Moves the main GPUI window synchronously by `(step_dx, step_dy)` physical pixels while
/// preserving its current size and Z-order band (`HWND_TOPMOST` in `PiP`, normal in Windowed mode).
/// `gpui_sync_subclass_proc` automatically moves `video_hwnd` in 1:1 lockstep on `WM_WINDOWPOSCHANGED`.
pub fn step_hwnd_drag_by_client_delta(gpui_hwnd_raw: isize, step_dx: i32, step_dy: i32) {
    #[cfg(target_os = "windows")]
    {
        if step_dx == 0 && step_dy == 0 {
            return;
        }
        let hwnd = gpui_hwnd_raw as HWND;
        if hwnd.is_null() {
            return;
        }
        // SAFETY: `hwnd` is our own valid top-level window; `GetWindowRect` + `SetWindowPos`
        // shifts window origin without altering size, focus, or topmost band (`SWP_NOZORDER`).
        unsafe {
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &raw mut rc) != 0 {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    rc.left + step_dx,
                    rc.top + step_dy,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (gpui_hwnd_raw, step_dx, step_dy);
    }
}

/// Restores a maximized window proportionally under the cursor when the user drags the video canvas,
/// returning the new `(anchor_phys_x, anchor_phys_y)` inside the restored client rect.
#[must_use]
pub fn restore_maximized_for_drag(
    gpui_hwnd_raw: isize,
    cur_client_x: i32,
    cur_client_y: i32,
) -> (i32, i32) {
    #[cfg(target_os = "windows")]
    {
        let hwnd = gpui_hwnd_raw as HWND;
        if hwnd.is_null() {
            return (cur_client_x, cur_client_y);
        }
        // SAFETY: Valid main `hwnd`; queries client size, restores from `WS_MAXIMIZE`, and centers
        // the restored window proportionally under the physical screen cursor point.
        unsafe {
            let mut max_client = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetClientRect(hwnd, &raw mut max_client);
            let max_w = (max_client.right - max_client.left).max(1);
            let ratio_x = (cur_client_x as f32 / max_w as f32).clamp(0.1, 0.9);

            let mut screen_pt = POINT {
                x: cur_client_x,
                y: cur_client_y,
            };
            ClientToScreen(hwnd, &raw mut screen_pt);

            ShowWindow(hwnd, SW_RESTORE);

            let mut norm_client = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetClientRect(hwnd, &raw mut norm_client);
            let norm_cw = (norm_client.right - norm_client.left).max(320);
            let norm_ch = (norm_client.bottom - norm_client.top).max(200);
            let new_ax = (norm_cw as f32 * ratio_x).round() as i32;
            let new_ay = cur_client_y.clamp(8, (norm_ch - 16).max(8));

            let mut client_zero = POINT { x: 0, y: 0 };
            ClientToScreen(hwnd, &raw mut client_zero);
            let mut win_rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetWindowRect(hwnd, &raw mut win_rc);
            let border_dx = client_zero.x - win_rc.left;
            let border_dy = client_zero.y - win_rc.top;

            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                screen_pt.x - new_ax - border_dx,
                screen_pt.y - new_ay - border_dy,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            (new_ax, new_ay)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = gpui_hwnd_raw;
        (cur_client_x, cur_client_y)
    }
}

#[cfg(target_os = "windows")]
const CAPTION_DRAG_SUBCLASS_ID: usize = 0x5341_4B43; // "SAKC"

/// Installs a lightweight Win32 subclass on the main GPUI window that routes title-bar presses
/// (`WM_NCLBUTTONDOWN` + `HTCAPTION`) straight to `DefWindowProcW`.
///
/// Why: GPUI 0.2.2 dispatches non-client presses to its element tree first, and the root
/// `track_focus` handler calls `prevent_default()`, which makes GPUI swallow the message —
/// so `WindowControlArea::Drag` regions never start the native move loop. Bypassing GPUI for
/// caption presses restores native dragging (incl. Aero Snap & drag-to-restore when maximized).
/// Must be called on the UI thread that owns the window.
pub fn install_native_caption_drag(gpui_hwnd_raw: isize) -> bool {
    #[cfg(target_os = "windows")]
    {
        let hwnd = gpui_hwnd_raw as HWND;
        if hwnd.is_null() {
            return false;
        }
        // SAFETY: `hwnd` is our own top-level window owned by the calling UI thread; the subclass
        // proc carries no reference data and removes itself on `WM_NCDESTROY`.
        unsafe {
            SetWindowSubclass(
                hwnd,
                Some(caption_drag_subclass_proc),
                CAPTION_DRAG_SUBCLASS_ID,
                0,
            ) != 0
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = gpui_hwnd_raw;
        false
    }
}

/// Increments a tiny diagnostic counter stored as a window property (readable cross-process via
/// `GetPropW`), used by automated tests to prove native move commands reached `DefWindowProcW`.
#[cfg(target_os = "windows")]
unsafe fn bump_window_prop_counter(hwnd: HWND, name: &[u16]) {
    // SAFETY: Caller passes our own valid HWND and a NUL-terminated UTF-16 property name.
    unsafe {
        let cur = GetPropW(hwnd, name.as_ptr()) as usize;
        let _ = SetPropW(hwnd, name.as_ptr(), cur.wrapping_add(1) as HANDLE);
    }
}

#[cfg(target_os = "windows")]
const PROP_NC_DRAG: &[u16] = &[
    b'S' as u16,
    b'a' as u16,
    b'k' as u16,
    b'e' as u16,
    b'r' as u16,
    b'N' as u16,
    b'c' as u16,
    b'D' as u16,
    b'r' as u16,
    b'a' as u16,
    b'g' as u16,
    0,
];
#[cfg(target_os = "windows")]
const PROP_SC_MOVE: &[u16] = &[
    b'S' as u16,
    b'a' as u16,
    b'k' as u16,
    b'e' as u16,
    b'r' as u16,
    b'S' as u16,
    b'c' as u16,
    b'M' as u16,
    b'o' as u16,
    b'v' as u16,
    b'e' as u16,
    0,
];

#[cfg(target_os = "windows")]
unsafe extern "system" fn caption_drag_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid_subclass: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        WM_NCLBUTTONDOWN if wparam == HTCAPTION as usize => {
            // SAFETY: Own window; native caption press handled entirely by the default window proc.
            unsafe {
                bump_window_prop_counter(hwnd, PROP_NC_DRAG);
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
        }
        WM_SYSCOMMAND if (wparam & 0xFFF0) == SC_MOVE as usize => {
            // SAFETY: Own window; diagnostic counter only, message continues down the chain.
            unsafe { bump_window_prop_counter(hwnd, PROP_SC_MOVE) };
        }
        WM_NCDESTROY => {
            // SAFETY: Unhook & drop diagnostic properties before the window is destroyed.
            unsafe {
                let _ = RemovePropW(hwnd, PROP_NC_DRAG.as_ptr());
                let _ = RemovePropW(hwnd, PROP_SC_MOVE.as_ptr());
                let _ = RemoveWindowSubclass(
                    hwnd,
                    Some(caption_drag_subclass_proc),
                    CAPTION_DRAG_SUBCLASS_ID,
                );
            }
        }
        _ => {}
    }
    // SAFETY: Standard Win32 subclass chain invocation.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Returns `true` if the Win32 window currently has `WS_MAXIMIZE` (`IsZoomed`).
#[must_use]
pub fn is_hwnd_maximized(gpui_hwnd_raw: isize) -> bool {
    #[cfg(target_os = "windows")]
    {
        let hwnd = gpui_hwnd_raw as HWND;
        if hwnd.is_null() {
            return false;
        }
        // SAFETY: `IsZoomed` is a read-only Win32 query on our main HWND.
        unsafe { IsZoomed(hwnd) != 0 }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = gpui_hwnd_raw;
        false
    }
}

/// Reliably toggles Win32 Maximize / Restore (`SW_MAXIMIZE` <-> `SW_RESTORE`).
/// Fixes GPUI 0.2.2's one-way `window.zoom_window()` on Windows!
pub fn toggle_maximize_hwnd(gpui_hwnd_raw: isize) {
    #[cfg(target_os = "windows")]
    {
        let hwnd = gpui_hwnd_raw as HWND;
        if hwnd.is_null() {
            return;
        }
        // SAFETY: Standard Win32 `ShowWindow` toggle on our own top-level HWND.
        unsafe {
            if IsZoomed(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_MAXIMIZE);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = gpui_hwnd_raw;
    }
}

/// Queries the per-window DPI scale factor (`1.0` at 96 DPI, `1.5` at 144 DPI, `2.0` at 192 DPI).
#[cfg(target_os = "windows")]
fn query_hwnd_scale_factor(hwnd: HWND) -> f32 {
    // SAFETY: Dynamically resolves `GetDpiForWindow` from `user32.dll` (Win10 1607+ / Win11).
    unsafe {
        let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let hmod = GetModuleHandleW(user32.as_ptr());
        if !hmod.is_null()
            && let Some(proc_addr) = GetProcAddress(hmod, c"GetDpiForWindow".as_ptr().cast::<u8>())
        {
            let get_dpi: unsafe extern "system" fn(HWND) -> u32 = std::mem::transmute(proc_addr);
            let dpi = get_dpi(hwnd);
            if dpi >= 72 {
                return dpi as f32 / 96.0;
            }
        }
    }
    1.0
}

/// Smoothly centers and resizes the main Win32 window using **DPI-scaled logical pixels**!
/// Never resizes if the user has maximized the window (`IsZoomed`), preserving `WS_MAXIMIZE` integrity.
pub fn resize_hwnd_centered(gpui_hwnd_raw: isize, logical_width: i32, logical_height: i32) {
    #[cfg(target_os = "windows")]
    {
        let hwnd = gpui_hwnd_raw as HWND;
        if hwnd.is_null() {
            return;
        }
        // SAFETY: Respects `IsZoomed`, scales by window DPI, and clamps to usable desktop work area.
        unsafe {
            if IsZoomed(hwnd) != 0 || IsIconic(hwnd) != 0 {
                return;
            }
            let scale = query_hwnd_scale_factor(hwnd);
            let mut work = RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            };
            let _ = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                (&raw mut work).cast::<std::ffi::c_void>(),
                0,
            );
            let avail_w = (work.right - work.left - 32).max(480);
            let avail_h = (work.bottom - work.top - 32).max(360);
            let phys_w = ((logical_width as f32 * scale).round() as i32).min(avail_w);
            let phys_h = ((logical_height as f32 * scale).round() as i32).min(avail_h);
            let x = work.left + ((work.right - work.left - phys_w) / 2).max(12);
            let y = work.top + ((work.bottom - work.top - phys_h) / 2).max(12);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                y,
                phys_w,
                phys_h,
                SWP_SHOWWINDOW,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (gpui_hwnd_raw, logical_width, logical_height);
    }
}

/// Immediately hides a GPUI window and posts `WM_QUIT` when exiting directly from Welcome mode.
pub fn hide_hwnd_and_quit(gpui_hwnd_raw: isize) {
    #[cfg(target_os = "windows")]
    {
        let hwnd = gpui_hwnd_raw as HWND;
        // SAFETY: `ShowWindowAsync` hides our own window without synchronously re-entering GPUI's
        // `WndProc` while `AppCell` is borrowed; `PostQuitMessage` exits the message pump cleanly.
        unsafe {
            if !hwnd.is_null() {
                ShowWindowAsync(hwnd, SW_HIDE);
            }
            PostQuitMessage(0);
        }
        set_display_keep_awake(false);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = gpui_hwnd_raw;
    }
}

pub fn set_display_keep_awake(keep_awake: bool) {
    #[cfg(target_os = "windows")]
    // SAFETY: `SetThreadExecutionState` is a stateless per-thread Win32 power-management call.
    unsafe {
        if keep_awake {
            SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
        } else {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

pub struct MmcssGuard {
    #[cfg(target_os = "windows")]
    task_handle: *mut std::ffi::c_void,
    #[cfg(target_os = "windows")]
    revert_fn: Option<unsafe extern "system" fn(*mut std::ffi::c_void) -> i32>,
}

impl MmcssGuard {
    #[must_use]
    pub fn register_playback() -> Self {
        #[cfg(target_os = "windows")]
        // SAFETY: Dynamically loads standard Windows `avrt.dll` and invokes documented MMCSS APIs.
        unsafe {
            let dll_name: Vec<u16> = "avrt.dll\0".encode_utf16().collect();
            let hmod = LoadLibraryW(dll_name.as_ptr());
            if hmod.is_null() {
                return Self {
                    task_handle: std::ptr::null_mut(),
                    revert_fn: None,
                };
            }
            let reg_proc =
                GetProcAddress(hmod, c"AvSetMmThreadCharacteristicsW".as_ptr().cast::<u8>());
            let rev_proc = GetProcAddress(
                hmod,
                c"AvRevertMmThreadCharacteristics".as_ptr().cast::<u8>(),
            );
            if let (Some(reg), Some(rev)) = (reg_proc, rev_proc) {
                let reg_fn: unsafe extern "system" fn(
                    *const u16,
                    *mut u32,
                ) -> *mut std::ffi::c_void = std::mem::transmute(reg);
                let rev_fn: unsafe extern "system" fn(*mut std::ffi::c_void) -> i32 =
                    std::mem::transmute(rev);
                let task_name: Vec<u16> = "Playback\0".encode_utf16().collect();
                let mut task_idx: u32 = 0;
                let handle = reg_fn(task_name.as_ptr(), &raw mut task_idx);
                return Self {
                    task_handle: handle,
                    revert_fn: Some(rev_fn),
                };
            }
            Self {
                task_handle: std::ptr::null_mut(),
                revert_fn: None,
            }
        }
        #[cfg(not(target_os = "windows"))]
        Self {}
    }
}

impl Drop for MmcssGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if !self.task_handle.is_null()
            && let Some(rev) = self.revert_fn
        {
            // SAFETY: `task_handle` was returned by `AvSetMmThreadCharacteristicsW` on this thread.
            unsafe { rev(self.task_handle) };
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
    // SAFETY: Caller guarantees `hwnd` is valid; `rc` and `tl` are stack-allocated out structs.
    unsafe { GetClientRect(hwnd, &raw mut rc) };
    let mut tl = POINT {
        x: rc.left,
        y: rc.top,
    };
    // SAFETY: Same as above.
    unsafe { ClientToScreen(hwnd, &raw mut tl) };
    let w = (rc.right - rc.left).max(0);
    let h = (rc.bottom - rc.top).max(0);
    (tl.x, tl.y, w, h)
}

#[cfg(target_os = "windows")]
unsafe fn sync_video_backdrop(state: &SharedHostState, visible: bool, force_zorder: bool) {
    let gpui_hwnd = state.gpui_hwnd;
    let video_hwnd = state.video_hwnd;
    if gpui_hwnd.is_null() || video_hwnd.is_null() {
        return;
    }
    // SAFETY: Caller guarantees both HWNDs are valid window handles.
    let gpui_visible = unsafe { IsWindowVisible(gpui_hwnd) != 0 };
    // SAFETY: Same as above.
    let gpui_minimized = unsafe { IsIconic(gpui_hwnd) != 0 };

    if !visible || !gpui_visible || gpui_minimized {
        let mut cache = state.cached_geom.lock();
        if cache.shown || force_zorder {
            // SAFETY: Valid `video_hwnd`.
            unsafe { ShowWindow(video_hwnd, SW_HIDE) };
            cache.shown = false;
        }
        return;
    }

    // SAFETY: Valid `gpui_hwnd`.
    let (x, y, w, h) = unsafe { query_client_screen_rect(gpui_hwnd) };
    if w <= 0 || h <= 0 {
        let mut cache = state.cached_geom.lock();
        if cache.shown {
            // SAFETY: Valid `video_hwnd`.
            unsafe { ShowWindow(video_hwnd, SW_HIDE) };
            cache.shown = false;
        }
        return;
    }

    let target = CachedBackdropGeom {
        x,
        y,
        w,
        h,
        shown: true,
    };
    let mut cache = state.cached_geom.lock();
    if !force_zorder && *cache == target {
        return;
    }
    *cache = target;
    drop(cache);

    // SAFETY: Glues `video_hwnd` strictly 1 Z-slot underneath `gpui_hwnd` without stealing focus.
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
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN
        | WM_RBUTTONUP | WM_MOUSEWHEEL => {
            // Relay any mouse input that reaches `video_hwnd` (e.g. during 0-alpha Fullscreen MPO)
            // directly to `gpui_hwnd` so hover wake, click, double-click, drag, and wheel always work!
            // SAFETY: `GWLP_USERDATA` is 0 or a valid `SharedHostState` pointer until `Drop`.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const SharedHostState;
            if !ptr.is_null() {
                // SAFETY: Non-null pointer stays alive until `NativeVideoHost::drop`.
                let state = unsafe { &*ptr };
                if !state.gpui_hwnd.is_null() {
                    let mapped_lp = if msg == WM_MOUSEWHEEL {
                        lparam
                    } else {
                        let cx = (lparam as i16) as i32;
                        let cy = ((lparam >> 16) as i16) as i32;
                        let mut pt = POINT { x: cx, y: cy };
                        // SAFETY: Valid HWNDs owned by this process.
                        unsafe {
                            ClientToScreen(hwnd, &raw mut pt);
                            ScreenToClient(state.gpui_hwnd, &raw mut pt);
                        }
                        (((pt.y & 0xFFFF) << 16) | (pt.x & 0xFFFF)) as LPARAM
                    };
                    if msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN {
                        // SAFETY: Valid `gpui_hwnd`.
                        unsafe {
                            let _ = SetForegroundWindow(state.gpui_hwnd);
                        }
                    }
                    // SAFETY: Asynchronous `PostMessageW` avoids cross-window re-entrancy.
                    unsafe {
                        let _ = PostMessageW(state.gpui_hwnd, msg, wparam, mapped_lp);
                    }
                    return 0;
                }
            }
        }
        WM_CLOSE => {
            // SAFETY: `GWLP_USERDATA` holds 0 or valid `SharedHostState` pointer until `Drop`.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const SharedHostState;
            if !ptr.is_null() {
                // SAFETY: Non-null pointer is kept alive by `NativeVideoHost`.
                let state = unsafe { &*ptr };
                // SAFETY: Posts `WM_CLOSE` asynchronously to main GPUI HWND.
                unsafe {
                    let _ = PostMessageW(state.gpui_hwnd, WM_CLOSE, 0, 0);
                }
            }
            return 0;
        }
        _ => {}
    }
    // SAFETY: Standard default Win32 message dispatch.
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
    // SAFETY: Standard Win32 subclass chain invocation.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if ref_data != 0 {
        // SAFETY: `ref_data` is `state_raw`, valid until `RemoveWindowSubclass` in `Drop`.
        let state = unsafe { &*(ref_data as *const SharedHostState) };
        match msg {
            WM_WINDOWPOSCHANGED | WM_SIZE | WM_MOVE | WM_EXITSIZEMOVE => {
                let show = state.visible.load(Ordering::Relaxed);
                // SAFETY: Both HWNDs are valid during subclass lifetime.
                unsafe { sync_video_backdrop(state, show, false) };
            }
            WM_SHOWWINDOW | WM_ACTIVATE | WM_ACTIVATEAPP => {
                let show = state.visible.load(Ordering::Relaxed);
                // SAFETY: Force Z-order glue on activation/show transitions.
                unsafe { sync_video_backdrop(state, show, true) };
            }
            WM_DESTROY => {
                // SAFETY: Hide backdrop immediately when main window is destroyed.
                unsafe { ShowWindow(state.video_hwnd, SW_HIDE) };
            }
            _ => {}
        }
    }
    result
}

pub struct ProcessMetricsSampler {
    last_wall: std::time::Instant,
    last_cpu_100ns: u64,
    cpu_cores: f64,
}

impl ProcessMetricsSampler {
    #[must_use]
    pub fn new() -> Self {
        let cores = std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64);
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
        let mut creation = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut exit = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut kernel = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut user = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        // SAFETY: Queries current pseudo-handle process CPU times into stack structs.
        let ok = unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &raw mut creation,
                &raw mut exit,
                &raw mut kernel,
                &raw mut user,
            )
        };
        if ok != 0 {
            let k = (u64::from(kernel.dwHighDateTime) << 32) | u64::from(kernel.dwLowDateTime);
            let u = (u64::from(user.dwHighDateTime) << 32) | u64::from(user.dwLowDateTime);
            return k + u;
        }
        0
    }

    #[cfg(not(target_os = "windows"))]
    fn read_cpu_100ns() -> u64 {
        0
    }

    #[cfg(target_os = "windows")]
    fn read_working_set_mb() -> f32 {
        // SAFETY: `PROCESS_MEMORY_COUNTERS` is plain-old-data; zero-init + `cb` field is standard Win32.
        let mut pmc: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: Valid current process handle and sized out struct.
        if unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &raw mut pmc, pmc.cb) } != 0 {
            return (pmc.WorkingSetSize as f64 / (1024.0 * 1024.0)) as f32;
        }
        0.0
    }

    #[cfg(not(target_os = "windows"))]
    fn read_working_set_mb() -> f32 {
        0.0
    }
}

/// Formats the current local timestamp with UTC offset matching `Stats for Nerds`
/// (e.g. `Tue Dec 08 2026 21:05:42 GMT-0800`), with zero external crate dependencies.
#[must_use]
pub fn format_local_stats_date() -> String {
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        #[derive(Default, Clone, Copy)]
        struct WinSystemTime {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }

        fn civil_days(y_raw: i64, m_raw: i64, d: i64) -> i64 {
            let y = y_raw - i64::from(m_raw <= 2);
            let era = if y >= 0 { y } else { y - 399 } / 400;
            let yoe = y - era * 400;
            let mp = if m_raw > 2 { m_raw - 3 } else { m_raw + 9 };
            let doy = (153 * mp + 2) / 5 + d - 1;
            let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
            era * 146097 + doe - 719468
        }

        fn to_epoch_minutes(t: WinSystemTime) -> i64 {
            civil_days(i64::from(t.year), i64::from(t.month), i64::from(t.day)) * 1440
                + i64::from(t.hour) * 60
                + i64::from(t.minute)
        }

        type TimeFn = unsafe extern "system" fn(*mut WinSystemTime);

        let k32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        let mut lt = WinSystemTime::default();
        let mut ut = WinSystemTime::default();
        // SAFETY: `kernel32.dll` is permanently loaded in every Win32 process; resolves `GetLocalTime`/`GetSystemTime`.
        let ok = unsafe {
            let hmod = GetModuleHandleW(k32.as_ptr());
            if !hmod.is_null()
                && let Some(p_lt) = GetProcAddress(hmod, c"GetLocalTime".as_ptr().cast::<u8>())
                && let Some(p_ut) = GetProcAddress(hmod, c"GetSystemTime".as_ptr().cast::<u8>())
            {
                let get_lt =
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, TimeFn>(p_lt);
                let get_ut =
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, TimeFn>(p_ut);
                get_lt(&raw mut lt);
                get_ut(&raw mut ut);
                true
            } else {
                false
            }
        };

        if ok {
            const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            let wd = DAYS.get(lt.day_of_week as usize).copied().unwrap_or("Day");
            let mo = MONTHS
                .get(lt.month.saturating_sub(1) as usize)
                .copied()
                .unwrap_or("Jan");
            let diff = to_epoch_minutes(lt) - to_epoch_minutes(ut);
            let sign = if diff >= 0 { '+' } else { '-' };
            let abs_diff = diff.abs();
            let off_h = abs_diff / 60;
            let off_m = abs_diff % 60;
            return format!(
                "{wd} {mo} {:02} {:04} {:02}:{:02}:{:02} GMT{sign}{off_h:02}{off_m:02}",
                lt.day, lt.year, lt.hour, lt.minute, lt.second
            );
        }
    }
    "—".into()
}
