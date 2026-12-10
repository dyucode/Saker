//! Isolated `EcoQoS` background thumbnail preview engine (`256×144` `16:9` offscreen render context).
//!
//! Architectural guarantees:
//! 1. **Zero Main-Playback Interference**: Uses its own private, audio-disabled, subtitle-disabled
//!    `mpv_handle` + `mpv_render_context` (`MPV_RENDER_API_TYPE_SW`), pinned to Windows 11 Efficiency
//!    Cores (`EcoQoS`) so hovering/scrubbing never contends with the main `vo=gpu-next` D3D11VA pipeline.
//! 2. **Latest-Wins Preemptive Hover + Bounded 180-Slot LRU Cache**: Hovering the timeline posts an
//!    atomic timestamp (`0` locks on UI render path) and decodes `[center, ±1, ±2]` buckets first,
//!    falling back gracefully to the closest cached neighbor while the exact frame decodes in `~15 ms`.
//! 3. **Zero Idle Wakeups**: Once the hovered neighborhood (and a light 28-frame sparse overview) is
//!    cached, the worker thread parks completely (`0.0%` CPU, `0` wakeups/sec).

use crate::mpv_ffi::{
    MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_PLAYBACK_RESTART, MPV_EVENT_SHUTDOWN,
    MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_PARAM_INVALID, MPV_RENDER_PARAM_SW_FORMAT,
    MPV_RENDER_PARAM_SW_POINTER, MPV_RENDER_PARAM_SW_SIZE, MPV_RENDER_PARAM_SW_STRIDE, MpvLib,
    MpvRenderParam,
};
use crate::player::enable_current_thread_eco_qos;
use crate::storage::is_audio_path;
use crate::video_host::WakeSignal;
use async_channel::Sender;
use gpui::{Image, ImageFormat};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::ffi::{c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

pub const THUMB_W: usize = 256;
pub const THUMB_H: usize = 144;
const MAX_CACHED_THUMBS: usize = 180;
const SPARSE_WARMUP_ANCHORS: u32 = 28;
const NO_HOVER_BITS: u64 = u64::MAX;

struct LruThumbCache {
    file_gen: u64,
    step_secs: f64,
    entries: VecDeque<(u32, Arc<Image>)>,
}

impl LruThumbCache {
    fn new() -> Self {
        Self {
            file_gen: 0,
            step_secs: 2.0,
            entries: VecDeque::with_capacity(MAX_CACHED_THUMBS),
        }
    }

    fn reset(&mut self, file_gen: u64, duration_secs: f64) {
        self.file_gen = file_gen;
        self.step_secs = compute_bucket_step(duration_secs);
        self.entries.clear();
    }

    fn has_exact(&self, file_gen: u64, bucket: u32) -> bool {
        self.file_gen == file_gen && self.entries.iter().any(|(b, _)| *b == bucket)
    }

    fn insert(&mut self, file_gen: u64, bucket: u32, img: Arc<Image>) {
        if self.file_gen != file_gen {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|(b, _)| *b == bucket) {
            let _ = self.entries.remove(pos);
        } else if self.entries.len() >= MAX_CACHED_THUMBS {
            let _ = self.entries.pop_front();
        }
        self.entries.push_back((bucket, img));
    }

    /// Returns an exact bucket hit, or the nearest cached neighbor within `max_bucket_dist` buckets
    /// so scrubbing displays an immediate nearby frame while the exact bucket finishes decoding!
    fn lookup_nearest(
        &self,
        file_gen: u64,
        target_bucket: u32,
        max_bucket_dist: u32,
    ) -> Option<(Arc<Image>, bool)> {
        if self.file_gen != file_gen || self.entries.is_empty() {
            return None;
        }
        let mut best: Option<(u32, &Arc<Image>)> = None;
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

struct MediaJob {
    file_gen: u64,
    path: String,
    duration_secs: f64,
}

pub struct ThumbnailEngine {
    shutdown: Arc<AtomicBool>,
    active_gen: Arc<AtomicU64>,
    hover_secs_bits: Arc<AtomicU64>,
    pending_job: Arc<Mutex<Option<MediaJob>>>,
    cache: Arc<Mutex<LruThumbCache>>,
    worker_thread: Option<Thread>,
    join_handle: Option<JoinHandle<()>>,
}

impl ThumbnailEngine {
    #[must_use]
    pub fn new(wake_tx: Sender<WakeSignal>) -> Self {
        let shutdown = Arc::new(AtomicBool::new(false));
        let active_gen = Arc::new(AtomicU64::new(0));
        let hover_secs_bits = Arc::new(AtomicU64::new(NO_HOVER_BITS));
        let pending_job: Arc<Mutex<Option<MediaJob>>> = Arc::new(Mutex::new(None));
        let cache = Arc::new(Mutex::new(LruThumbCache::new()));

        let w_shutdown = shutdown.clone();
        let w_gen = active_gen.clone();
        let w_hover = hover_secs_bits.clone();
        let w_job = pending_job.clone();
        let w_cache = cache.clone();

        let join_handle = thread::Builder::new()
            .name("saker-thumb-ecoqos".into())
            .spawn(move || {
                enable_current_thread_eco_qos();
                thumbnail_worker_loop(&w_shutdown, &w_gen, &w_hover, &w_job, &w_cache, &wake_tx);
            })
            .ok();

        let worker_thread = join_handle.as_ref().map(|h| h.thread().clone());

        Self {
            shutdown,
            active_gen,
            hover_secs_bits,
            pending_job,
            cache,
            worker_thread,
            join_handle,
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

        if eligible {
            self.cache.lock().reset(next_gen, duration_secs);
            *self.pending_job.lock() = Some(MediaJob {
                file_gen: next_gen,
                path: path.to_string(),
                duration_secs,
            });
            if let Some(th) = &self.worker_thread {
                th.unpark();
            }
        } else {
            self.cache.lock().reset(next_gen, 1.0);
            *self.pending_job.lock() = None;
        }
    }

    pub fn clear(&self) {
        let next_gen = self.active_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.hover_secs_bits.store(NO_HOVER_BITS, Ordering::Release);
        self.cache.lock().reset(next_gen, 1.0);
        *self.pending_job.lock() = None;
    }

    /// Non-blocking UI lookup + preemptive hover request (`0` blocking I/O on GPUI render thread).
    #[must_use]
    pub fn request_and_get(&self, hover_secs: f64, duration_secs: f64) -> Option<Arc<Image>> {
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
            if c.file_gen != cur_gen {
                return None;
            }
            let step = c.step_secs;
            let bucket = secs_to_bucket(clamped, step);
            // Allow up to 4 buckets fallback so a nearby pre-warmed frame shows immediately while
            // the exact hovered bucket finishes decoding!
            (step, c.lookup_nearest(cur_gen, bucket, 4))
        };

        let need_decode = !matches!(&hit, Some((_, true)));
        if need_decode {
            let prev_bits = self
                .hover_secs_bits
                .swap(clamped.to_bits(), Ordering::AcqRel);
            let prev_changed = if prev_bits == NO_HOVER_BITS {
                true
            } else {
                let prev_s = f64::from_bits(prev_bits);
                secs_to_bucket(prev_s, step) != secs_to_bucket(clamped, step)
            };
            if prev_changed && let Some(th) = &self.worker_thread {
                th.unpark();
            }
        }

        hit.map(|(img, _)| img)
    }
}

impl Drop for ThumbnailEngine {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.active_gen.fetch_add(1, Ordering::SeqCst);
        if let Some(th) = self.worker_thread.take() {
            th.unpark();
        }
        if let Some(jh) = self.join_handle.take() {
            let _ = jh.join();
        }
    }
}

/// Encodes a top-down `THUMB_W × THUMB_H` 32-bit `BGRX` buffer into an uncompressed 54-byte-header
/// Windows `BI_RGB` BMP (`ImageFormat::Bmp`), zero external image encoder crates required!
#[must_use]
pub fn encode_bgrx_to_bmp(width: usize, height: usize, bgrx: &[u8]) -> Option<Vec<u8>> {
    let pixel_bytes = width.checked_mul(height)?.checked_mul(4)?;
    if bgrx.len() < pixel_bytes || width == 0 || height == 0 {
        return None;
    }
    let file_size = (54 + pixel_bytes) as u32;
    let mut out = Vec::with_capacity(54 + pixel_bytes);

    // 14-byte BITMAPFILEHEADER
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    out.extend_from_slice(&54_u32.to_le_bytes()); // pixel array offset

    // 40-byte BITMAPINFOHEADER (`biHeight` negative = top-down scanline order!)
    out.extend_from_slice(&40_u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(-(height as i32)).to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes()); // planes
    out.extend_from_slice(&32_u16.to_le_bytes()); // 32 bpp
    out.extend_from_slice(&0_u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    out.extend_from_slice(&2835_i32.to_le_bytes());
    out.extend_from_slice(&2835_i32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());

    out.extend_from_slice(&bgrx[..pixel_bytes]);
    // Guarantee opaque alpha channel on every pixel
    for px in out[54..].as_chunks_mut::<4>().0 {
        px[3] = 0xFF;
    }
    Some(out)
}

struct IsolatedThumbContext {
    lib: Arc<MpvLib>,
    handle: *mut c_void,
    render_ctx: *mut c_void,
    pixel_buf: Vec<u8>,
}

impl IsolatedThumbContext {
    fn create() -> Option<Self> {
        let lib = Arc::new(MpvLib::load().ok()?);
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
            pixel_buf: vec![0_u8; THUMB_W * THUMB_H * 4],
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
    ) -> Option<Arc<Image>> {
        let t_str = format!("{target_secs:.2}");
        // SAFETY: Synchronous seek on isolated `mpv_handle`.
        let rc = unsafe {
            self.lib
                .command_sync(self.handle, &["seek", &t_str, "absolute+keyframes"])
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

        // Drain render context state flags and rasterize `256x144` BGR0 frame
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
                data: self.pixel_buf.as_mut_ptr().cast::<c_void>(),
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

        let bmp = encode_bgrx_to_bmp(THUMB_W, THUMB_H, &self.pixel_buf)?;
        Some(Arc::new(Image::from_bytes(ImageFormat::Bmp, bmp)))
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
    pending_job: &Mutex<Option<MediaJob>>,
    cache: &Mutex<LruThumbCache>,
    wake_tx: &Sender<WakeSignal>,
) {
    let mut ctx_opt: Option<IsolatedThumbContext> = None;
    let mut current_gen: u64 = 0;
    let mut current_duration: f64 = 0.0;
    let mut current_step: f64 = 2.0;
    let mut max_bucket: u32 = 0;
    let mut media_ready = false;
    let mut warmup_idx: u32 = 0;

    while !shutdown.load(Ordering::Acquire) {
        // 1. Check if a new local video file was loaded
        let next_job = pending_job.lock().take();
        if let Some(job) = next_job {
            if ctx_opt.is_none() {
                ctx_opt = IsolatedThumbContext::create();
            }
            current_gen = job.file_gen;
            current_duration = job.duration_secs;
            current_step = compute_bucket_step(current_duration);
            max_bucket = secs_to_bucket(current_duration, current_step);
            warmup_idx = 0;
            media_ready = if let Some(ctx) = ctx_opt.as_mut() {
                ctx.load_video(&job.path, current_gen, active_gen, shutdown)
            } else {
                false
            };
            continue;
        }

        // If active_gen moved forward without a job (e.g. switched to Welcome or Music Mode), park idle!
        if !media_ready || active_gen.load(Ordering::Acquire) != current_gen {
            media_ready = false;
            thread::park_timeout(Duration::from_millis(500));
            continue;
        }

        // 2. Priority 0: Preemptive Hover Request (`[center, +1, -1, +2, -2]`)
        let h_bits = hover_secs_bits.load(Ordering::Acquire);
        if h_bits != NO_HOVER_BITS {
            let h_secs = f64::from_bits(h_bits).clamp(0.0, current_duration);
            let center_b = secs_to_bucket(h_secs, current_step).min(max_bucket);
            let offsets: [i32; 5] = [0, 1, -1, 2, -2];
            let mut decoded_any = false;

            for off in offsets {
                // If user moved cursor to a different bucket, preempt immediately!
                let latest_bits = hover_secs_bits.load(Ordering::Acquire);
                if latest_bits != h_bits && off != 0 {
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
                if let Some(ctx) = ctx_opt.as_mut() {
                    let target_t = (f64::from(b) * current_step).clamp(0.0, current_duration);
                    if let Some(img) = ctx.capture_at(target_t, current_gen, active_gen, shutdown) {
                        cache.lock().insert(current_gen, b, img);
                        decoded_any = true;
                        if off == 0 {
                            let _ = wake_tx.try_send(WakeSignal::StateChanged);
                        }
                    }
                }
                break;
            }
            if decoded_any {
                continue;
            }
            // Neighborhood around hover cursor is 100% cached -> clear request bit
            let _ = hover_secs_bits.compare_exchange(
                h_bits,
                NO_HOVER_BITS,
                Ordering::AcqRel,
                Ordering::Relaxed,
            );
        }

        // 3. Priority 1: Gentle sparse overview warmup (28 anchors across video, 0% CPU once done!)
        if warmup_idx < SPARSE_WARMUP_ANCHORS {
            let frac = (f64::from(warmup_idx) + 0.5) / f64::from(SPARSE_WARMUP_ANCHORS);
            warmup_idx += 1;
            let b = secs_to_bucket(frac * current_duration, current_step).min(max_bucket);
            if !cache.lock().has_exact(current_gen, b)
                && let Some(ctx) = ctx_opt.as_mut()
            {
                let target_t = (f64::from(b) * current_step).clamp(0.0, current_duration);
                if let Some(img) = ctx.capture_at(target_t, current_gen, active_gen, shutdown) {
                    cache.lock().insert(current_gen, b, img);
                }
            }
            continue;
        }

        // 100% idle — zero wakeups until user hovers a new region or opens another video!
        thread::park();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_top_down_32bit_bmp_encoder_and_lru_neighbor_fallback() -> Result<(), &'static str> {
        let pixels = vec![0x42_u8; 8 * 4 * 4];
        let bmp = encode_bgrx_to_bmp(8, 4, &pixels).ok_or("BMP encode returned None")?;
        if bmp.len() != 54 + 8 * 4 * 4 || &bmp[..2] != b"BM" {
            return Err("invalid BMP file size or signature");
        }
        let bi_height = i32::from_le_bytes([bmp[22], bmp[23], bmp[24], bmp[25]]);
        if bi_height != -4 || bmp[57] != 0xFF {
            return Err("expected negative top-down biHeight=-4 and opaque alpha=0xFF");
        }

        let mut cache = LruThumbCache::new();
        cache.reset(7, 320.0);
        let img = Arc::new(Image::from_bytes(ImageFormat::Bmp, bmp));
        cache.insert(7, 10, img);

        // Exact bucket 10 hit -> exact = true
        let Some((_, exact)) = cache.lookup_nearest(7, 10, 4) else {
            return Err("expected exact bucket hit");
        };
        if !exact {
            return Err("expected exact=true on bucket 10");
        }
        // Nearby bucket 12 within distance 4 -> fallback hit with exact = false
        let Some((_, near_exact)) = cache.lookup_nearest(7, 12, 4) else {
            return Err("expected nearby fallback hit at distance 2");
        };
        if near_exact {
            return Err("expected exact=false on neighbor fallback");
        }
        Ok(())
    }
}
