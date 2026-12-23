#![cfg_attr(
    not(target_os = "windows"),
    allow(dead_code, clippy::unused_self, clippy::missing_const_for_fn)
)]

//! Single-HWND Windows 11 `DirectComposition` Multi-Plane Visual Tree + Hybrid CPU `QoS` Host.
//!
//! Sprint 3 Architecture (Zero Dual-Top-Level-HWND Compromise):
//! - **Single Top-Level HWND (`gpui_hwnd`)**: There is strictly ONE top-level desktop window in the
//!   entire process (`WS_EX_NOREDIRECTIONBITMAP`, `WindowBackgroundAppearance::Opaque`).
//! - **Plane 0 — `DirectComposition` Underlay (`CreateTargetForHwnd(gpui_hwnd, topmost = false)`)**:
//!   A 64-byte (`4×4` scaled `4096×`) `#090A0D` Darkroom Obsidian `IDCompositionSurface` bound to
//!   the window's non-topmost `DirectComposition` target, guaranteeing zero desktop bleed or white
//!   flash during cold start, resize, or letterbox transitions at `0.0%` GPU load.
//! - **Plane 1 — Hardware MPO Flip Child Surface (`WS_CHILD | WS_CLIPSIBLINGS`, `WS_EX_NOREDIRECTIONBITMAP`)**:
//!   Parented directly inside `gpui_hwnd` at client `(0, 0, w, h)` and returning `HTTRANSPARENT`
//!   on `WM_NCHITTEST` so the Windows kernel delivers 100% of mouse, wheel, resize, and drag-drop
//!   input directly to `gpui_hwnd` with zero message-relay latency and zero `WM_MOVE` `SetWindowPos` calls.
//!   Hosts `libplacebo` (`vo=gpu-next` + `hwdec=d3d11va` + `d3d11-flip=yes`) zero-copy 10-bit HDR flip swapchain.
//! - **Plane 2 — `DirectComposition` Topmost UI Plane (`CreateTargetForHwnd(gpui_hwnd, topmost = true)`)**:
//!   GPUI's premultiplied-alpha Direct3D 11 UI swapchain, enabling true hardware alpha blending
//!   (translucent optical darkroom glass & cinema vignettes) directly over live 4K HDR video, and
//!   dropping to `0 Hz` (`0` D3D11 presents/sec) whenever the HUD auto-hides.
//! - **Windows 11 Hybrid CPU `QoS` & MMCSS**:
//!   `ThreadQoS::HighPerformance` + `MmcssGuard` (`"Pro Audio"` / `"Playback"`) for P-Core real-time
//!   threads, and `ThreadQoS::Eco` (`EcoQoS`) to pin background index, thumbnail, and disk workers to E-Cores.

use async_channel::Sender;
#[cfg(target_os = "windows")]
use parking_lot::Mutex;
#[cfg(target_os = "windows")]
use std::sync::Arc;
use std::sync::OnceLock;
#[cfg(target_os = "windows")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(target_os = "windows")]
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND as WinHwnd, POINT as WinPoint},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
                ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
            },
            DirectComposition::{
                DCompositionCreateDevice, IDCompositionDevice, IDCompositionScaleTransform,
                IDCompositionSurface, IDCompositionTarget, IDCompositionVisual,
            },
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM},
                IDXGIDevice, IDXGISurface,
            },
        },
    },
    core::Interface,
};

#[cfg(target_os = "windows")]
use windows_sys::Win32::{
    Foundation::{FILETIME, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW},
        Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{
            GetCurrentProcess, GetCurrentThread, GetProcessTimes,
            PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
            SetThreadInformation, ThreadPowerThrottling,
        },
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect,
            GetPropW, GetSystemMetrics, GetWindowRect, HTCAPTION, HTTRANSPARENT, HWND_NOTOPMOST,
            HWND_TOPMOST, IsIconic, IsWindowVisible, IsZoomed, MA_NOACTIVATE, PostQuitMessage,
            RegisterClassW, RemovePropW, SC_MOVE, SM_CXSCREEN, SM_CYSCREEN, SPI_GETWORKAREA,
            SW_HIDE, SW_MAXIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetPropW, SetWindowPos,
            ShowWindow, ShowWindowAsync, SystemParametersInfoW, WM_DESTROY, WM_ERASEBKGND,
            WM_EXITSIZEMOVE, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDOWN,
            WM_SHOWWINDOW, WM_SIZE, WM_SYSCOMMAND, WM_WINDOWPOSCHANGED, WNDCLASSW, WS_CHILD,
            WS_CLIPSIBLINGS, WS_EX_NOPARENTNOTIFY,
        },
    },
};

const SUBCLASS_ID: usize = 0x5341_4B52; // "SAKR"

#[cfg(target_os = "windows")]
const WS_EX_NOREDIRECTIONBITMAP_U32: u32 = 0x0020_0000;

static DEVICE_CHANGE_GEN: AtomicU64 = AtomicU64::new(0);
static DEVICE_CHANGE_WAKER: OnceLock<Sender<WakeSignal>> = OnceLock::new();
#[cfg(target_os = "windows")]
static CORE_AUDIO_NOTIFIER_STARTED: AtomicBool = AtomicBool::new(false);

/// Registers the UI event-loop waker AND installs a zero-polling Windows Core Audio
/// `IMMNotificationClient` callback (`OnDefaultDeviceChanged` / `OnDeviceStateChanged` /
/// `OnDeviceAdded`) so Bluetooth A2DP reconnects and Windows taskbar output switches wake
/// even a `0 Hz` parked UI loop in `< 1 ms` — even when `WM_DEVICECHANGE` never fires.
pub fn register_device_change_waker(tx: Sender<WakeSignal>) {
    let _ = DEVICE_CHANGE_WAKER.set(tx);
    #[cfg(target_os = "windows")]
    install_core_audio_endpoint_notifier();
}

#[cfg(target_os = "windows")]
fn notify_audio_endpoint_changed() {
    DEVICE_CHANGE_GEN.fetch_add(1, Ordering::Release);
    if let Some(tx) = DEVICE_CHANGE_WAKER.get() {
        let _ = tx.try_send(WakeSignal::StateChanged);
    }
}

#[cfg(target_os = "windows")]
fn install_core_audio_endpoint_notifier() {
    if CORE_AUDIO_NOTIFIER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("saker-audio-notify".into())
        .spawn(|| {
            use std::ffi::c_void;
            use windows::Win32::{
                Media::Audio::{
                    IMMDeviceEnumerator, IMMNotificationClient, MMDeviceEnumerator, eRender,
                },
                System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
            };
            use windows_core::{GUID, HRESULT, IUnknown, Interface, PCWSTR};

            #[repr(C)]
            #[derive(Clone, Copy)]
            struct PropertyKey {
                fmtid: GUID,
                pid: u32,
            }

            #[repr(C)]
            struct NotificationClientVtbl {
                query_interface: unsafe extern "system" fn(
                    *mut c_void,
                    *const GUID,
                    *mut *mut c_void,
                ) -> HRESULT,
                add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
                release: unsafe extern "system" fn(*mut c_void) -> u32,
                on_device_state_changed:
                    unsafe extern "system" fn(*mut c_void, PCWSTR, u32) -> HRESULT,
                on_device_added: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
                on_device_removed: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
                on_default_device_changed:
                    unsafe extern "system" fn(*mut c_void, i32, i32, PCWSTR) -> HRESULT,
                on_property_value_changed:
                    unsafe extern "system" fn(*mut c_void, PCWSTR, PropertyKey) -> HRESULT,
            }

            #[repr(C)]
            struct StaticNotificationClient {
                vtbl: *const NotificationClientVtbl,
            }
            // SAFETY: Immutable static COM singleton with atomic-only callbacks.
            unsafe impl Sync for StaticNotificationClient {}

            unsafe extern "system" fn qi(
                this: *mut c_void,
                riid: *const GUID,
                ppv: *mut *mut c_void,
            ) -> HRESULT {
                if ppv.is_null() || riid.is_null() {
                    return HRESULT(0x8000_4003_u32 as i32); // E_POINTER
                }
                // SAFETY: `riid` and `ppv` are non-null COM out-parameters.
                unsafe {
                    let iid = *riid;
                    if iid == IUnknown::IID || iid == IMMNotificationClient::IID {
                        *ppv = this;
                        return HRESULT(0); // S_OK
                    }
                    *ppv = std::ptr::null_mut();
                }
                HRESULT(0x8000_4002_u32 as i32) // E_NOINTERFACE
            }

            unsafe extern "system" fn add_ref(_this: *mut c_void) -> u32 {
                1
            }

            unsafe extern "system" fn release(_this: *mut c_void) -> u32 {
                1
            }

            unsafe extern "system" fn on_state_changed(
                _this: *mut c_void,
                _device_id: PCWSTR,
                _new_state: u32,
            ) -> HRESULT {
                notify_audio_endpoint_changed();
                HRESULT(0)
            }

            unsafe extern "system" fn on_added(_this: *mut c_void, _device_id: PCWSTR) -> HRESULT {
                notify_audio_endpoint_changed();
                HRESULT(0)
            }

            unsafe extern "system" fn on_removed(
                _this: *mut c_void,
                _device_id: PCWSTR,
            ) -> HRESULT {
                notify_audio_endpoint_changed();
                HRESULT(0)
            }

            unsafe extern "system" fn on_default_changed(
                _this: *mut c_void,
                flow: i32,
                _role: i32,
                _default_device_id: PCWSTR,
            ) -> HRESULT {
                if flow == eRender.0 {
                    notify_audio_endpoint_changed();
                }
                HRESULT(0)
            }

            unsafe extern "system" fn on_prop_changed(
                _this: *mut c_void,
                _device_id: PCWSTR,
                _key: PropertyKey,
            ) -> HRESULT {
                HRESULT(0)
            }

            static VTBL: NotificationClientVtbl = NotificationClientVtbl {
                query_interface: qi,
                add_ref,
                release,
                on_device_state_changed: on_state_changed,
                on_device_added: on_added,
                on_device_removed: on_removed,
                on_default_device_changed: on_default_changed,
                on_property_value_changed: on_prop_changed,
            };
            static CLIENT: StaticNotificationClient = StaticNotificationClient {
                vtbl: &raw const VTBL,
            };

            // SAFETY: Initializes COM MTA on this dedicated thread, registers our immortal static
            // `IMMNotificationClient` with Windows Core Audio, and parks indefinitely at 0% CPU so
            // `enumerator` remains alive for the process lifetime.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let Ok(enumerator): windows_core::Result<IMMDeviceEnumerator> =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                else {
                    return;
                };
                let client_raw = (&raw const CLIENT).cast::<c_void>().cast_mut();
                let client = IMMNotificationClient::from_raw(client_raw);
                if enumerator
                    .RegisterEndpointNotificationCallback(&client)
                    .is_ok()
                {
                    loop {
                        std::thread::park();
                    }
                }
            }
        });
}

#[must_use]
pub fn device_change_gen() -> u64 {
    DEVICE_CHANGE_GEN.load(Ordering::Acquire)
}

/// Queries Windows Core Audio (`IMMDeviceEnumerator::GetDefaultAudioEndpoint`) for the active
/// default multimedia audio render endpoint ID (returns `None` when no speaker/headphone/BT is active).
#[must_use]
pub fn query_default_audio_render_endpoint_id() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::{
            Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender},
            System::Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
            },
        };

        // SAFETY: Queries standard Windows Core Audio COM singleton for default render endpoint ID
        // and frees the returned `PWSTR` with `CoTaskMemFree`.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let dev = enumerator
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .ok()?;
            let id_pwstr = dev.GetId().ok()?;
            let id_str = id_pwstr.to_string().ok();
            CoTaskMemFree(Some(id_pwstr.0.cast()));
            id_str
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Probes the active Windows Core Audio default render endpoint via
/// `IAudioClient::IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE)` to determine which IEC-61937
/// bitstream passthrough codecs it genuinely supports:
/// - **HDMI eARC / AVR (Dolby MLP 8ch@192kHz supported)**: `c"ac3,eac3,dts,dts-hd,truehd"`
/// - **S/PDIF Optical / HDMI ARC (Dolby Digital 2ch@48kHz only)**: `c"ac3,dts"`
/// - **Bluetooth / Headphones / USB DAC / PCM-only Display**: `c""` (bypass passthrough so
///   `libmpv` decodes directly to lossless WASAPI PCM instead of failing over to `ao=null`!).
#[must_use]
pub fn default_audio_endpoint_spdif_codecs() -> &'static std::ffi::CStr {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::{
            Media::{
                Audio::{
                    AUDCLNT_SHAREMODE_EXCLUSIVE, IAudioClient, IMMDeviceEnumerator,
                    MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
                    eMultimedia, eRender,
                },
                KernelStreaming::{
                    KSDATAFORMAT_SUBTYPE_IEC61937_DOLBY_DIGITAL,
                    KSDATAFORMAT_SUBTYPE_IEC61937_DOLBY_MLP, WAVE_FORMAT_EXTENSIBLE,
                },
            },
            System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
        };

        const fn make_iec61937_fmt(
            channels: u16,
            sample_rate: u32,
            channel_mask: u32,
            sub_format: windows_core::GUID,
        ) -> WAVEFORMATEXTENSIBLE {
            let block_align = channels * 2;
            WAVEFORMATEXTENSIBLE {
                Format: WAVEFORMATEX {
                    wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                    nChannels: channels,
                    nSamplesPerSec: sample_rate,
                    nAvgBytesPerSec: sample_rate * (block_align as u32),
                    nBlockAlign: block_align,
                    wBitsPerSample: 16,
                    cbSize: 22,
                },
                Samples: WAVEFORMATEXTENSIBLE_0 {
                    wValidBitsPerSample: 16,
                },
                dwChannelMask: channel_mask,
                SubFormat: sub_format,
            }
        }

        // SAFETY: Standard read-only WASAPI COM format capability probe on the default render
        // endpoint; `IsFormatSupported` with `None` closest-match pointer never allocates memory.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(enumerator): windows_core::Result<IMMDeviceEnumerator> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return c"";
            };
            let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
                return c"";
            };
            let Ok(client) = dev.Activate::<IAudioClient>(CLSCTX_ALL, None) else {
                return c"";
            };

            let fmt_mlp = make_iec61937_fmt(
                8,
                192_000,
                0x63F, // 7.1 (FL|FR|FC|LFE|BL|BR|SL|SR)
                KSDATAFORMAT_SUBTYPE_IEC61937_DOLBY_MLP,
            );
            let supports_hbr = client
                .IsFormatSupported(
                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                    (&raw const fmt_mlp).cast::<WAVEFORMATEX>(),
                    None,
                )
                .is_ok();
            if supports_hbr {
                return c"ac3,eac3,dts,dts-hd,truehd";
            }

            let fmt_ac3 = make_iec61937_fmt(
                2,
                48_000,
                0x3, // Stereo carrier (FL|FR)
                KSDATAFORMAT_SUBTYPE_IEC61937_DOLBY_DIGITAL,
            );
            let supports_spdif = client
                .IsFormatSupported(
                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                    (&raw const fmt_ac3).cast::<WAVEFORMATEX>(),
                    None,
                )
                .is_ok();
            if supports_spdif {
                return c"ac3,dts";
            }

            c""
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        c""
    }
}

/// Queries the active Windows Core Audio render endpoint's hardware mix format `(channels, sample_rate)`.
/// Returns `(0, 0)` if no active render endpoint is available.
#[must_use]
pub fn query_default_audio_mix_caps() -> (u32, u32) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::{
            Media::Audio::{
                IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
            },
            System::Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
            },
        };

        // SAFETY: Read-only WASAPI `GetMixFormat` query; returned `WAVEFORMATEX*` is freed via `CoTaskMemFree`.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(enumerator): windows_core::Result<IMMDeviceEnumerator> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return (0, 0);
            };
            let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
                return (0, 0);
            };
            let Ok(client) = dev.Activate::<IAudioClient>(CLSCTX_ALL, None) else {
                return (0, 0);
            };
            let Ok(fmt_ptr) = client.GetMixFormat() else {
                return (0, 0);
            };
            if fmt_ptr.is_null() {
                return (0, 0);
            }
            let ch = u32::from((*fmt_ptr).nChannels);
            let sr = (*fmt_ptr).nSamplesPerSec;
            CoTaskMemFree(Some(fmt_ptr.cast()));
            (ch, sr)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        (0, 0)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum WakeSignal {
    StateChanged,
}

/// Windows 11 Hybrid CPU Thread Quality-of-Service scheduling class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadQoS {
    /// Unthrottled P-Core execution for interactive seek & playback event loops.
    HighPerformance,
    /// Efficiency-core (`EcoQoS`) execution for background thumbnailing, indexing, and disk I/O.
    Eco,
}

/// Applies Windows 11 Hybrid CPU `ThreadPowerThrottling` (`EcoQoS` E-Core pinning vs `HighQoS` P-Core).
pub fn set_current_thread_qos(qos: ThreadQoS) {
    #[cfg(target_os = "windows")]
    {
        let state_mask = match qos {
            ThreadQoS::HighPerformance => 0,
            ThreadQoS::Eco => PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: state_mask,
        };
        // SAFETY: `GetCurrentThread()` pseudo-handle and `PROCESS_POWER_THROTTLING_STATE` layout match
        // Win32 `SetThreadInformation(ThreadPowerThrottling)` specification.
        unsafe {
            let _ = SetThreadInformation(
                GetCurrentThread(),
                ThreadPowerThrottling,
                (&raw const state).cast::<std::ffi::c_void>(),
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = qos;
    }
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct CachedPlaneSize {
    w: i32,
    h: i32,
    shown: bool,
}

/// Retains the `DirectComposition` underlay visual tree (`CreateTargetForHwnd(gpui_hwnd, false)`)
/// painting a 64-byte `#090A0D` Darkroom Obsidian base plane beneath all child swapchains.
#[cfg(target_os = "windows")]
struct DcompObsidianUnderlay {
    _d3d_device: ID3D11Device,
    _comp_device: IDCompositionDevice,
    _comp_target: IDCompositionTarget,
    _root_visual: IDCompositionVisual,
    _surface: IDCompositionSurface,
    _scale_tx: IDCompositionScaleTransform,
}

#[cfg(target_os = "windows")]
impl DcompObsidianUnderlay {
    fn attach(gpui_hwnd: HWND) -> Option<Self> {
        // SAFETY: Initializes a dedicated BGRA-capable hardware D3D11 device and binds a 4x4
        // `#090A0D` DirectComposition surface to `gpui_hwnd`'s non-topmost (`topmost = false`)
        // composition target slot (GPUI owns `topmost = true`). Any failure degrades gracefully.
        unsafe {
            let mut d3d_dev: Option<ID3D11Device> = None;
            let mut d3d_ctx: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&raw mut d3d_dev),
                None,
                Some(&raw mut d3d_ctx),
            )
            .ok()?;
            let d3d_device = d3d_dev?;
            let d3d_context = d3d_ctx?;
            let dxgi_device: IDXGIDevice = d3d_device.cast().ok()?;

            let comp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device).ok()?;
            let comp_target: IDCompositionTarget = comp_device
                .CreateTargetForHwnd(WinHwnd(gpui_hwnd), false)
                .ok()?;
            let root_visual: IDCompositionVisual = comp_device.CreateVisual().ok()?;
            let surface: IDCompositionSurface = comp_device
                .CreateSurface(4, 4, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_IGNORE)
                .ok()?;

            let mut offset = WinPoint::default();
            let dxgi_surf: IDXGISurface = surface.BeginDraw(None, &raw mut offset).ok()?;
            if let Ok(tex) = dxgi_surf.cast::<ID3D11Texture2D>() {
                let mut rtv: Option<ID3D11RenderTargetView> = None;
                if d3d_device
                    .CreateRenderTargetView(&tex, None, Some(&raw mut rtv))
                    .is_ok()
                    && let Some(ref view) = rtv
                {
                    // Saker Darkroom Obsidian `#090A0D`
                    let obsidian = [9.0_f32 / 255.0, 10.0_f32 / 255.0, 13.0_f32 / 255.0, 1.0_f32];
                    d3d_context.ClearRenderTargetView(view, &obsidian);
                }
            }
            let _ = surface.EndDraw();

            let scale_tx: IDCompositionScaleTransform = comp_device.CreateScaleTransform().ok()?;
            scale_tx.SetScaleX2(4096.0).ok()?;
            scale_tx.SetScaleY2(4096.0).ok()?;

            root_visual.SetContent(&surface).ok()?;
            root_visual.SetTransform(&scale_tx).ok()?;
            comp_target.SetRoot(&root_visual).ok()?;
            comp_device.Commit().ok()?;

            Some(Self {
                _d3d_device: d3d_device,
                _comp_device: comp_device,
                _comp_target: comp_target,
                _root_visual: root_visual,
                _surface: surface,
                _scale_tx: scale_tx,
            })
        }
    }
}

#[cfg(target_os = "windows")]
struct SharedHostState {
    gpui_hwnd: HWND,
    video_hwnd: HWND,
    visible: AtomicBool,
    subclass_ref_claimed: AtomicBool,
    cached_size: Mutex<CachedPlaneSize>,
    saved_normal_rect: Mutex<Option<RECT>>,
    underlay: Mutex<Option<DcompObsidianUnderlay>>,
}

#[cfg(target_os = "windows")]
// SAFETY: Win32 HWNDs are thread-safe window handles; DirectComposition COM objects are sealed inside
// `_underlay: Mutex<...>` and dropped deterministically on teardown.
unsafe impl Send for SharedHostState {}

#[cfg(target_os = "windows")]
// SAFETY: Same as `Send`.
unsafe impl Sync for SharedHostState {}

pub struct NativeVideoHost {
    #[cfg(target_os = "windows")]
    state: Arc<SharedHostState>,
    #[cfg(target_os = "windows")]
    state_raw: std::sync::atomic::AtomicPtr<SharedHostState>,
    #[cfg(target_os = "windows")]
    subclass_detached: AtomicBool,
    #[cfg(not(target_os = "windows"))]
    ns_view: i64,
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

        // Plane 0: Attach DirectComposition non-topmost `#090A0D` obsidian underlay to `gpui_hwnd`.
        let underlay = DcompObsidianUnderlay::attach(gpui_hwnd);

        // Plane 1: Create `WS_CHILD` DirectComposition hardware MPO flip surface inside `gpui_hwnd`!
        // Zero second top-level window — moves 1:1 atomically inside `gpui_hwnd`'s DWM visual tree!
        // SAFETY: Standard Win32 child class registration and `WS_CHILD` creation parented to `gpui_hwnd`.
        let video_hwnd = unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null());
            let class_name: Vec<u16> = "SakerDcompVideoPlane\0".encode_utf16().collect();

            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(video_plane_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            let _ = RegisterClassW(&raw const wc);

            let (w, h) = query_client_size(gpui_hwnd);
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP_U32 | WS_EX_NOPARENTNOTIFY,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                w.max(160),
                h.max(90),
                gpui_hwnd,
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return Err("CreateWindowExW failed for SakerDcompVideoPlane".into());
            }
            ShowWindow(hwnd, SW_HIDE);
            hwnd
        };

        let state = Arc::new(SharedHostState {
            gpui_hwnd,
            video_hwnd,
            visible: AtomicBool::new(false),
            subclass_ref_claimed: AtomicBool::new(false),
            cached_size: Mutex::new(CachedPlaneSize::default()),
            saved_normal_rect: Mutex::new(None),
            underlay: Mutex::new(underlay),
        });
        let state_raw = Arc::into_raw(state.clone());

        // SAFETY: `gpui_hwnd` is valid on the UI thread; `state_raw` outlives the subclass hook.
        let ok = unsafe {
            SetWindowSubclass(
                gpui_hwnd,
                Some(gpui_resize_subclass_proc),
                SUBCLASS_ID,
                state_raw as usize,
            )
        };
        if ok == 0 {
            // SAFETY: Clean up raw Arc pointer and child HWND on subclass registration failure.
            unsafe {
                let _ = Arc::from_raw(state_raw);
                DestroyWindow(video_hwnd);
            }
            return Err("SetWindowSubclass failed on GPUI window".into());
        }

        Ok(Self {
            state,
            state_raw: std::sync::atomic::AtomicPtr::new(state_raw.cast_mut()),
            subclass_detached: AtomicBool::new(false),
        })
    }

    #[cfg(not(target_os = "windows"))]
    #[allow(clippy::unnecessary_wraps)]
    pub fn attach_to_gpui_window(ns_view_raw: isize) -> Result<Self, String> {
        Ok(Self {
            ns_view: ns_view_raw as i64,
        })
    }

    #[must_use]
    pub fn wid(&self) -> i64 {
        #[cfg(target_os = "windows")]
        {
            self.state.video_hwnd as isize as i64
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.ns_view
        }
    }

    /// Queries the live client area `(width, height)` in physical pixels of the video host HWND.
    #[must_use]
    pub fn client_size(&self) -> (f32, f32) {
        #[cfg(target_os = "windows")]
        {
            let mut rc = windows_sys::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            // SAFETY: `self.state.video_hwnd` is owned by this process and valid until `Drop`.
            let ok = unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(
                    self.state.video_hwnd,
                    &raw mut rc,
                )
            };
            if ok != 0 {
                let w = (rc.right - rc.left).max(1) as f32;
                let h = (rc.bottom - rc.top).max(1) as f32;
                return (w, h);
            }
            (1920.0, 1080.0)
        }
        #[cfg(not(target_os = "windows"))]
        {
            (1920.0, 1080.0)
        }
    }

    pub fn set_visible(&self, show: bool) {
        #[cfg(target_os = "windows")]
        {
            let prev = self.state.visible.swap(show, Ordering::SeqCst);
            if prev != show || show {
                // SAFETY: `gpui_hwnd` and child `video_hwnd` are owned by this process and valid until `Drop`.
                unsafe { sync_video_plane(&self.state, show) };
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = show;
        }
    }

    /// Removes the Win32 resize subclass hook strictly on the UI thread that owns `gpui_hwnd`,
    /// reclaiming `state_raw` ONLY when `RemoveWindowSubclass` reports success (zero dangling `ref_data`!).
    pub fn detach_subclass_on_ui_thread(&self) {
        #[cfg(target_os = "windows")]
        {
            if self.subclass_detached.load(Ordering::Acquire)
                || self.state.subclass_ref_claimed.load(Ordering::Acquire)
            {
                return;
            }
            // SAFETY: Called on the GPUI UI thread that created `gpui_hwnd`.
            let removed = unsafe {
                RemoveWindowSubclass(
                    self.state.gpui_hwnd,
                    Some(gpui_resize_subclass_proc),
                    SUBCLASS_ID,
                )
            };
            if removed != 0 {
                self.subclass_detached.store(true, Ordering::Release);
                let raw = self.state_raw.swap(std::ptr::null_mut(), Ordering::AcqRel);
                if !raw.is_null() && !self.state.subclass_ref_claimed.swap(true, Ordering::AcqRel) {
                    // SAFETY: Subclass is removed and `subclass_ref_claimed` transitioned `false -> true`
                    // once, reclaiming the dedicated subclass `Arc` strong reference safely.
                    unsafe {
                        let _ = Arc::from_raw(raw.cast_const());
                    }
                }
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

    /// Immediately hides the window and posts clean Win32 quit during graceful app exit.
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
        #[cfg(target_os = "windows")]
        {
            let state = self.state.clone();
            move |enable| {
                Self::apply_pip_on_state(&state, enable);
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            move |_enable| {}
        }
    }

    #[cfg(target_os = "windows")]
    fn apply_pip_on_state(state: &SharedHostState, enable: bool) {
        let hwnd = state.gpui_hwnd;
        // SAFETY: Single top-level `hwnd`; child `video_hwnd` travels atomically with `gpui_hwnd`
        // into/out of the `HWND_TOPMOST` band with zero secondary Z-order juggling!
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
            } else {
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
            sync_video_plane(state, show);
        }
    }

    pub fn sync_now(&self) {
        #[cfg(target_os = "windows")]
        {
            let show = self.state.visible.load(Ordering::SeqCst);
            // SAFETY: Both HWNDs are valid until `Drop`.
            unsafe {
                sync_video_plane(&self.state, show);
            }
        }
    }
}

impl Drop for NativeVideoHost {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        {
            self.detach_subclass_on_ui_thread();
            // SAFETY: Always dropped on the GPUI UI thread that created `video_hwnd`.
            // `state_raw` is ONLY reclaimed inside `detach_subclass_on_ui_thread` when
            // `RemoveWindowSubclass` succeeded, preventing dangling `ref_data` access.
            unsafe {
                if !self.state.video_hwnd.is_null() {
                    DestroyWindow(self.state.video_hwnd);
                }
                let _ = self.state.underlay.lock().take();
            }
        }
    }
}

/// Brings a GPUI window to the foreground even before `NativeVideoHost` is lazily created.
/// Uses the full Win32 activation sequence (`ShowWindow` -> `BringWindowToTop` -> `SetForegroundWindow`,
/// with `AttachThreadInput` + Z-order nudge fallback) so files opened from Explorer or file dialogs
/// never get stranded behind the previously active window.
pub fn bring_hwnd_to_front(gpui_hwnd_raw: isize) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SW_SHOW,
        };

        let hwnd = gpui_hwnd_raw as HWND;
        if hwnd.is_null() {
            return;
        }
        // SAFETY: Standard Win32 foreground activation on our own main HWND.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            let _ = BringWindowToTop(hwnd);
            if SetForegroundWindow(hwnd) == 0 {
                let fg_hwnd = GetForegroundWindow();
                let fg_tid = if fg_hwnd.is_null() {
                    0
                } else {
                    GetWindowThreadProcessId(fg_hwnd, std::ptr::null_mut())
                };
                let cur_tid = GetCurrentThreadId();
                let attached =
                    fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                let _ = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
                if attached {
                    let _ = AttachThreadInput(cur_tid, fg_tid, 0);
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = gpui_hwnd_raw;
    }
}

/// Moves the single top-level GPUI window synchronously by `(step_dx, step_dy)` physical pixels while
/// preserving its current size and Z-order band (`HWND_TOPMOST` in `PiP`, normal in Windowed mode).
/// Because `video_hwnd` is now a `WS_CHILD` plane inside `gpui_hwnd`'s `DirectComposition` visual tree,
/// DWM moves both UI and video planes atomically in 0 extra `SetWindowPos` calls!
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
        0x0219 => {
            // `WM_DEVICECHANGE`: Bluetooth A2DP / USB DAC / HDMI audio endpoint arrival/removal!
            const DBT_DEVNODES_CHANGED: usize = 0x0007;
            const DBT_DEVICEARRIVAL: usize = 0x8000;
            const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;
            if wparam == DBT_DEVNODES_CHANGED
                || wparam == DBT_DEVICEARRIVAL
                || wparam == DBT_DEVICEREMOVECOMPLETE
            {
                DEVICE_CHANGE_GEN.fetch_add(1, Ordering::Release);
                if let Some(tx) = DEVICE_CHANGE_WAKER.get() {
                    let _ = tx.try_send(WakeSignal::StateChanged);
                }
            }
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

/// Enables Windows 11 `PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION` when idle/paused so
/// `libmpv`/`WASAPI` never force system-wide `1 ms` timer ticks when no active video is playing.
pub fn set_process_timer_coalescing(coalesce: bool) {
    #[cfg(target_os = "windows")]
    {
        const IGNORE_TIMER_RESOLUTION: u32 = 0x0000_0004;
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: IGNORE_TIMER_RESOLUTION,
            StateMask: if coalesce { IGNORE_TIMER_RESOLUTION } else { 0 },
        };
        // SAFETY: `GetCurrentProcess()` pseudo-handle + documented Win11 `ProcessPowerThrottling` struct.
        unsafe {
            let _ = SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                (&raw const state).cast::<std::ffi::c_void>(),
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = coalesce;
    }
}

pub fn set_display_keep_awake(keep_awake: bool) {
    set_process_timer_coalescing(!keep_awake);
    #[cfg(target_os = "windows")]
    {
        static KEEP_AWAKE_DESIRED: AtomicBool = AtomicBool::new(false);
        static KEEP_AWAKE_WORKER: OnceLock<Option<std::thread::Thread>> = OnceLock::new();

        KEEP_AWAKE_DESIRED.store(keep_awake, Ordering::Release);
        // Win32 `SetThreadExecutionState(ES_CONTINUOUS | ...)` is stored per-thread in the kernel:
        // clearing `ES_CONTINUOUS` on an event/worker thread never clears a flag previously set on
        // the UI thread. Route all state transitions onto one dedicated parked owner thread (spawned
        // lazily only when `keep_awake == true`, costing 0 threads in idle Welcome / Music Mode).
        if !keep_awake && KEEP_AWAKE_WORKER.get().is_none() {
            return;
        }
        let worker = KEEP_AWAKE_WORKER.get_or_init(|| {
            std::thread::Builder::new()
                .name("saker-keep-awake".into())
                .spawn(|| {
                    let mut applied = false;
                    loop {
                        let want = KEEP_AWAKE_DESIRED.load(Ordering::Acquire);
                        if want != applied {
                            // SAFETY: `SetThreadExecutionState` is always called on this single
                            // dedicated owner thread so `ES_DISPLAY_REQUIRED` can never leak across threads.
                            unsafe {
                                if want {
                                    SetThreadExecutionState(
                                        ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED,
                                    );
                                } else {
                                    SetThreadExecutionState(ES_CONTINUOUS);
                                }
                            }
                            applied = want;
                        }
                        if KEEP_AWAKE_DESIRED.load(Ordering::Acquire) == applied {
                            std::thread::park();
                        }
                    }
                })
                .ok()
                .map(|jh| jh.thread().clone())
        });
        if let Some(th) = worker {
            th.unpark();
        } else {
            // Fallback only if OS thread creation failed under extreme resource exhaustion.
            // SAFETY: Stateless per-thread Win32 power-management call.
            unsafe {
                if keep_awake {
                    SetThreadExecutionState(
                        ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED,
                    );
                } else {
                    SetThreadExecutionState(ES_CONTINUOUS);
                }
            }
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
    /// Registers the calling thread with Windows MMCSS `"Pro Audio"` hardware-interrupt class
    /// (falling back to `"Playback"` if `"Pro Audio"` quota is restricted) and P-Core `HighPerformance` `QoS`.
    #[must_use]
    pub fn register_pro_audio() -> Self {
        set_current_thread_qos(ThreadQoS::HighPerformance);
        Self::register_profile(&["Pro Audio\0", "Playback\0"])
    }

    #[must_use]
    pub fn register_playback() -> Self {
        set_current_thread_qos(ThreadQoS::HighPerformance);
        Self::register_profile(&["Playback\0"])
    }

    #[cfg(target_os = "windows")]
    fn register_profile(profiles: &[&str]) -> Self {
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
                for profile in profiles {
                    let task_name: Vec<u16> = profile.encode_utf16().collect();
                    let mut task_idx: u32 = 0;
                    let handle = reg_fn(task_name.as_ptr(), &raw mut task_idx);
                    if !handle.is_null() {
                        return Self {
                            task_handle: handle,
                            revert_fn: Some(rev_fn),
                        };
                    }
                }
            }
            Self {
                task_handle: std::ptr::null_mut(),
                revert_fn: None,
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn register_profile(_profiles: &[&str]) -> Self {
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
unsafe fn query_client_size(hwnd: HWND) -> (i32, i32) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: Caller guarantees `hwnd` is valid; `rc` is stack-allocated.
    unsafe { GetClientRect(hwnd, &raw mut rc) };
    let w = (rc.right - rc.left).max(0);
    let h = (rc.bottom - rc.top).max(0);
    (w, h)
}

#[cfg(target_os = "windows")]
unsafe fn sync_video_plane(state: &SharedHostState, visible: bool) {
    let gpui_hwnd = state.gpui_hwnd;
    let video_hwnd = state.video_hwnd;
    if gpui_hwnd.is_null() || video_hwnd.is_null() {
        return;
    }
    // SAFETY: Caller guarantees both HWNDs are valid window handles.
    let gpui_minimized = unsafe { IsIconic(gpui_hwnd) != 0 };

    if !visible || gpui_minimized {
        let mut cache = state.cached_size.lock();
        if cache.shown {
            // SAFETY: Valid child `video_hwnd`.
            unsafe { ShowWindow(video_hwnd, SW_HIDE) };
            cache.shown = false;
        }
        return;
    }

    // SAFETY: Valid `gpui_hwnd`.
    let (w, h) = unsafe { query_client_size(gpui_hwnd) };
    if w <= 0 || h <= 0 {
        let mut cache = state.cached_size.lock();
        if cache.shown {
            // SAFETY: Valid child `video_hwnd`.
            unsafe { ShowWindow(video_hwnd, SW_HIDE) };
            cache.shown = false;
        }
        return;
    }

    let target = CachedPlaneSize { w, h, shown: true };
    let mut cache = state.cached_size.lock();
    if *cache == target {
        return;
    }
    let size_changed = cache.w != w || cache.h != h;
    let show_changed = !cache.shown;
    *cache = target;
    drop(cache);

    // SAFETY: Resizes child `video_hwnd` inside `gpui_hwnd` client `(0, 0)` ONLY when client
    // dimensions actually changed — `WM_MOVE` performs ZERO Win32 calls!
    unsafe {
        if size_changed {
            SetWindowPos(
                video_hwnd,
                std::ptr::null_mut(),
                0,
                0,
                w,
                h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        if show_changed || IsWindowVisible(video_hwnd) == 0 {
            ShowWindow(video_hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn video_plane_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // Kernel-level hit-test transparency: routes 100% of mouse hover, clicks, double-clicks,
        // wheel scrolling, resize edges, and drag-and-drop straight to parent `gpui_hwnd`!
        WM_NCHITTEST => return HTTRANSPARENT as LRESULT,
        WM_ERASEBKGND => return 1,
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        _ => {}
    }
    // SAFETY: Standard default Win32 message dispatch.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn gpui_resize_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid_subclass: usize,
    ref_data: usize,
) -> LRESULT {
    // Hold an independent strong `Arc<SharedHostState>` across `DefSubclassProc` so nested
    // re-entrant `detach_subclass_on_ui_thread` / `WM_NCDESTROY` calls can never invalidate `state`!
    let state_guard: Option<Arc<SharedHostState>> = if ref_data != 0 {
        let ptr = ref_data as *const SharedHostState;
        // SAFETY: `ref_data` holds a live `Arc::into_raw` reference for as long as this subclass
        // remains installed on `gpui_hwnd`'s single UI thread.
        unsafe {
            Arc::increment_strong_count(ptr);
            Some(Arc::from_raw(ptr))
        }
    } else {
        None
    };

    if msg == WM_NCDESTROY
        && let Some(ref state) = state_guard
    {
        // SAFETY: Final message on `hwnd`; remove subclass hook and reclaim its dedicated `Arc` count once.
        let removed =
            unsafe { RemoveWindowSubclass(hwnd, Some(gpui_resize_subclass_proc), SUBCLASS_ID) };
        if removed != 0 && !state.subclass_ref_claimed.swap(true, Ordering::AcqRel) {
            // SAFETY: Subclass removed and `subclass_ref_claimed` transitioned `false -> true` once.
            unsafe {
                let _ = Arc::from_raw(ref_data as *const SharedHostState);
            }
        }
    }

    // SAFETY: Standard Win32 subclass chain invocation.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if let Some(ref state) = state_guard
        && !state.subclass_ref_claimed.load(Ordering::Acquire)
    {
        match msg {
            WM_SIZE | WM_WINDOWPOSCHANGED | WM_EXITSIZEMOVE | WM_SHOWWINDOW => {
                let show = state.visible.load(Ordering::Acquire);
                // SAFETY: Subclass is still attached (`!subclass_ref_claimed`), so both HWNDs are valid.
                unsafe { sync_video_plane(state, show) };
            }
            WM_DESTROY => {
                // SAFETY: Hide child plane immediately when main window is destroyed.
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
    #[cfg(not(target_os = "windows"))]
    {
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
    }
    "—".into()
}

/// Requests the OS to trim cold/unused pages from the process working set (`K32EmptyWorkingSet`
/// on Windows, `malloc_zone_pressure_relief` on macOS) when settling into idle Welcome or Pure-Rust
/// Music Mode, keeping resident RSS minimal without freeing live audio/UI objects.
pub fn trim_process_working_set() {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: `GetCurrentProcess()` returns the valid pseudo-handle `-1`; `K32EmptyWorkingSet`
        // safely hints the OS memory manager to trim cold pages from the current process.
        unsafe {
            let _ = K32EmptyWorkingSet(GetCurrentProcess());
        }
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: Passing NULL trims all default macOS malloc zones cleanly.
        unsafe {
            let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
}

/// Instant native Darkroom Obsidian (`#080A0F`) Win32 pre-window displayed at `t ~ 1ms`
/// BEFORE GPUI's `Application::new()` initializes DirectWrite & D3D11, eliminating the ~450ms
/// blank startup wait with exact centered geometry and Windows 11 rounded corners.
pub struct InstantBootShell {
    #[cfg(target_os = "windows")]
    hwnd: Arc<std::sync::atomic::AtomicIsize>,
    #[cfg(target_os = "windows")]
    dismissed: Arc<AtomicBool>,
}

impl InstantBootShell {
    #[must_use]
    pub fn spawn(logical_w: f32, logical_h: f32) -> Self {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::Graphics::Gdi::CreateSolidBrush;
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                DispatchMessageW, GetMessageW, MSG, PostMessageW, PostQuitMessage, SetTimer,
                TranslateMessage, WM_CLOSE, WM_TIMER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
            };

            let hwnd_slot = Arc::new(std::sync::atomic::AtomicIsize::new(0));
            let dismissed = Arc::new(AtomicBool::new(false));
            let t_hwnd = hwnd_slot.clone();
            let t_dismissed = dismissed.clone();

            let _ = std::thread::Builder::new()
                .name("saker-boot-shell".into())
                .spawn(move || {
                    unsafe extern "system" fn boot_wnd_proc(
                        hwnd: HWND,
                        msg: u32,
                        wp: WPARAM,
                        lp: LPARAM,
                    ) -> LRESULT {
                        match msg {
                            WM_CLOSE | WM_TIMER => {
                                // SAFETY: Valid `hwnd` inside its own window procedure.
                                unsafe {
                                    DestroyWindow(hwnd);
                                }
                                0
                            }
                            WM_DESTROY => {
                                // SAFETY: Terminates only this dedicated boot-shell thread's message loop.
                                unsafe {
                                    PostQuitMessage(0);
                                }
                                0
                            }
                            _ => {
                                // SAFETY: Standard Win32 default window procedure forwarding.
                                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
                            }
                        }
                    }

                    if t_dismissed.load(Ordering::Acquire) {
                        return;
                    }

                    let class_name: Vec<u16> = "SakerBootShellClass\0".encode_utf16().collect();
                    let title: Vec<u16> = "Saker\0".encode_utf16().collect();
                    // SAFETY: Registers a lightweight darkroom `#080A0F` Win32 popup window class
                    // and pumps messages on its own thread until `dismiss()` or 2.5s safety timer.
                    unsafe {
                        type DwmSetAttrFn = unsafe extern "system" fn(
                            HWND,
                            u32,
                            *const std::ffi::c_void,
                            u32,
                        )
                            -> i32;
                        let hinst = GetModuleHandleW(std::ptr::null());
                        // COLORREF is 0x00BBGGRR -> #080A0F = 0x000F0A08
                        let bg_brush = CreateSolidBrush(0x000F_0A08);
                        let wc = WNDCLASSW {
                            style: CS_HREDRAW | CS_VREDRAW,
                            lpfnWndProc: Some(boot_wnd_proc),
                            cbClsExtra: 0,
                            cbWndExtra: 0,
                            hInstance: hinst,
                            hIcon: std::ptr::null_mut(),
                            hCursor: std::ptr::null_mut(),
                            hbrBackground: bg_brush,
                            lpszMenuName: std::ptr::null(),
                            lpszClassName: class_name.as_ptr(),
                        };
                        let _ = RegisterClassW(&raw const wc);

                        // Query primary monitor work area so pre-window centers identically to GPUI
                        let mut wa: RECT = std::mem::zeroed();
                        let (wa_x, wa_y, wa_w, wa_h) =
                            if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut wa).cast(), 0)
                                != 0
                            {
                                (wa.left, wa.top, wa.right - wa.left, wa.bottom - wa.top)
                            } else {
                                (
                                    0,
                                    0,
                                    GetSystemMetrics(SM_CXSCREEN),
                                    GetSystemMetrics(SM_CYSCREEN),
                                )
                            };

                        // Resolve system DPI via user32!GetDpiForSystem (Windows 10 1607+)
                        let dpi = {
                            type GetDpiForSystemFn = unsafe extern "system" fn() -> u32;
                            let u32_mod = LoadLibraryW(
                                "user32.dll\0".encode_utf16().collect::<Vec<u16>>().as_ptr(),
                            );
                            if !u32_mod.is_null()
                                && let Some(p) =
                                    GetProcAddress(u32_mod, c"GetDpiForSystem".as_ptr().cast())
                            {
                                let f: GetDpiForSystemFn = std::mem::transmute(p);
                                f().max(96)
                            } else {
                                96
                            }
                        };
                        let scale = dpi as f32 / 96.0;
                        let phys_w = (logical_w * scale).round() as i32;
                        let phys_h = (logical_h * scale).round() as i32;
                        let x = wa_x + (wa_w - phys_w) / 2;
                        let y = wa_y + (wa_h - phys_h) / 2;

                        // Use `WS_EX_NOACTIVATE` + `SW_SHOWNOACTIVATE` so the instant pre-window never
                        // steals foreground activation onto this helper thread (which would cause
                        // Windows to return focus to Explorer when `DestroyWindow` runs, hiding the
                        // real GPUI window behind Explorer!).
                        let hwnd = CreateWindowExW(
                            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                            class_name.as_ptr(),
                            title.as_ptr(),
                            WS_POPUP,
                            x,
                            y,
                            phys_w,
                            phys_h,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            hinst,
                            std::ptr::null(),
                        );
                        if hwnd.is_null() {
                            return;
                        }
                        ShowWindow(hwnd, SW_SHOWNOACTIVATE);

                        // Apply Windows 11 rounded corners (DWMWCP_ROUND=2) & subtle dark border
                        let dwm = LoadLibraryW(
                            "dwmapi.dll\0".encode_utf16().collect::<Vec<u16>>().as_ptr(),
                        );
                        if !dwm.is_null()
                            && let Some(p) =
                                GetProcAddress(dwm, c"DwmSetWindowAttribute".as_ptr().cast())
                        {
                            let set_attr: DwmSetAttrFn = std::mem::transmute(p);
                            let round_pref: u32 = 2; // DWMWCP_ROUND
                            let _ = set_attr(hwnd, 33, (&raw const round_pref).cast(), 4);
                            let border_color: u32 = 0x0040_302A; // #2A3040
                            let _ = set_attr(hwnd, 34, (&raw const border_color).cast(), 4);
                        }

                        t_hwnd.store(hwnd as isize, Ordering::Release);
                        if t_dismissed.load(Ordering::Acquire) {
                            let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        }
                        let _ = SetTimer(hwnd, 1, 2500, None);

                        let mut msg: MSG = std::mem::zeroed();
                        while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                            TranslateMessage(&raw const msg);
                            DispatchMessageW(&raw const msg);
                        }
                    }
                });

            Self {
                hwnd: hwnd_slot,
                dismissed,
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (logical_w, logical_h);
            Self {}
        }
    }

    pub fn dismiss(&self) {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
            self.dismissed.store(true, Ordering::Release);
            let raw = self.hwnd.swap(0, Ordering::AcqRel);
            if raw != 0 {
                // SAFETY: `raw` is a valid HWND created by `InstantBootShell::spawn`.
                unsafe {
                    let _ = PostMessageW(raw as HWND, WM_CLOSE, 0, 0);
                }
            }
        }
    }
}
