#![allow(dead_code, clippy::unused_self, clippy::missing_const_for_fn)]

//! macOS Native Video Host & Window Integration Skeleton (`macos-native` branch).
//!
//! All Windows `DirectComposition` / Win32 `HWND` code has been stripped on this branch so macOS
//! Apple Silicon can be architected cleanly from scratch using native `AppKit` / `CoreAnimation`
//! (`NSView` + `CAMetalLayer` / `AVSampleBufferDisplayLayer`) and `CoreAudio` / `IOKit`.

use async_channel::Sender;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

static DEVICE_CHANGE_GEN: AtomicU64 = AtomicU64::new(0);
static DEVICE_CHANGE_WAKER: OnceLock<Sender<WakeSignal>> = OnceLock::new();

pub fn register_device_change_waker(tx: Sender<WakeSignal>) {
    let _ = DEVICE_CHANGE_WAKER.set(tx);
    // TODO(macos): Install CoreAudio `kAudioHardwarePropertyDefaultOutputDevice` listener.
}

#[must_use]
pub fn device_change_gen() -> u64 {
    DEVICE_CHANGE_GEN.load(Ordering::Acquire)
}

#[must_use]
pub fn query_default_audio_render_endpoint_id() -> Option<String> {
    // TODO(macos): Query `kAudioHardwarePropertyDefaultOutputDevice` UID via CoreAudio HAL.
    None
}

#[must_use]
pub fn default_audio_endpoint_spdif_codecs() -> &'static std::ffi::CStr {
    c""
}

#[must_use]
pub fn query_default_audio_mix_caps() -> (u32, u32) {
    // TODO(macos): Query CoreAudio default output stream channel count & sample rate.
    (0, 0)
}

#[derive(Clone, Copy, Debug)]
pub enum WakeSignal {
    StateChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadQoS {
    HighPerformance,
    Eco,
}

pub fn set_current_thread_qos(qos: ThreadQoS) {
    // TODO(macos): Map to `pthread_set_qos_class_self_np` (`QOS_CLASS_USER_INTERACTIVE` / `UTILITY`).
    let _ = qos;
}

pub struct NativeVideoHost {
    ns_view: i64,
}

// SAFETY: Wraps an opaque `NSView` handle passed to `libmpv` on the main thread.
unsafe impl Send for NativeVideoHost {}
// SAFETY: Read-only handle wrapper; AppKit mutations will dispatch to main queue.
unsafe impl Sync for NativeVideoHost {}

impl NativeVideoHost {
    #[allow(clippy::unnecessary_wraps)]
    pub fn attach_to_gpui_window(ns_view_raw: isize) -> Result<Self, String> {
        // TODO(macos): Create a dedicated child `SakerVideoNSView` beneath GPUI's transparent
        // `CAMetalLayer` (`NSWindowBelow`) instead of sharing GPUI's own `NSView` directly.
        Ok(Self {
            ns_view: ns_view_raw as i64,
        })
    }

    #[must_use]
    pub fn wid(&self) -> i64 {
        self.ns_view
    }

    pub fn set_visible(&self, show: bool) {
        // TODO(macos): Toggle `SakerVideoNSView setHidden:!show` on the main queue.
        let _ = show;
    }

    pub fn bring_to_front(&self) {
        // TODO(macos): `[NSApp activateIgnoringOtherApps:YES]` + `[window makeKeyAndOrderFront:nil]`.
    }

    pub fn shutdown_hide(&self) {
        set_display_keep_awake(false);
    }

    pub fn deferred_pip_setter(&self) -> impl FnOnce(bool) + Send + 'static {
        move |_enable| {
            // TODO(macos): Set `NSFloatingWindowLevel` + animated PiP frame via `NSWindow`.
        }
    }

    pub fn sync_now(&self) {}
}

pub fn bring_hwnd_to_front(_ns_view_raw: isize) {}

pub fn step_hwnd_drag_by_client_delta(_ns_view_raw: isize, _step_dx: i32, _step_dy: i32) {}

#[must_use]
pub fn restore_maximized_for_drag(
    _ns_view_raw: isize,
    cur_phys_x: i32,
    cur_phys_y: i32,
) -> (i32, i32) {
    (cur_phys_x, cur_phys_y)
}

#[must_use]
pub fn install_native_caption_drag(_ns_view_raw: isize) -> bool {
    false
}

#[must_use]
pub fn is_hwnd_maximized(_ns_view_raw: isize) -> bool {
    false
}

pub fn toggle_maximize_hwnd(_ns_view_raw: isize) {}

pub fn resize_hwnd_centered(_ns_view_raw: isize, _logical_width: i32, _logical_height: i32) {}

pub fn hide_hwnd_and_quit(_ns_view_raw: isize) {}

pub fn set_process_timer_coalescing(_coalesce: bool) {}

pub fn set_display_keep_awake(_keep_awake: bool) {
    // TODO(macos): Use `IOPMAssertionCreateWithName(kIOPMAssertionTypePreventUserIdleDisplaySleep)`.
}

pub struct MmcssGuard {}

impl MmcssGuard {
    #[must_use]
    pub fn register_pro_audio() -> Self {
        Self {}
    }

    #[must_use]
    pub fn register_playback() -> Self {
        Self {}
    }
}

pub struct ProcessMetricsSampler;

impl ProcessMetricsSampler {
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    #[must_use]
    pub fn sample(&mut self) -> (f32, f32) {
        // TODO(macos): Sample `mach_task_basic_info` RSS & thread CPU time.
        (0.0, 0.0)
    }
}

impl Default for ProcessMetricsSampler {
    fn default() -> Self {
        Self::new()
    }
}

#[must_use]
pub fn format_local_stats_date() -> String {
    if let Ok(out) = std::process::Command::new("/bin/date")
        .arg("+%a %b %d %Y %H:%M:%S GMT%z")
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return s;
        }
    }
    "—".into()
}

pub fn trim_process_working_set() {}

pub struct InstantBootShell;

impl InstantBootShell {
    #[must_use]
    pub fn spawn(_logical_w: f32, _logical_h: f32) -> Self {
        Self
    }

    pub fn dismiss(&self) {}
}
