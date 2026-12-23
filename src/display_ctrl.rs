#![cfg_attr(not(target_os = "windows"), allow(dead_code, clippy::unused_self))]

//! Saker `1.1a` Audiophile Display Controller (`saker-display`):
//! 1. **Per-Monitor Accurate HDR Probing (`MonitorFromWindow` + `IDXGIOutput6`)**:
//!    Fixes multi-monitor HDR detection by matching the exact `HMONITOR` hosting Saker's window
//!    (never hardcoded to `EnumOutputs(0)`!).
//! 2. **Automatic Windows HDR Toggle (`DisplayConfigSetDeviceInfo`)**:
//!    Enables Windows HDR on HDR-capable monitors during fullscreen HDR10/HLG/DV playback and
//!    restores SDR cleanly on stop/exit (ONLY if Saker enabled it — never touches user-enabled HDR!).
//! 3. **Fullscreen Auto Refresh-Rate Switching (`ChangeDisplaySettingsExW`)**:
//!    Matches display Hz to an exact integer multiple of video FPS (`23.976 -> 24/48/72/120/144 Hz`,
//!    `25 -> 50/100 Hz`) with `0` flicker if the monitor is already an integer multiple, and
//!    guaranteed RAII restore on exit / leaving fullscreen!

#[cfg(target_os = "windows")]
use std::ffi::c_void;

/// Pure integer-multiple refresh-rate selector (`0` OS calls; unit-tested!).
///
/// - On **VRR / G-Sync / `FreeSync` high-refresh displays (`current_hz >= 95 && vrr_capable`)**:
///   returns `None` (**`0 ms` black screen!**) because VRR + `DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING`
///   matches `24p / 50p / 60p` cadence dynamically without dropping the HDMI/DisplayPort link!
/// - Returns `None` if `current_hz` is ALREADY an exact integer multiple of `video_fps` (avoiding
///   unnecessary black-screen mode switches on `120 Hz` / `144 Hz` monitors for `24 fps` movies!).
/// - On fixed `<= 75 Hz` TVs/monitors (e.g. `60 Hz` watching `23.976 fps`), returns `Some(target_hz)`.
#[must_use]
pub fn choose_best_refresh_hz_vrr(
    video_fps: f64,
    current_hz: u32,
    available_hz: &[u32],
    vrr_capable: bool,
) -> Option<u32> {
    if !video_fps.is_finite() || !(15.0..=120.0).contains(&video_fps) || current_hz == 0 {
        return None;
    }

    // High-refresh VRR monitors (`>= 95 Hz`, e.g. 100Hz/120Hz/144Hz/240Hz G-Sync/FreeSync):
    // NEVER tear down the HDMI/DP link with `ChangeDisplaySettingsExW` (eliminates 1.5s blackouts!).
    if vrr_capable && current_hz >= 95 {
        return None;
    }

    let is_clean_multiple = |hz: u32| -> Option<f64> {
        let hz_f = f64::from(hz);
        // Handle NTSC 23.976 / 29.97 / 59.94 where Windows reports integer `23`/`24`/`59`/`60` Hz
        // BEFORE rejecting `hz_f + 0.5 < video_fps` (since `23.0 + 0.5 < 23.976` and `59.0 + 0.5 < 59.94`!).
        let ntsc_ok = (video_fps - 23.976).abs() < 0.05 && (hz == 23 || hz == 24)
            || (video_fps - 59.94).abs() < 0.08 && (hz == 59 || hz == 60)
            || (video_fps - 29.97).abs() < 0.05 && (hz == 59 || hz == 60);
        if !ntsc_ok && hz_f + 0.5 < video_fps {
            return None;
        }
        let mult = (hz_f / video_fps).round().max(1.0);
        let ideal = mult * video_fps;
        let err = (hz_f - ideal).abs();
        if err <= 0.35 || ntsc_ok {
            Some(err)
        } else {
            None
        }
    };

    // Already on a clean integer multiple (e.g. 24fps on 120Hz or 144Hz): ZERO mode-switch flicker!
    if is_clean_multiple(current_hz).is_some() {
        return None;
    }

    // Prefer higher integer multiples (`48..=144 Hz`) so UI cursor & OSC remain silky smooth,
    // falling back to native `23/24/25/30 Hz` on 60Hz TVs/displays.
    let mut best: Option<(u8, u32, f64)> = None; // (tier: 0=high>=48, 1=native, hz, err)
    for &hz in available_hz {
        if hz == current_hz || hz < 23 {
            continue;
        }
        if let Some(err) = is_clean_multiple(hz) {
            let tier = u8::from(hz < 48);
            let better = match best {
                None => true,
                Some((bt, bhz, berr)) => {
                    (tier < bt)
                        || (tier == bt
                            && (err + 0.05 < berr || ((err - berr).abs() <= 0.05 && hz > bhz)))
                }
            };
            if better {
                best = Some((tier, hz, err));
            }
        }
    }

    best.map(|(_, hz, _)| hz)
}

#[cfg(test)]
#[must_use]
pub fn choose_best_refresh_hz(
    video_fps: f64,
    current_hz: u32,
    available_hz: &[u32],
) -> Option<u32> {
    choose_best_refresh_hz_vrr(video_fps, current_hz, available_hz, false)
}

/// Probes whether the GPU/OS supports Variable Refresh Rate (`DXGI_FEATURE_PRESENT_ALLOW_TEARING`,
/// true on modern NVIDIA RTX / AMD `FreeSync` / Intel Arc WDDM 2.x+ displays).
#[cfg(target_os = "windows")]
#[must_use]
pub fn probe_dxgi_vrr_supported() -> bool {
    use windows::{
        Win32::Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_FEATURE_PRESENT_ALLOW_TEARING, IDXGIFactory1, IDXGIFactory5,
        },
        core::{BOOL, Interface},
    };
    // SAFETY: Standard read-only `IDXGIFactory5::CheckFeatureSupport` query.
    unsafe {
        let Ok(f1): Result<IDXGIFactory1, _> = CreateDXGIFactory1() else {
            return false;
        };
        let Ok(f5) = f1.cast::<IDXGIFactory5>() else {
            return false;
        };
        let mut allow = BOOL(0);
        f5.CheckFeatureSupport(
            DXGI_FEATURE_PRESENT_ALLOW_TEARING,
            (&raw mut allow).cast(),
            std::mem::size_of::<BOOL>() as u32,
        )
        .is_ok()
            && allow.as_bool()
    }
}

/// Queries whether the specific monitor currently hosting `hwnd` has Windows HDR active
/// (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`), returning `(is_hdr_active, max_luminance_nits)`.
#[cfg(target_os = "windows")]
#[must_use]
pub fn probe_hwnd_output_hdr(
    d3d_device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    hwnd: *mut c_void,
) -> (bool, f32) {
    use windows::{
        Win32::Graphics::Dxgi::{
            Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, CreateDXGIFactory1, IDXGIAdapter,
            IDXGIDevice, IDXGIFactory1, IDXGIOutput6,
        },
        core::Interface,
    };
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};

    // SAFETY: Queries `MonitorFromWindow` and enumerates live DXGI factory adapters & outputs
    // so hybrid iGPU+dGPU laptops and mid-session Windows HDR/display-topology changes resolve
    // the exact monitor hosting `hwnd` without returning stale cached adapter-0 output data.
    unsafe {
        let target_hmon = if hwnd.is_null() {
            std::ptr::null_mut()
        } else {
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
        };

        let eval_output = |out: &windows::Win32::Graphics::Dxgi::IDXGIOutput| -> Option<(*mut c_void, bool, f32)> {
            let o6: IDXGIOutput6 = out.cast().ok()?;
            let desc = o6.GetDesc1().ok()?;
            let is_hdr = desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
            let max_lum = if desc.MaxLuminance.is_finite() && desc.MaxLuminance >= 200.0 {
                desc.MaxLuminance
            } else if is_hdr {
                1000.0
            } else {
                203.0
            };
            Some((desc.Monitor.0, is_hdr, max_lum))
        };

        if !target_hmon.is_null() {
            if let Ok(factory1) = CreateDXGIFactory1::<IDXGIFactory1>() {
                for adapter_idx in 0..16_u32 {
                    let Ok(adapter1) = factory1.EnumAdapters1(adapter_idx) else {
                        break;
                    };
                    for out_idx in 0..16_u32 {
                        let Ok(out) = adapter1.EnumOutputs(out_idx) else {
                            break;
                        };
                        if let Some((mon, is_hdr, max_lum)) = eval_output(&out)
                            && mon == target_hmon
                        {
                            return (is_hdr, max_lum);
                        }
                    }
                }
            }
            // `target_hmon` was valid, so NEVER fall through to an unrelated output-0 monitor!
            return (false, 203.0);
        }

        let Ok(dxgi_dev) = d3d_device.cast::<IDXGIDevice>() else {
            return (false, 203.0);
        };
        let Ok(adapter): Result<IDXGIAdapter, _> = dxgi_dev.GetAdapter() else {
            return (false, 203.0);
        };
        if let Ok(out0) = adapter.EnumOutputs(0)
            && let Some((_mon, is_hdr, max_lum)) = eval_output(&out0)
        {
            return (is_hdr, max_lum);
        }
        (false, 203.0)
    }
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
struct HdrTargetKey {
    adapter_low: u32,
    adapter_high: i32,
    target_id: u32,
}

#[cfg(target_os = "windows")]
struct SavedRefreshMode {
    device_name: [u16; 32],
    original_mode: windows_sys::Win32::Graphics::Gdi::DEVMODEW,
    active_hz: u32,
}

/// RAII Win32 Display Controller for automatic Windows HDR switching & fullscreen refresh-rate lock.
#[derive(Default)]
pub struct DisplayController {
    /// Monotonic generation token issued on the UI thread so out-of-order background
    /// `saker-disp-sync` threads never re-apply 24Hz/HDR after fullscreen exit or shutdown.
    latest_seq: u64,
    #[cfg(target_os = "windows")]
    hdr_enabled_by_us: Option<HdrTargetKey>,
    #[cfg(target_os = "windows")]
    saved_refreshes: Vec<SavedRefreshMode>,
}

impl DisplayController {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Issues the next monotonic display-sync sequence number. Background display workers must
    /// verify [`Self::is_current_seq`] after acquiring the controller mutex before mutating OS state.
    pub const fn issue_seq(&mut self) -> u64 {
        self.latest_seq = self.latest_seq.wrapping_add(1);
        self.latest_seq
    }

    #[must_use]
    pub const fn is_current_seq(&self, seq: u64) -> bool {
        self.latest_seq == seq
    }

    /// Invalidates any in-flight background display worker and synchronously restores desktop Hz + SDR.
    pub fn cancel_and_restore_all(&mut self) {
        self.latest_seq = self.latest_seq.wrapping_add(1);
        self.restore_all();
    }

    /// Synchronizes Windows Advanced Color (HDR) state for the monitor hosting `hwnd`.
    /// - When `want_hdr_on` is `true`, enables HDR ONLY if the monitor supports HDR and is currently SDR.
    /// - When `want_hdr_on` is `false`, disables HDR ONLY if Saker previously enabled it.
    pub fn sync_hdr_state(&mut self, hwnd: isize, want_hdr_on: bool) -> bool {
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (hwnd, want_hdr_on);
            false
        }
        #[cfg(target_os = "windows")]
        {
            if !want_hdr_on {
                return self.restore_hdr();
            }
            if hwnd == 0 {
                return false;
            }
            let Some(dev_name) = query_monitor_device_name(hwnd as *mut c_void) else {
                return false;
            };
            let Some(key) = find_ccd_target_for_device(&dev_name) else {
                return false;
            };
            if let Some(prev) = self.hdr_enabled_by_us
                && prev.adapter_low == key.adapter_low
                && prev.adapter_high == key.adapter_high
                && prev.target_id == key.target_id
            {
                return false;
            }
            // If window moved to a different monitor, restore the old monitor first
            if self.hdr_enabled_by_us.is_some() {
                let _ = self.restore_hdr();
            }
            let (supported, enabled) = query_ccd_hdr_info(key);
            if supported && !enabled && set_ccd_hdr_state(key, true) {
                self.hdr_enabled_by_us = Some(key);
                return true;
            }
            false
        }
    }

    pub fn restore_hdr(&mut self) -> bool {
        #[cfg(target_os = "windows")]
        if let Some(key) = self.hdr_enabled_by_us {
            if set_ccd_hdr_state(key, false) {
                self.hdr_enabled_by_us = None;
                return true;
            }
            // Retry once after a brief DisplayConfig settle pause; retain `hdr_enabled_by_us` if
            // the display topology is transiently busy so `restore_all()` on exit can retry.
            std::thread::sleep(std::time::Duration::from_millis(25));
            if set_ccd_hdr_state(key, false) {
                self.hdr_enabled_by_us = None;
                return true;
            }
        }
        false
    }

    /// Synchronizes fullscreen monitor refresh rate to an integer multiple of `video_fps`.
    /// Passing `None` restores the original desktop refresh rate immediately.
    pub fn sync_refresh_rate(&mut self, hwnd: isize, video_fps: Option<f64>) -> Option<u32> {
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (hwnd, video_fps);
            None
        }
        #[cfg(target_os = "windows")]
        {
            let Some(fps) = video_fps else {
                self.restore_refresh_rate();
                return None;
            };
            if hwnd == 0 || !fps.is_finite() || !(15.0..=120.0).contains(&fps) {
                return None;
            }
            let dev_name = query_monitor_device_name(hwnd as *mut c_void)?;
            // If fullscreen window moved to a second monitor, restore every previously switched
            // monitor first so Monitor A is never stranded at 24 Hz!
            self.saved_refreshes.retain(|saved| {
                if saved.device_name == dev_name {
                    true
                } else {
                    !restore_exact_display_mode(&saved.device_name, saved.original_mode)
                }
            });

            let cur_mode = query_current_devmode(&dev_name)?;
            let avail_hz = enumerate_matching_refresh_rates(&dev_name, &cur_mode);
            let vrr_capable = probe_dxgi_vrr_supported();
            let target_hz = choose_best_refresh_hz_vrr(
                fps,
                cur_mode.dmDisplayFrequency,
                &avail_hz,
                vrr_capable,
            )?;

            if let Some(existing) = self
                .saved_refreshes
                .iter()
                .find(|s| s.device_name == dev_name)
                && existing.active_hz == target_hz
            {
                return None;
            }

            let orig_mode = self
                .saved_refreshes
                .iter()
                .find(|s| s.device_name == dev_name)
                .map_or(cur_mode, |s| s.original_mode);

            if apply_refresh_rate(&dev_name, cur_mode, target_hz) {
                if let Some(slot) = self
                    .saved_refreshes
                    .iter_mut()
                    .find(|s| s.device_name == dev_name)
                {
                    slot.active_hz = target_hz;
                } else {
                    self.saved_refreshes.push(SavedRefreshMode {
                        device_name: dev_name,
                        original_mode: orig_mode,
                        active_hz: target_hz,
                    });
                }
                return Some(target_hz);
            }
            None
        }
    }

    pub fn restore_refresh_rate(&mut self) {
        #[cfg(target_os = "windows")]
        {
            if self.saved_refreshes.is_empty() {
                return;
            }
            self.saved_refreshes.retain(|saved| {
                if restore_exact_display_mode(&saved.device_name, saved.original_mode) {
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
                !restore_exact_display_mode(&saved.device_name, saved.original_mode)
            });
        }
    }

    pub fn restore_all(&mut self) {
        self.restore_refresh_rate();
        let _ = self.restore_hdr();
    }
}

impl Drop for DisplayController {
    fn drop(&mut self) {
        self.restore_all();
    }
}

#[cfg(target_os = "windows")]
fn query_monitor_device_name(hwnd: *mut c_void) -> Option<[u16; 32]> {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
    };
    // SAFETY: Standard Win32 `MonitorFromWindow` + `GetMonitorInfoW` with initialized `cbSize`.
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if hmon.is_null() {
            return None;
        }
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, (&raw mut info).cast()) == 0 {
            return None;
        }
        Some(info.szDevice)
    }
}

#[cfg(target_os = "windows")]
fn find_ccd_target_for_device(device_name: &[u16; 32]) -> Option<HdrTargetKey> {
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
        QueryDisplayConfig,
    };

    // SAFETY: Queries active Windows CCD display paths and matches `viewGdiDeviceName` to `device_name`,
    // retrying up to 3 times on `ERROR_INSUFFICIENT_BUFFER` (122) if display topology changes concurrently.
    unsafe {
        const ERROR_INSUFFICIENT_BUFFER_CODE: u32 = 122;
        let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = Vec::new();
        let mut queried = false;
        for _ in 0..3 {
            let mut path_count = 0_u32;
            let mut mode_count = 0_u32;
            if GetDisplayConfigBufferSizes(
                QDC_ONLY_ACTIVE_PATHS,
                &raw mut path_count,
                &raw mut mode_count,
            ) != 0
                || path_count == 0
            {
                return None;
            }
            paths.resize(path_count as usize, std::mem::zeroed());
            modes.resize(mode_count as usize, std::mem::zeroed());
            let qrc = QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &raw mut path_count,
                paths.as_mut_ptr(),
                &raw mut mode_count,
                modes.as_mut_ptr(),
                std::ptr::null_mut(),
            );
            if qrc == 0 {
                paths.truncate(path_count as usize);
                queried = true;
                break;
            }
            if qrc != ERROR_INSUFFICIENT_BUFFER_CODE {
                return None;
            }
        }
        if !queried {
            return None;
        }

        for p in &paths {
            let mut src_name: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
            src_name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&raw mut src_name.header) == 0
                && src_name.viewGdiDeviceName == *device_name
            {
                return Some(HdrTargetKey {
                    adapter_low: p.targetInfo.adapterId.LowPart,
                    adapter_high: p.targetInfo.adapterId.HighPart,
                    target_id: p.targetInfo.id,
                });
            }
        }
        None
    }
}

/// Returns `true` if Windows Advanced Color (HDR) is CURRENTLY active on the monitor hosting `hwnd`.
/// Always returns `false` on SDR displays or when Windows HDR is switched off.
#[must_use]
pub fn is_hdr_active_for_hwnd(hwnd_raw: isize) -> bool {
    #[cfg(target_os = "windows")]
    {
        if hwnd_raw == 0 {
            return false;
        }
        let hwnd = hwnd_raw as *mut c_void;
        let Some(dev) = query_monitor_device_name(hwnd) else {
            return false;
        };
        let Some(key) = find_ccd_target_for_device(&dev) else {
            return false;
        };
        let (supported, enabled) = query_ccd_hdr_info(key);
        supported && enabled
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd_raw;
        false
    }
}

#[cfg(target_os = "windows")]
fn query_ccd_hdr_info(key: HdrTargetKey) -> (bool, bool) {
    use windows_sys::Win32::{
        Devices::Display::{
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_HEADER,
            DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DisplayConfigGetDeviceInfo,
        },
        Foundation::LUID,
    };

    // SAFETY: Queries read-only `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO` for valid CCD target.
    unsafe {
        let mut info: DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO = std::mem::zeroed();
        info.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size: std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
            adapterId: LUID {
                LowPart: key.adapter_low,
                HighPart: key.adapter_high,
            },
            id: key.target_id,
        };
        if DisplayConfigGetDeviceInfo(&raw mut info.header) != 0 {
            return (false, false);
        }
        let bits = info.Anonymous.value;
        let supported = (bits & 0x01) != 0;
        let enabled = (bits & 0x02) != 0;
        (supported, enabled)
    }
}

#[cfg(target_os = "windows")]
fn set_ccd_hdr_state(key: HdrTargetKey, enable: bool) -> bool {
    use windows_sys::Win32::{
        Devices::Display::{
            DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
            DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE, DisplayConfigSetDeviceInfo,
        },
        Foundation::LUID,
    };

    // SAFETY: Toggles Windows Advanced Color (HDR) state on a validated HDR-capable CCD target.
    unsafe {
        let mut state: DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE = std::mem::zeroed();
        state.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
            size: std::mem::size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>() as u32,
            adapterId: LUID {
                LowPart: key.adapter_low,
                HighPart: key.adapter_high,
            },
            id: key.target_id,
        };
        state.Anonymous.value = u32::from(enable);
        DisplayConfigSetDeviceInfo(&raw const state.header) == 0
    }
}

#[cfg(target_os = "windows")]
fn query_current_devmode(
    device_name: &[u16; 32],
) -> Option<windows_sys::Win32::Graphics::Gdi::DEVMODEW> {
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
    };
    // SAFETY: Standard Win32 `EnumDisplaySettingsW(ENUM_CURRENT_SETTINGS)` query.
    unsafe {
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(device_name.as_ptr(), ENUM_CURRENT_SETTINGS, &raw mut dm) == 0 {
            return None;
        }
        Some(dm)
    }
}

#[cfg(target_os = "windows")]
fn enumerate_matching_refresh_rates(
    device_name: &[u16; 32],
    cur: &windows_sys::Win32::Graphics::Gdi::DEVMODEW,
) -> Vec<u32> {
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, EnumDisplaySettingsW};
    let mut rates = Vec::new();
    // SAFETY: Enumerates modes with identical width, height, and bits-per-pixel to avoid resolution shifts.
    unsafe {
        let mut mode_idx = 0_u32;
        loop {
            let mut dm: DEVMODEW = std::mem::zeroed();
            dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            if EnumDisplaySettingsW(device_name.as_ptr(), mode_idx, &raw mut dm) == 0 {
                break;
            }
            mode_idx += 1;
            if dm.dmPelsWidth == cur.dmPelsWidth
                && dm.dmPelsHeight == cur.dmPelsHeight
                && dm.dmBitsPerPel == cur.dmBitsPerPel
                && dm.dmDisplayFrequency >= 23
                && !rates.contains(&dm.dmDisplayFrequency)
            {
                rates.push(dm.dmDisplayFrequency);
            }
        }
    }
    rates
}

#[cfg(target_os = "windows")]
fn apply_refresh_rate(
    device_name: &[u16; 32],
    mut mode: windows_sys::Win32::Graphics::Gdi::DEVMODEW,
    target_hz: u32,
) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{
        ChangeDisplaySettingsExW, DISP_CHANGE_SUCCESSFUL, DM_BITSPERPEL, DM_DISPLAYFREQUENCY,
        DM_PELSHEIGHT, DM_PELSWIDTH,
    };
    mode.dmFields = DM_DISPLAYFREQUENCY | DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL;
    mode.dmDisplayFrequency = target_hz;
    // SAFETY: Applies a verified transient refresh-rate change with `flags = 0` (avoids
    // `CDS_FULLSCREEN` exclusive conflict with borderless D3D11 Flip windows!).
    unsafe {
        ChangeDisplaySettingsExW(
            device_name.as_ptr(),
            &raw const mode,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        ) == DISP_CHANGE_SUCCESSFUL
    }
}

#[cfg(target_os = "windows")]
fn restore_exact_display_mode(
    device_name: &[u16; 32],
    mut orig_mode: windows_sys::Win32::Graphics::Gdi::DEVMODEW,
) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{
        ChangeDisplaySettingsExW, DISP_CHANGE_SUCCESSFUL, DM_BITSPERPEL, DM_DISPLAYFREQUENCY,
        DM_PELSHEIGHT, DM_PELSWIDTH,
    };
    orig_mode.dmFields = DM_DISPLAYFREQUENCY | DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL;
    // SAFETY: Restores the exact saved `DEVMODEW` for ONLY this monitor (avoids full multi-monitor
    // desktop layout rebuild caused by passing `NULL`!).
    unsafe {
        ChangeDisplaySettingsExW(
            device_name.as_ptr(),
            &raw const orig_mode,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        ) == DISP_CHANGE_SUCCESSFUL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_display_controller_seq_invalidation() -> Result<(), &'static str> {
        let mut ctrl = DisplayController::new();
        let s1 = ctrl.issue_seq();
        if !ctrl.is_current_seq(s1) {
            return Err("fresh sequence must be current");
        }
        let s2 = ctrl.issue_seq();
        if ctrl.is_current_seq(s1) || !ctrl.is_current_seq(s2) {
            return Err("stale sequence must be invalidated by newer issue_seq");
        }
        ctrl.cancel_and_restore_all();
        if ctrl.is_current_seq(s2) {
            return Err("cancel_and_restore_all must invalidate in-flight sequence");
        }
        Ok(())
    }

    #[test]
    fn test_auto_refresh_rate_integer_multiple_selection() -> Result<(), &'static str> {
        // 23.976 fps on a 60 Hz monitor that supports [24, 50, 60] -> picks 24 Hz!
        if choose_best_refresh_hz(23.976, 60, &[24, 50, 60]) != Some(24) {
            return Err("expected 24Hz for 23.976fps on 60Hz display");
        }
        // 23.976 fps on a 120 Hz / 144 Hz monitor -> ALREADY an exact integer multiple (5x / 6x) -> None (0 flicker)!
        if choose_best_refresh_hz(23.976, 120, &[24, 60, 120, 144]).is_some() {
            return Err("120Hz is already a clean 5x multiple of 24fps; must not flicker");
        }
        // 23.976 fps on a 60 Hz desktop mode of a 120 Hz monitor -> prefers 120 Hz over 24 Hz (silky cursor)!
        if choose_best_refresh_hz(23.976, 60, &[24, 60, 120]) != Some(120) {
            return Err("should prefer 120Hz over 24Hz when both are clean multiples");
        }
        // 25 fps PAL movie on 60 Hz monitor -> picks 50 Hz!
        if choose_best_refresh_hz(25.0, 60, &[24, 50, 60]) != Some(50) {
            return Err("expected 50Hz for 25fps on 60Hz display");
        }
        // High-refresh VRR display (e.g. 4K 100 Hz RTX G-Sync/FreeSync): MUST return None (0ms blackout!)
        if choose_best_refresh_hz_vrr(59.94, 100, &[50, 60, 100], true).is_some()
            || choose_best_refresh_hz_vrr(23.976, 100, &[24, 50, 60, 100], true).is_some()
        {
            return Err("VRR >= 95Hz display must stay in zero-blackout VRR mode!");
        }
        // Windows GDI integer NTSC modes (`23 Hz` for 23.976 fps, `59 Hz` for 59.94 fps) must be recognized!
        if choose_best_refresh_hz(23.976, 23, &[23, 60]).is_some()
            || choose_best_refresh_hz(59.94, 59, &[59, 60]).is_some()
        {
            return Err("Integer 23Hz / 59Hz Windows NTSC modes are already clean matches!");
        }
        Ok(())
    }
}
