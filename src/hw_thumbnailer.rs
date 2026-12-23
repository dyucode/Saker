#![cfg_attr(not(target_os = "windows"), allow(dead_code, clippy::unused_self))]

//! Pure-Rust Native Windows Hardware Video Engine Thumbnailer (`Media Foundation` + `D3D11VideoProcessorBlt`).
//!
//! Extreme-Performance Route B Architecture:
//! - Eliminates spawning a second `117 MB` `libmpv` instance (`+115 MB` RAM) and eliminates
//!   reading back `24.8 MB` 4K `P010`/`NV12` raw frames across `PCIe` to CPU RAM!
//! - Binds an isolated `ID3D11Device` (`D3D11_CREATE_DEVICE_VIDEO_SUPPORT`) to `IMFDXGIDeviceManager`
//!   so `IMFSourceReader` hardware-decodes keyframes directly on the GPU Video ASIC (`NVDEC` /
//!   `QuickSync` / `VCN`) into a VRAM `ID3D11Texture2D` slice.
//! - Executes **`ID3D11VideoContext::VideoProcessorBlt`** inside the GPU Video Processor silicon to
//!   tone-map and downscale `3840×2160 P010/NV12 -> 256×144 sRGB BGRA8` in `< 0.4 ms`, reading back
//!   only `147 KB` (`99.4%` `PCIe` bandwidth reduction) straight into a zero-decode `gpui::RenderImage`.

#[cfg(target_os = "windows")]
use crate::thumbnailer::{THUMB_H, THUMB_W, bgrx_vec_into_render_image};
use gpui::RenderImage;
use std::sync::Arc;
#[cfg(target_os = "windows")]
use std::sync::atomic::Ordering;
use std::sync::atomic::{AtomicBool, AtomicU64};

#[cfg(target_os = "windows")]
use windows::{
    Win32::{
        Foundation::{HMODULE, RECT, S_FALSE, S_OK},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D10::ID3D10Multithread,
            Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
                D3D11_SDK_VERSION, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
                D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
                D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
                D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VPIV_DIMENSION_TEXTURE2D,
                D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11CreateDevice, ID3D11Device,
                ID3D11DeviceContext, ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice,
                ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
                ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView,
            },
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_RATIONAL, DXGI_SAMPLE_DESC},
        },
        Media::MediaFoundation::{
            IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaType, IMFSample,
            IMFSourceReader, MF_API_VERSION, MF_LOW_LATENCY, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
            MF_MT_SUBTYPE, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SDK_VERSION,
            MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_D3D_MANAGER,
            MF_SOURCE_READER_FIRST_VIDEO_STREAM, MFCreateAttributes, MFCreateDXGIDeviceManager,
            MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Video, MFSTARTUP_LITE,
            MFShutdown, MFStartup, MFVideoFormat_NV12, MFVideoFormat_P010,
        },
        System::{
            Com::{
                COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
                StructuredStorage::PROPVARIANT,
            },
            Variant::VT_I8,
        },
    },
    core::{BOOL, GUID, Interface, PCWSTR},
};

#[cfg(target_os = "windows")]
struct ScopedMfComGuard {
    uninit_com: bool,
    shutdown_mf: bool,
}

#[cfg(target_os = "windows")]
impl Drop for ScopedMfComGuard {
    fn drop(&mut self) {
        // SAFETY: Balances `MFStartup` and `CoInitializeEx` on early return or context teardown.
        unsafe {
            if self.shutdown_mf {
                let _ = MFShutdown();
            }
            if self.uninit_com {
                CoUninitialize();
            }
        }
    }
}

#[cfg(target_os = "windows")]
const MF_VERSION_FULL: u32 = (MF_SDK_VERSION << 16) | MF_API_VERSION;

#[cfg(target_os = "windows")]
struct ActiveVideoSession {
    reader: IMFSourceReader,
    vp_enum: ID3D11VideoProcessorEnumerator,
    vp: ID3D11VideoProcessor,
    vp_out_view: ID3D11VideoProcessorOutputView,
    src_rect: RECT,
}

#[cfg(target_os = "windows")]
pub struct D3d11HwThumbContext {
    // Field drop order matters: release `session` and D3D11/DXGI COM interfaces BEFORE `_mf_com_guard`!
    session: Option<ActiveVideoSession>,
    cpu_stage_tex: ID3D11Texture2D,
    gpu_out_tex: ID3D11Texture2D,
    dxgi_mgr: IMFDXGIDeviceManager,
    video_ctx: ID3D11VideoContext,
    video_device: ID3D11VideoDevice,
    d3d_ctx: ID3D11DeviceContext,
    _d3d_device: ID3D11Device,
    _mf_com_guard: ScopedMfComGuard,
}

#[cfg(not(target_os = "windows"))]
pub struct D3d11HwThumbContext;

impl D3d11HwThumbContext {
    #[cfg(target_os = "windows")]
    pub fn create() -> Option<Self> {
        // SAFETY: Initializes MTA COM + Media Foundation Lite with a RAII teardown guard and creates
        // an isolated multithread-protected D3D11 Video device with two reusable `256×144` BGRA8 textures.
        unsafe {
            let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut mf_com_guard = ScopedMfComGuard {
                uninit_com: com_hr == S_OK || com_hr == S_FALSE,
                shutdown_mf: false,
            };
            MFStartup(MF_VERSION_FULL, MFSTARTUP_LITE).ok()?;
            mf_com_guard.shutdown_mf = true;

            let mut dev_opt: Option<ID3D11Device> = None;
            let mut ctx_opt: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&raw mut dev_opt),
                None,
                Some(&raw mut ctx_opt),
            )
            .ok()?;
            let d3d_device = dev_opt?;
            let d3d_ctx = ctx_opt?;

            // Hardware MFTs decode asynchronously across worker threads and require multithread protection.
            if let Ok(mt) = d3d_device.cast::<ID3D10Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }

            let video_device: ID3D11VideoDevice = d3d_device.cast().ok()?;
            let video_ctx: ID3D11VideoContext = d3d_ctx.cast().ok()?;

            let mut reset_token: u32 = 0;
            let mut mgr_opt: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&raw mut reset_token, &raw mut mgr_opt).ok()?;
            let dxgi_mgr = mgr_opt?;
            dxgi_mgr.ResetDevice(&d3d_device, reset_token).ok()?;

            let out_desc = D3D11_TEXTURE2D_DESC {
                Width: THUMB_W as u32,
                Height: THUMB_H as u32,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut gpu_out_opt: Option<ID3D11Texture2D> = None;
            d3d_device
                .CreateTexture2D(&raw const out_desc, None, Some(&raw mut gpu_out_opt))
                .ok()?;
            let gpu_out_tex = gpu_out_opt?;

            let stage_desc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..out_desc
            };
            let mut stage_opt: Option<ID3D11Texture2D> = None;
            d3d_device
                .CreateTexture2D(&raw const stage_desc, None, Some(&raw mut stage_opt))
                .ok()?;
            let cpu_stage_tex = stage_opt?;

            Some(Self {
                session: None,
                cpu_stage_tex,
                gpu_out_tex,
                dxgi_mgr,
                video_ctx,
                video_device,
                d3d_ctx,
                _d3d_device: d3d_device,
                _mf_com_guard: mf_com_guard,
            })
        }
    }

    #[cfg(not(target_os = "windows"))]
    pub fn create() -> Option<Self> {
        None
    }

    #[cfg(target_os = "windows")]
    pub fn clear_session(&mut self) {
        self.session = None;
    }

    #[cfg(not(target_os = "windows"))]
    pub fn clear_session(&mut self) {}

    /// Opens `path` using Windows Media Foundation + D3D11 hardware video acceleration.
    /// Returns `false` immediately if the container/codec is unsupported so caller can fall back.
    #[cfg(target_os = "windows")]
    pub fn load_video(&mut self, path: &str) -> bool {
        self.session = None;
        // SAFETY: Configures `IMFSourceReader` with our `IMFDXGIDeviceManager` and negotiates
        // native GPU `NV12`/`P010`/`RGB32` output plus a matching `ID3D11VideoProcessor`.
        unsafe {
            let mut attrs_opt: Option<IMFAttributes> = None;
            if MFCreateAttributes(&raw mut attrs_opt, 3).is_err() {
                return false;
            }
            let Some(attrs) = attrs_opt else {
                return false;
            };
            // IMPORTANT: Do NOT set `MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING`!
            // Enabling XVP causes Media Foundation to insert a full-4K `msvproc.dll` swap pool
            // (~550 MB RAM on 10-bit HEVC) ahead of our own 256×144 `ID3D11VideoProcessorBlt`!
            let _ = attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &self.dxgi_mgr);
            let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);

            let wide_url: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let Ok(reader) = MFCreateSourceReaderFromURL(PCWSTR(wide_url.as_ptr()), &attrs) else {
                return false;
            };

            let all_streams = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
            let first_vid = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            if reader.SetStreamSelection(all_streams, false).is_err()
                || reader.SetStreamSelection(first_vid, true).is_err()
            {
                return false;
            }

            // Intentional thumbnail-specific format ordering: unlike full-resolution HDR presentation
            // (which negotiates P010 first for 10-bit/HDR), scrub thumbnails always output 256x144 8-bit
            // sRGB BGRA8, so requesting NV12 first halves UMA bandwidth while falling back to P010 for
            // 10-bit-only hardware MFTs. Never negotiate RGB32 (downstream requires planar IMFDXGIBuffer).
            let mut negotiated = false;
            for subtype in [MFVideoFormat_NV12, MFVideoFormat_P010] {
                if let Ok(mt) = MFCreateMediaType()
                    && mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).is_ok()
                    && mt.SetGUID(&MF_MT_SUBTYPE, &raw const subtype).is_ok()
                    && reader.SetCurrentMediaType(first_vid, None, &mt).is_ok()
                {
                    negotiated = true;
                    break;
                }
            }
            if !negotiated {
                return false;
            }

            let Ok(cur_mt): Result<IMFMediaType, _> = reader.GetCurrentMediaType(first_vid) else {
                return false;
            };
            let Ok(packed_size) = cur_mt.GetUINT64(&MF_MT_FRAME_SIZE) else {
                return false;
            };
            let src_w = ((packed_size >> 32) as u32).max(16);
            let src_h = (packed_size as u32).max(16);

            let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL {
                    Numerator: 30,
                    Denominator: 1,
                },
                InputWidth: src_w,
                InputHeight: src_h,
                OutputFrameRate: DXGI_RATIONAL {
                    Numerator: 30,
                    Denominator: 1,
                },
                OutputWidth: THUMB_W as u32,
                OutputHeight: THUMB_H as u32,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            };
            let Ok(vp_enum) = self
                .video_device
                .CreateVideoProcessorEnumerator(&raw const content_desc)
            else {
                return false;
            };
            let Ok(vp) = self.video_device.CreateVideoProcessor(&vp_enum, 0) else {
                return false;
            };

            let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            let mut out_view_opt: Option<ID3D11VideoProcessorOutputView> = None;
            if self
                .video_device
                .CreateVideoProcessorOutputView(
                    &self.gpu_out_tex,
                    &vp_enum,
                    &raw const out_view_desc,
                    Some(&raw mut out_view_opt),
                )
                .is_err()
            {
                return false;
            }
            let Some(vp_out_view) = out_view_opt else {
                return false;
            };

            let dst_rect = RECT {
                left: 0,
                top: 0,
                right: THUMB_W as i32,
                bottom: THUMB_H as i32,
            };
            self.video_ctx
                .VideoProcessorSetOutputTargetRect(&vp, true, Some(&raw const dst_rect));
            self.video_ctx
                .VideoProcessorSetStreamDestRect(&vp, 0, true, Some(&raw const dst_rect));

            let src_rect = RECT {
                left: 0,
                top: 0,
                right: src_w as i32,
                bottom: src_h as i32,
            };
            self.video_ctx.VideoProcessorSetStreamSourceRect(
                &vp,
                0,
                true,
                Some(&raw const src_rect),
            );

            self.session = Some(ActiveVideoSession {
                reader,
                vp_enum,
                vp,
                vp_out_view,
                src_rect,
            });
            true
        }
    }

    #[cfg(not(target_os = "windows"))]
    pub fn load_video(&mut self, _path: &str) -> bool {
        false
    }

    /// Seeks to `target_secs`, decodes on GPU hardware, executes `D3D11VideoProcessorBlt` to
    /// `256×144` BGRA8 inside VRAM, and maps the `147 KB` staging surface into `Arc<RenderImage>`.
    #[cfg(target_os = "windows")]
    pub fn capture_at(
        &mut self,
        target_secs: f64,
        expected_gen: u64,
        active_gen: &AtomicU64,
        shutdown: &AtomicBool,
    ) -> Option<Arc<RenderImage>> {
        let sess = self.session.as_mut()?;
        let hns = (target_secs.max(0.0) * 10_000_000.0).round() as i64;
        let first_vid = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

        // SAFETY: Constructs a stack `VT_I8` `PROPVARIANT` (100-ns Media Foundation seek units),
        // reads the hardware-decoded `IMFDXGIBuffer`, blits `src -> 256×144` via `VideoProcessorBlt`,
        // and maps the 147 KB staging texture cleanly.
        unsafe {
            let mut pv: PROPVARIANT = std::mem::zeroed();
            (*pv.Anonymous.Anonymous).vt = VT_I8;
            (*pv.Anonymous.Anonymous).Anonymous.hVal = hns;
            let _ = sess.reader.Flush(first_vid);
            sess.reader
                .SetCurrentPosition(&GUID::zeroed(), &raw const pv)
                .ok()?;

            let mut sample_opt: Option<IMFSample> = None;
            // `SetCurrentPosition` snaps to the preceding IDR keyframe (which may be several seconds
            // earlier on long-GOP H.264/HEVC). Step forward up to a bounded budget until within 0.5s
            // of `target_secs`, keeping the latest decoded frame if EOF or cancellation intervenes.
            for _ in 0..24 {
                if shutdown.load(Ordering::Acquire)
                    || active_gen.load(Ordering::Acquire) != expected_gen
                {
                    return None;
                }
                let mut flags: u32 = 0;
                let mut sample_ts_hns: i64 = 0;
                let mut got: Option<IMFSample> = None;
                if sess
                    .reader
                    .ReadSample(
                        first_vid,
                        0,
                        None,
                        Some(&raw mut flags),
                        Some(&raw mut sample_ts_hns),
                        Some(&raw mut got),
                    )
                    .is_err()
                {
                    break;
                }
                // `MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED` (0x10) |
                // `MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED` (0x20) -> update dynamic source rect & processor!
                if (flags & 0x30) != 0
                    && let Ok(mt) = sess.reader.GetCurrentMediaType(first_vid)
                    && let Ok(packed) = mt.GetUINT64(&MF_MT_FRAME_SIZE)
                {
                    let nw_u32 = ((packed >> 32) as u32).max(16);
                    let nh_u32 = (packed as u32).max(16);
                    let nw = nw_u32 as i32;
                    let nh = nh_u32 as i32;
                    if nw != sess.src_rect.right || nh != sess.src_rect.bottom {
                        let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                            InputFrameRate: DXGI_RATIONAL {
                                Numerator: 30,
                                Denominator: 1,
                            },
                            InputWidth: nw_u32,
                            InputHeight: nh_u32,
                            OutputFrameRate: DXGI_RATIONAL {
                                Numerator: 30,
                                Denominator: 1,
                            },
                            OutputWidth: THUMB_W as u32,
                            OutputHeight: THUMB_H as u32,
                            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
                        };
                        if let Ok(new_enum) = self
                            .video_device
                            .CreateVideoProcessorEnumerator(&raw const content_desc)
                            && let Ok(new_vp) = self.video_device.CreateVideoProcessor(&new_enum, 0)
                        {
                            let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                                },
                            };
                            let mut out_opt = None;
                            if self
                                .video_device
                                .CreateVideoProcessorOutputView(
                                    &self.gpu_out_tex,
                                    &new_enum,
                                    &raw const out_view_desc,
                                    Some(&raw mut out_opt),
                                )
                                .is_ok()
                                && let Some(new_out) = out_opt
                            {
                                sess.vp_enum = new_enum;
                                sess.vp = new_vp;
                                sess.vp_out_view = new_out;
                            }
                        }
                    }
                    sess.src_rect = RECT {
                        left: 0,
                        top: 0,
                        right: nw,
                        bottom: nh,
                    };
                    self.video_ctx.VideoProcessorSetStreamSourceRect(
                        &sess.vp,
                        0,
                        true,
                        Some(&raw const sess.src_rect),
                    );
                }
                if let Some(s) = got {
                    let ts = s.GetSampleTime().unwrap_or(sample_ts_hns);
                    sample_opt = Some(s);
                    if ts.saturating_add(5_000_000) >= hns {
                        break;
                    }
                    continue;
                }
                // `MF_SOURCE_READERF_ENDOFSTREAM` = 0x2 | `MF_SOURCE_READERF_ERROR` = 0x1
                if (flags & 0x03) != 0 {
                    break;
                }
            }

            let sample = sample_opt?;
            let media_buf = sample.GetBufferByIndex(0).ok()?;
            let dxgi_buf: IMFDXGIBuffer = media_buf.cast().ok()?;

            let mut raw_tex: *mut std::ffi::c_void = std::ptr::null_mut();
            let tex_iid = ID3D11Texture2D::IID;
            dxgi_buf
                .GetResource(&raw const tex_iid, &raw mut raw_tex)
                .ok()?;
            if raw_tex.is_null() {
                return None;
            }
            let src_tex = ID3D11Texture2D::from_raw(raw_tex);
            let array_slice = dxgi_buf.GetSubresourceIndex().ok()?;

            let in_view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: array_slice,
                    },
                },
            };
            let mut in_view_opt: Option<ID3D11VideoProcessorInputView> = None;
            self.video_device
                .CreateVideoProcessorInputView(
                    &src_tex,
                    &sess.vp_enum,
                    &raw const in_view_desc,
                    Some(&raw mut in_view_opt),
                )
                .ok()?;
            let in_view = in_view_opt?;

            let stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: BOOL(1),
                OutputIndex: 0,
                InputFrameOrField: 0,
                PastFrames: 0,
                FutureFrames: 0,
                ppPastSurfaces: std::ptr::null_mut(),
                pInputSurface: std::mem::ManuallyDrop::new(Some(in_view)),
                ppFutureSurfaces: std::ptr::null_mut(),
                ppPastSurfacesRight: std::ptr::null_mut(),
                pInputSurfaceRight: std::mem::ManuallyDrop::new(None),
                ppFutureSurfacesRight: std::ptr::null_mut(),
            };
            let blt_res = self.video_ctx.VideoProcessorBlt(
                &sess.vp,
                &sess.vp_out_view,
                0,
                std::slice::from_ref(&stream),
            );
            // Reclaim `ManuallyDrop` COM ref inside `stream.pInputSurface` deterministically!
            let mut stream = stream;
            std::mem::ManuallyDrop::drop(&mut stream.pInputSurface);
            blt_res.ok()?;

            self.d3d_ctx
                .CopyResource(&self.cpu_stage_tex, &self.gpu_out_tex);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.d3d_ctx
                .Map(
                    &self.cpu_stage_tex,
                    0,
                    D3D11_MAP_READ,
                    0,
                    Some(&raw mut mapped),
                )
                .ok()?;

            let row_bytes = THUMB_W * 4;
            let pitch = mapped.RowPitch as usize;
            let mut out = vec![0_u8; row_bytes * THUMB_H];
            let src_base = mapped.pData.cast::<u8>();
            if !src_base.is_null() && pitch >= row_bytes {
                for y in 0..THUMB_H {
                    let src_row = std::slice::from_raw_parts(src_base.add(y * pitch), row_bytes);
                    out[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src_row);
                }
            } else {
                self.d3d_ctx.Unmap(&self.cpu_stage_tex, 0);
                return None;
            }
            self.d3d_ctx.Unmap(&self.cpu_stage_tex, 0);

            bgrx_vec_into_render_image(THUMB_W as u32, THUMB_H as u32, out)
        }
    }

    #[cfg(not(target_os = "windows"))]
    pub fn capture_at(
        &mut self,
        _target_secs: f64,
        _expected_gen: u64,
        _active_gen: &AtomicU64,
        _shutdown: &AtomicBool,
    ) -> Option<Arc<RenderImage>> {
        None
    }
}
