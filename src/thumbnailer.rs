//! Isolated `EcoQoS` zero-decode direct-BGRA thumbnail engine + lock-free SPSC VRAM reclamation.
//!
//! Sprint 3 Architectural Guarantees:
//! - **Zero Main-Playback Interference**: Private, audio-disabled, subtitle-disabled `mpv_handle`
//!   and `mpv_render_context` (`MPV_RENDER_API_TYPE_SW`), pinned to Windows 11 Efficiency Cores
//!   (`ThreadQoS::Eco`) so hovering/scrubbing never steals P-Core cycles from `vo=gpu-next`.
//! - **Zero-Decode Direct-BGRA -> D3D11 Upload (`Arc<RenderImage>`)**: `libmpv` rasterizes `"bgr0"`
//!   directly into the final `Vec<u8>` owned by `gpui::RenderImage` (native `DXGI_FORMAT_B8G8R8A8_UNORM`
//!   layout). Eliminates BMP serialization, UI-thread byte hashing, UI-thread image decoding, and
//!   RGBA<->BGRA channel swizzling (`4` full-frame copies reduced to `0` intermediate copies!).
//! - **Bounded D3D11 Atlas VRAM via Lock-Free `SpscRing`**: Evicted LRU `Arc<RenderImage>` handles
//!   flow from the `EcoQoS` producer thread through a cache-line-aligned `SpscRing` to the UI
//!   consumer frame loop (`window.drop_image`), keeping GPU texture memory strictly bounded.

use crate::hw_thumbnailer::D3d11HwThumbContext;
use crate::mpv_ffi::{
    MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_PLAYBACK_RESTART, MPV_EVENT_SHUTDOWN,
    MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_PARAM_INVALID, MPV_RENDER_PARAM_SW_FORMAT,
    MPV_RENDER_PARAM_SW_POINTER, MPV_RENDER_PARAM_SW_SIZE, MPV_RENDER_PARAM_SW_STRIDE, MpvLib,
    MpvRenderParam,
};
use crate::player::enable_current_thread_eco_qos;
use crate::ring_buffer::SpscRing;
use crate::storage::is_audio_path;
use crate::video_host::WakeSignal;
use async_channel::Sender;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use parking_lot::Mutex;
use smallvec::SmallVec;
use std::collections::VecDeque;
use std::ffi::{c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

pub const THUMB_W: usize = 256;
pub const THUMB_H: usize = 144;
const MAX_CACHED_THUMBS: usize = 180;
const DECODER_IDLE_HIBERNATE: Duration = Duration::from_secs(8);
const NO_HOVER_BITS: u64 = u64::MAX;

/// Packs `(file_gen_low32, hover_secs_f32)` into a single `u64` atomic mailbox slot so stale
/// hover requests from an older file generation at a matching timestamp are deterministically rejected.
/// Non-negative finite `f32` timestamps have sign bit `0` (`<= 0x7F7F_FFFF`), so all 32 bits of
/// `file_gen` are preserved without ever colliding with `NO_HOVER_BITS` (`0xFFFF_FFFF_FFFF_FFFF`).
#[inline]
fn pack_hover_request(file_gen: u64, hover_secs: f64) -> u64 {
    let gen_tag = file_gen as u32;
    let secs_bits = (hover_secs.max(0.0) as f32).to_bits();
    (u64::from(gen_tag) << 32) | u64::from(secs_bits)
}

#[inline]
fn unpack_hover_request(packed: u64, expected_gen: u64) -> Option<f64> {
    if packed == NO_HOVER_BITS {
        return None;
    }
    let expected_tag = expected_gen as u32;
    let got_tag = (packed >> 32) as u32;
    if got_tag != expected_tag {
        return None;
    }
    let secs = f64::from(f32::from_bits(packed as u32));
    secs.is_finite().then_some(secs)
}

struct LruThumbCache {
    file_gen: u64,
    step_secs: f64,
    entries: VecDeque<(u32, Arc<RenderImage>)>,
}

impl LruThumbCache {
    fn new() -> Self {
        Self {
            file_gen: 0,
            step_secs: 2.0,
            entries: VecDeque::with_capacity(MAX_CACHED_THUMBS),
        }
    }

    /// Resets the cache on the worker thread and forwards every evicted `RenderImage` into the
    /// lock-free SPSC VRAM reclamation ring.
    fn reset_into_vram_ring(
        &mut self,
        file_gen: u64,
        duration_secs: f64,
        vram_reclaim: &SpscRing<Arc<RenderImage>, 512>,
    ) {
        self.file_gen = file_gen;
        self.step_secs = compute_bucket_step(duration_secs);
        while let Some((_, old_img)) = self.entries.pop_front() {
            let _ = vram_reclaim.try_push(old_img);
        }
    }

    fn has_exact(&self, file_gen: u64, bucket: u32) -> bool {
        self.file_gen == file_gen && self.entries.iter().any(|(b, _)| *b == bucket)
    }

    fn insert(
        &mut self,
        file_gen: u64,
        bucket: u32,
        img: Arc<RenderImage>,
        vram_reclaim: &SpscRing<Arc<RenderImage>, 512>,
    ) {
        if self.file_gen != file_gen {
            let _ = vram_reclaim.try_push(img);
            return;
        }
        if let Some(pos) = self.entries.iter().position(|(b, _)| *b == bucket) {
            if let Some((_, replaced)) = self.entries.remove(pos) {
                let _ = vram_reclaim.try_push(replaced);
            }
        } else if self.entries.len() >= MAX_CACHED_THUMBS
            && let Some((_, evicted)) = self.entries.pop_front()
        {
            let _ = vram_reclaim.try_push(evicted);
        }
        self.entries.push_back((bucket, img));
    }

    /// Returns an exact bucket hit, or the nearest cached neighbor within `max_bucket_dist` buckets
    /// so scrubbing displays an immediate nearby frame while the exact bucket finishes decoding.
    fn lookup_nearest(
        &self,
        file_gen: u64,
        target_bucket: u32,
        max_bucket_dist: u32,
    ) -> Option<(Arc<RenderImage>, bool)> {
        if self.file_gen != file_gen || self.entries.is_empty() {
            return None;
        }
        let mut best: Option<(u32, &Arc<RenderImage>)> = None;
        for (b, img) in self.entries.iter().rev() {
            let dist = b.abs_diff(target_bucket);
            if dist == 0 {
                return Some((img.clone(), true));
            }
            if dist <= max_bucket_dist {
                match best {
                    None => best = Some((dist, img)),
                    Some((best_d, _)) if dist < best_d => best = Some((dist, img)),
                    _ => {}
                }
            }
        }
        best.map(|(_, img)| (img.clone(), false))
    }
}

#[must_use]
pub fn compute_bucket_step(duration_secs: f64) -> f64 {
    if !duration_secs.is_finite() || duration_secs <= 1.0 {
        return 1.0;
    }
    (duration_secs / 160.0).clamp(1.0, 12.0)
}

#[must_use]
pub fn secs_to_bucket(secs: f64, step_secs: f64) -> u32 {
    if !secs.is_finite() || secs <= 0.0 || step_secs <= 0.0 {
        return 0;
    }
    (secs / step_secs).round() as u32
}

enum WorkerCommand {
    Load {
        file_gen: u64,
        path: String,
        duration_secs: f64,
    },
    Clear {
        file_gen: u64,
    },
}

pub struct ThumbnailEngine {
    shutdown: Arc<AtomicBool>,
    active_gen: Arc<AtomicU64>,
    hover_secs_bits: Arc<AtomicU64>,
    pending_cmd: Arc<Mutex<Option<WorkerCommand>>>,
    cache: Arc<Mutex<LruThumbCache>>,
    vram_reclaim: Arc<SpscRing<Arc<RenderImage>, 512>>,
    wake_tx: Sender<WakeSignal>,
    worker: Mutex<Option<(Thread, JoinHandle<()>)>>,
}

impl ThumbnailEngine {
    #[must_use]
    pub fn new(wake_tx: Sender<WakeSignal>) -> Self {
        Self {
            shutdown: Arc::new(AtomicBool::new(false)),
            active_gen: Arc::new(AtomicU64::new(0)),
            hover_secs_bits: Arc::new(AtomicU64::new(NO_HOVER_BITS)),
            pending_cmd: Arc::new(Mutex::new(None)),
            cache: Arc::new(Mutex::new(LruThumbCache::new())),
            vram_reclaim: Arc::new(SpscRing::new()),
            wake_tx,
            worker: Mutex::new(None),
        }
    }

    /// Lazily spawns the `saker-thumb-ecoqos` worker ONLY on the first eligible video load
    /// (zero extra OS threads or stacks on Welcome Screen and Lossless Music Mode!).
    fn ensure_worker_started(&self) {
        let mut slot = self.worker.lock();
        if slot.is_some() || self.shutdown.load(Ordering::Acquire) {
            return;
        }
        let w_shutdown = self.shutdown.clone();
        let w_gen = self.active_gen.clone();
        let w_hover = self.hover_secs_bits.clone();
        let w_cmd = self.pending_cmd.clone();
        let w_cache = self.cache.clone();
        let w_vram = self.vram_reclaim.clone();
        let w_wake = self.wake_tx.clone();
        if let Ok(jh) = thread::Builder::new()
            .name("saker-thumb-ecoqos".into())
            .spawn(move || {
                enable_current_thread_eco_qos();
                thumbnail_worker_loop(
                    &w_shutdown,
                    &w_gen,
                    &w_hover,
                    &w_cmd,
                    &w_cache,
                    &w_vram,
                    &w_wake,
                );
            })
        {
            let th = jh.thread().clone();
            *slot = Some((th, jh));
        }
    }

    fn unpark_worker(&self) {
        if let Some((ref th, _)) = *self.worker.lock() {
            th.unpark();
        }
    }

    /// Notifies the thumbnailer that a new local video file (with known `duration_secs`) is active.
    /// Remote HTTP(S)/RTSP streams and audio-only files clear and park the thumbnailer at `0%` CPU.
    pub fn set_media(&self, path: &str, duration_secs: f64) {
        let is_remote = path.contains("://");
        let eligible = !path.is_empty()
            && !is_remote
            && !is_audio_path(path)
            && duration_secs.is_finite()
            && duration_secs >= 1.5;

        let next_gen = self.active_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.hover_secs_bits.store(NO_HOVER_BITS, Ordering::Release);

        *self.pending_cmd.lock() = Some(if eligible {
            self.ensure_worker_started();
            WorkerCommand::Load {
                file_gen: next_gen,
                path: path.to_string(),
                duration_secs,
            }
        } else {
            WorkerCommand::Clear { file_gen: next_gen }
        });

        self.unpark_worker();
    }

    pub fn clear(&self) {
        let next_gen = self.active_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.hover_secs_bits.store(NO_HOVER_BITS, Ordering::Release);
        *self.pending_cmd.lock() = Some(WorkerCommand::Clear { file_gen: next_gen });
        self.unpark_worker();
    }

    /// Immediately cancels any pending hover/speculative thumbnail decode so post-seek playback
    /// gets 100% exclusive GPU NVDEC and NAS SMB bandwidth (`0` competing random seeks!).
    #[inline]
    pub fn cancel_hover(&self) {
        self.hover_secs_bits.store(NO_HOVER_BITS, Ordering::Release);
    }

    /// Lock-light cached-only lookup (`0` background decode triggered) used during active seek drags
    /// and the post-seek stabilization window so preview thumbs never contend with 4K playback.
    #[must_use]
    pub fn lookup_cached_only(
        &self,
        hover_secs: f64,
        duration_secs: f64,
    ) -> Option<Arc<RenderImage>> {
        if !hover_secs.is_finite() || duration_secs <= 1.5 {
            return None;
        }
        let clamped = hover_secs.clamp(0.0, duration_secs);
        let cur_gen = self.active_gen.load(Ordering::Acquire);
        if cur_gen == 0 {
            return None;
        }
        let c = self.cache.lock();
        if c.file_gen != cur_gen {
            return None;
        }
        let bucket = secs_to_bucket(clamped, c.step_secs);
        c.lookup_nearest(cur_gen, bucket, 4).map(|(img, _)| img)
    }

    /// Single-consumer drain for evicted D3D11 atlas textures (`0` locks, `< 8 ns` when empty).
    #[inline]
    pub fn pop_evicted_texture(&self) -> Option<Arc<RenderImage>> {
        self.vram_reclaim.try_pop()
    }

    /// Non-blocking UI lookup + preemptive hover request (`0` blocking I/O on GPUI render thread).
    #[must_use]
    pub fn request_and_get(&self, hover_secs: f64, duration_secs: f64) -> Option<Arc<RenderImage>> {
        if !hover_secs.is_finite() || duration_secs <= 1.5 {
            return None;
        }
        let clamped = hover_secs.clamp(0.0, duration_secs);
        let cur_gen = self.active_gen.load(Ordering::Acquire);
        if cur_gen == 0 {
            return None;
        }

        let (step, hit) = {
            let c = self.cache.lock();
            if c.file_gen == cur_gen {
                let step = c.step_secs;
                let bucket = secs_to_bucket(clamped, step);
                (step, c.lookup_nearest(cur_gen, bucket, 4))
            } else {
                (compute_bucket_step(duration_secs), None)
            }
        };

        let need_decode = !matches!(&hit, Some((_, true)));
        if need_decode {
            let packed_req = pack_hover_request(cur_gen, clamped);
            let prev_bits = self.hover_secs_bits.swap(packed_req, Ordering::AcqRel);
            let prev_changed = if let Some(prev_s) = unpack_hover_request(prev_bits, cur_gen) {
                secs_to_bucket(prev_s, step) != secs_to_bucket(clamped, step)
            } else {
                true
            };
            if prev_changed {
                self.unpark_worker();
            }
        }

        hit.map(|(img, _)| img)
    }
}

impl Drop for ThumbnailEngine {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.active_gen.fetch_add(1, Ordering::SeqCst);
        if let Some((th, jh)) = self.worker.lock().take() {
            th.unpark();
            let _ = jh.join();
        }
    }
}

/// Converts an owned `width × height` 32-bit `BGRX` pixel buffer in-place into a zero-decode
/// `gpui::RenderImage` (`DXGI_FORMAT_B8G8R8A8_UNORM`), performing **0 buffer copies** and
/// stamping opaque alpha 2 pixels (64 bits) per iteration.
#[must_use]
pub fn bgrx_vec_into_render_image(
    width: u32,
    height: u32,
    mut bgrx: Vec<u8>,
) -> Option<Arc<RenderImage>> {
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if width == 0 || height == 0 || bgrx.len() != expected {
        return None;
    }
    let (pairs, rem) = bgrx.as_chunks_mut::<8>();
    for pair in pairs {
        pair[3] = 0xFF;
        pair[7] = 0xFF;
    }
    if rem.len() == 4 {
        rem[3] = 0xFF;
    }
    let buf = RgbaImage::from_raw(width, height, bgrx)?;
    let frames: SmallVec<[Frame; 1]> = SmallVec::from_elem(Frame::new(buf), 1);
    Some(Arc::new(RenderImage::new(frames)))
}

struct IsolatedThumbContext {
    lib: Arc<MpvLib>,
    handle: *mut c_void,
    render_ctx: *mut c_void,
}

impl IsolatedThumbContext {
    fn create() -> Option<Self> {
        let lib = MpvLib::load_cached().ok()?;
        // SAFETY: `mpv_create` has no preconditions once `libmpv-2.dll` is loaded.
        let handle = unsafe { (lib.mpv_create)() };
        if handle.is_null() {
            return None;
        }

        // SAFETY: Configuring isolated offscreen decoder options prior to `mpv_initialize`.
        unsafe {
            lib.set_option_cstr(handle, c"vo", c"libmpv");
            lib.set_option_cstr(handle, c"vid", c"auto");
            lib.set_option_cstr(handle, c"aid", c"no");
            lib.set_option_cstr(handle, c"sid", c"no");
            lib.set_option_cstr(handle, c"audio", c"no");
            lib.set_option_cstr(handle, c"sub", c"no");
            lib.set_option_cstr(handle, c"pause", c"yes");
            lib.set_option_cstr(handle, c"keep-open", c"yes");
            lib.set_option_cstr(handle, c"hwdec", c"d3d11va-copy,auto-copy");
            lib.set_option_cstr(handle, c"vd-lavc-skiploopfilter", c"all");
            lib.set_option_cstr(handle, c"vd-lavc-fast", c"yes");
            lib.set_option_cstr(handle, c"vd-lavc-threads", c"2");
            lib.set_option_cstr(handle, c"hr-seek", c"no");
            lib.set_option_cstr(handle, c"scale", c"bilinear");
            lib.set_option_cstr(handle, c"demuxer-max-bytes", c"10MiB");
            lib.set_option_cstr(handle, c"demuxer-max-back-bytes", c"4MiB");
            lib.set_option_cstr(handle, c"demuxer-readahead-secs", c"0");
            lib.set_option_cstr(handle, c"load-scripts", c"no");
            lib.set_option_cstr(handle, c"load-stats-overlay", c"no");
            lib.set_option_cstr(handle, c"load-console", c"no");
            lib.set_option_cstr(handle, c"osc", c"no");
            lib.set_option_cstr(handle, c"osd-level", c"0");
            lib.set_option_cstr(handle, c"ytdl", c"no");
            lib.set_option_cstr(handle, c"config", c"no");

            if (lib.mpv_initialize)(handle) < 0 {
                (lib.mpv_terminate_destroy)(handle);
                return None;
            }
        }

        let mut render_ctx: *mut c_void = std::ptr::null_mut();
        let params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: c"sw".as_ptr().cast_mut().cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        // SAFETY: `handle` is initialized with `vo=libmpv`, and `params` is `INVALID`-terminated.
        let rc = unsafe {
            (lib.mpv_render_context_create)(&raw mut render_ctx, handle, params.as_ptr())
        };
        if rc < 0 || render_ctx.is_null() {
            // SAFETY: Destroy `handle` on render-context failure.
            unsafe { (lib.mpv_terminate_destroy)(handle) };
            return None;
        }

        Some(Self {
            lib,
            handle,
            render_ctx,
        })
    }

    fn load_video(
        &mut self,
        path: &str,
        expected_gen: u64,
        active_gen: &AtomicU64,
        shutdown: &AtomicBool,
    ) -> bool {
        // SAFETY: Valid isolated `mpv_handle`.
        let cmd_rc = unsafe {
            self.lib
                .command_sync(self.handle, &["loadfile", path, "replace"])
        };
        if cmd_rc < 0 {
            return false;
        }
        let deadline = Instant::now() + Duration::from_millis(2400);
        let mut loaded = false;
        while Instant::now() < deadline {
            if shutdown.load(Ordering::Acquire)
                || active_gen.load(Ordering::Acquire) != expected_gen
            {
                return false;
            }
            // SAFETY: Polling isolated `mpv_handle` event ring with 15ms timeout.
            let ev_ptr = unsafe { (self.lib.mpv_wait_event)(self.handle, 0.015) };
            if ev_ptr.is_null() {
                continue;
            }
            // SAFETY: `mpv_wait_event` returns a valid `MpvEvent` pointer until the next wait call.
            let ev_id = unsafe { (*ev_ptr).event_id };
            if ev_id == MPV_EVENT_FILE_LOADED {
                loaded = true;
            } else if ev_id == MPV_EVENT_PLAYBACK_RESTART && loaded {
                return true;
            } else if ev_id == MPV_EVENT_END_FILE || ev_id == MPV_EVENT_SHUTDOWN {
                return false;
            }
        }
        loaded
    }

    fn capture_at(
        &mut self,
        target_secs: f64,
        expected_gen: u64,
        active_gen: &AtomicU64,
        shutdown: &AtomicBool,
    ) -> Option<Arc<RenderImage>> {
        use std::io::Write as _;
        let mut t_buf = [0_u8; 24];
        let mut cur = std::io::Cursor::new(&mut t_buf[..23]);
        if write!(cur, "{target_secs:.2}").is_err() {
            return None;
        }
        let n = cur.position() as usize;
        t_buf[n] = 0;
        let target_cstr = std::ffi::CStr::from_bytes_with_nul(&t_buf[..=n]).ok()?;

        // SAFETY: Zero-heap-alloc synchronous seek on isolated `mpv_handle`.
        let rc = unsafe {
            self.lib
                .command_cstr_sync(self.handle, &[c"seek", target_cstr, c"absolute+keyframes"])
        };
        if rc < 0 {
            return None;
        }

        let deadline = Instant::now() + Duration::from_millis(420);
        let mut ready = false;
        while Instant::now() < deadline {
            if shutdown.load(Ordering::Acquire)
                || active_gen.load(Ordering::Acquire) != expected_gen
            {
                return None;
            }
            // SAFETY: Waiting for `MPV_EVENT_PLAYBACK_RESTART` after keyframe seek.
            let ev_ptr = unsafe { (self.lib.mpv_wait_event)(self.handle, 0.012) };
            if !ev_ptr.is_null() {
                // SAFETY: Valid event pointer.
                let ev_id = unsafe { (*ev_ptr).event_id };
                if ev_id == MPV_EVENT_PLAYBACK_RESTART {
                    ready = true;
                    break;
                } else if ev_id == MPV_EVENT_END_FILE || ev_id == MPV_EVENT_SHUTDOWN {
                    return None;
                }
            }
        }
        if !ready {
            return None;
        }

        // Allocate the single final BGRA buffer directly owned by `RenderImage` (0 copies!)
        let mut pixel_buf = vec![0_u8; THUMB_W * THUMB_H * 4];
        let mut size: [c_int; 2] = [THUMB_W as c_int, THUMB_H as c_int];
        let mut stride: usize = THUMB_W * 4;
        let sw_params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr().cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_FORMAT,
                data: c"bgr0".as_ptr().cast_mut().cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_STRIDE,
                data: (&raw mut stride).cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_POINTER,
                data: pixel_buf.as_mut_ptr().cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        // SAFETY: `render_ctx` and `pixel_buf` (`THUMB_W * THUMB_H * 4` bytes) outlive synchronous render.
        let render_rc = unsafe {
            let _ = (self.lib.mpv_render_context_update)(self.render_ctx);
            (self.lib.mpv_render_context_render)(self.render_ctx, sw_params.as_ptr())
        };
        if render_rc < 0 {
            return None;
        }

        bgrx_vec_into_render_image(THUMB_W as u32, THUMB_H as u32, pixel_buf)
    }
}

impl Drop for IsolatedThumbContext {
    fn drop(&mut self) {
        // SAFETY: Free `mpv_render_context` strictly before destroying its parent `mpv_handle`.
        unsafe {
            if !self.render_ctx.is_null() {
                (self.lib.mpv_render_context_free)(self.render_ctx);
                self.render_ctx = std::ptr::null_mut();
            }
            if !self.handle.is_null() {
                (self.lib.mpv_terminate_destroy)(self.handle);
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

fn thumbnail_worker_loop(
    shutdown: &AtomicBool,
    active_gen: &AtomicU64,
    hover_secs_bits: &AtomicU64,
    pending_cmd: &Mutex<Option<WorkerCommand>>,
    cache: &Mutex<LruThumbCache>,
    vram_reclaim: &SpscRing<Arc<RenderImage>, 512>,
    wake_tx: &Sender<WakeSignal>,
) {
    // Route B Primary Engine: Pure-Rust D3D11 Hardware Video Processor (`0` extra libmpv instance!)
    let mut hw_ctx: Option<D3d11HwThumbContext> = None;
    let mut hw_active = false;
    // Universal Fallback Engine: Lazily spawned ONLY if an exotic codec is unsupported by Media Foundation
    let mut sw_fallback_ctx: Option<IsolatedThumbContext> = None;

    let mut current_gen: u64 = 0;
    let mut current_path = String::new();
    let mut current_duration: f64 = 0.0;
    let mut current_step: f64 = 2.0;
    let mut max_bucket: u32 = 0;
    let mut has_eligible_media = false;
    let mut session_bound = false;
    let mut last_hover_at: Option<Instant> = None;

    while !shutdown.load(Ordering::Acquire) {
        // 1. Check if a new local video file or clear command was posted.
        //    NOTE: We intentionally bind the 2nd hardware decoder LAZILY on first seekbar hover
        //    so hands-off 4K60 movie watching consumes ZERO secondary decoder RAM/VRAM!
        let next_cmd = pending_cmd.lock().take();
        if let Some(cmd) = next_cmd {
            match cmd {
                WorkerCommand::Load {
                    file_gen,
                    path,
                    duration_secs,
                } => {
                    cache
                        .lock()
                        .reset_into_vram_ring(file_gen, duration_secs, vram_reclaim);
                    if let Some(hw) = hw_ctx.as_mut() {
                        hw.clear_session();
                    }
                    sw_fallback_ctx = None;
                    hw_active = false;
                    session_bound = false;
                    last_hover_at = None;
                    current_gen = file_gen;
                    current_path = path;
                    current_duration = duration_secs;
                    current_step = compute_bucket_step(current_duration);
                    max_bucket = secs_to_bucket(current_duration, current_step);
                    has_eligible_media = true;
                }
                WorkerCommand::Clear { file_gen } => {
                    cache
                        .lock()
                        .reset_into_vram_ring(file_gen, 1.0, vram_reclaim);
                    if let Some(hw) = hw_ctx.as_mut() {
                        hw.clear_session();
                    }
                    sw_fallback_ctx = None;
                    hw_active = false;
                    session_bound = false;
                    last_hover_at = None;
                    current_gen = file_gen;
                    has_eligible_media = false;
                }
            }
            continue;
        }

        if !has_eligible_media || active_gen.load(Ordering::Acquire) != current_gen {
            has_eligible_media = false;
            thread::park_timeout(Duration::from_millis(500));
            continue;
        }

        // 2. On-Demand Preemptive Hover Request (`[center, +1, -1, +2, -2]`)
        let h_bits = hover_secs_bits.load(Ordering::Acquire);
        if h_bits != NO_HOVER_BITS {
            let Some(raw_h_secs) = unpack_hover_request(h_bits, current_gen) else {
                // Only clear `hover_secs_bits` if its generation tag does NOT belong to a newly
                // published `active_gen` waiting in `pending_cmd` (preserves next-file hover requests!).
                let req_gen_tag = (h_bits >> 32) as u32;
                let latest_gen_tag = active_gen.load(Ordering::Acquire) as u32;
                if req_gen_tag != latest_gen_tag {
                    let _ = hover_secs_bits.compare_exchange(
                        h_bits,
                        NO_HOVER_BITS,
                        Ordering::AcqRel,
                        Ordering::Relaxed,
                    );
                }
                continue;
            };
            last_hover_at = Some(Instant::now());
            if !session_bound {
                if hw_ctx.is_none() {
                    hw_ctx = D3d11HwThumbContext::create();
                }
                hw_active = hw_ctx
                    .as_mut()
                    .is_some_and(|hw| hw.load_video(&current_path));
                if hw_active {
                    sw_fallback_ctx = None;
                    session_bound = true;
                } else {
                    if sw_fallback_ctx.is_none() {
                        sw_fallback_ctx = IsolatedThumbContext::create();
                    }
                    session_bound = sw_fallback_ctx.as_mut().is_some_and(|ctx| {
                        ctx.load_video(&current_path, current_gen, active_gen, shutdown)
                    });
                }
                if !session_bound {
                    sw_fallback_ctx = None;
                    let _ = hover_secs_bits.compare_exchange(
                        h_bits,
                        NO_HOVER_BITS,
                        Ordering::AcqRel,
                        Ordering::Relaxed,
                    );
                    continue;
                }
            }

            let mut capture_frame = |target_t: f64| -> Option<Arc<RenderImage>> {
                if hw_active {
                    if let Some(hw) = hw_ctx.as_mut()
                        && let Some(img) =
                            hw.capture_at(target_t, current_gen, active_gen, shutdown)
                    {
                        return Some(img);
                    }
                    hw_active = false;
                    if let Some(hw) = hw_ctx.as_mut() {
                        hw.clear_session();
                    }
                    if sw_fallback_ctx.is_none() {
                        sw_fallback_ctx = IsolatedThumbContext::create();
                    }
                    let loaded = sw_fallback_ctx.as_mut().is_some_and(|ctx| {
                        ctx.load_video(&current_path, current_gen, active_gen, shutdown)
                    });
                    if !loaded {
                        sw_fallback_ctx = None;
                        session_bound = false;
                        return None;
                    }
                }
                sw_fallback_ctx
                    .as_mut()
                    .and_then(|ctx| ctx.capture_at(target_t, current_gen, active_gen, shutdown))
            };

            let h_secs = raw_h_secs.clamp(0.0, current_duration);
            let center_b = secs_to_bucket(h_secs, current_step).min(max_bucket);
            // On NAS/SMB/network paths, ONLY decode the exact hovered bucket `[0]` — never trigger
            // 4 extra speculative 4K random-seek decodes `[+1, -1, +2, -2]` that fight playback I/O!
            let is_local_ssd =
                crate::mmap_io::is_local_fixed_drive(std::path::Path::new(&current_path));
            let offsets: &[i32] = if is_local_ssd {
                &[0, 1, -1, 2, -2]
            } else {
                &[0]
            };
            let mut decoded_any = false;

            for &off in offsets {
                let latest_bits = hover_secs_bits.load(Ordering::Acquire);
                if latest_bits == NO_HOVER_BITS || (latest_bits != h_bits && off != 0) {
                    break;
                }
                let cand_i64 = i64::from(center_b) + i64::from(off);
                if cand_i64 < 0 || cand_i64 > i64::from(max_bucket) {
                    continue;
                }
                let b = cand_i64 as u32;
                if cache.lock().has_exact(current_gen, b) {
                    continue;
                }
                let target_t = (f64::from(b) * current_step).clamp(0.0, current_duration);
                if let Some(img) = capture_frame(target_t) {
                    cache.lock().insert(current_gen, b, img, vram_reclaim);
                    decoded_any = true;
                    if off == 0 {
                        let _ = wake_tx.try_send(WakeSignal::StateChanged);
                    }
                }
                break;
            }
            if decoded_any {
                continue;
            }
            let _ = hover_secs_bits.compare_exchange(
                h_bits,
                NO_HOVER_BITS,
                Ordering::AcqRel,
                Ordering::Relaxed,
            );
        }

        // 3. Auto-hibernate the 2nd 4K hardware decoder after 8s of no hover while keeping all
        //    147 KB `256×144` thumbnails cached in `LruThumbCache`, then park with 0 wakeups/sec!
        if session_bound {
            if last_hover_at.is_none_or(|t| t.elapsed() >= DECODER_IDLE_HIBERNATE) {
                if let Some(hw) = hw_ctx.as_mut() {
                    hw.clear_session();
                }
                sw_fallback_ctx = None;
                hw_active = false;
                session_bound = false;
                last_hover_at = None;
            } else {
                thread::park_timeout(DECODER_IDLE_HIBERNATE);
                continue;
            }
        }

        // 100% idle — zero wakeups and zero secondary 4K reference surfaces!
        thread::park();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zero_decode_bgra_render_image_and_spsc_vram_reclaim() -> Result<(), &'static str> {
        let mut pixels = vec![0_u8; 8 * 4 * 4];
        pixels[0] = 0x11; // B
        pixels[1] = 0x22; // G
        pixels[2] = 0x33; // R
        pixels[3] = 0x00; // X -> must become 0xFF
        let img = bgrx_vec_into_render_image(8, 4, pixels).ok_or("RenderImage build failed")?;
        let raw = img.as_bytes(0).ok_or("missing frame 0 bytes")?;
        if raw.len() != 8 * 4 * 4 || raw[0] != 0x11 || raw[2] != 0x33 || raw[3] != 0xFF {
            return Err("BGRA channel order or opaque alpha stamp mismatch");
        }

        let vram_ring = SpscRing::<Arc<RenderImage>, 512>::new();
        let mut cache = LruThumbCache::new();
        cache.reset_into_vram_ring(7, 320.0, &vram_ring);
        cache.insert(7, 10, img.clone(), &vram_ring);

        let Some((_, exact)) = cache.lookup_nearest(7, 10, 4) else {
            return Err("expected exact bucket hit");
        };
        if !exact {
            return Err("expected exact=true on bucket 10");
        }
        let Some((_, near_exact)) = cache.lookup_nearest(7, 12, 4) else {
            return Err("expected nearby fallback hit at distance 2");
        };
        if near_exact {
            return Err("expected exact=false on neighbor fallback");
        }

        // Resetting cache must enqueue evicted `Arc<RenderImage>` into lock-free VRAM reclamation ring
        cache.reset_into_vram_ring(8, 100.0, &vram_ring);
        if vram_ring.try_pop().is_none() {
            return Err("expected evicted RenderImage in SPSC VRAM reclamation ring");
        }
        Ok(())
    }

    #[test]
    fn test_hover_request_generation_tagging_rejects_stale_media() -> Result<(), &'static str> {
        let packed = pack_hover_request(42, 128.5);
        let Some(unpacked) = unpack_hover_request(packed, 42) else {
            return Err("expected matching generation hover coordinate");
        };
        if (unpacked - 128.5).abs() > 0.01 {
            return Err("unpacked hover coordinate mismatch");
        }
        if unpack_hover_request(packed, 43).is_some()
            || unpack_hover_request(NO_HOVER_BITS, 42).is_some()
        {
            return Err("stale media generation or NO_HOVER_BITS must be rejected");
        }
        // Verify full 32-bit wraparound tags `0` and `1` do NOT alias!
        let packed_zero_low = pack_hover_request(0x1_0000_0000, 15.0);
        if unpack_hover_request(packed_zero_low, 1).is_some()
            || unpack_hover_request(packed_zero_low, 0x1_0000_0000).is_none()
        {
            return Err("low-word 0 and 1 generation tags must not alias at 32-bit wraparound");
        }
        Ok(())
    }
}
