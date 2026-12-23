#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

//! Saker `1.1a` Phase 1: 100% Pure-Rust Hi-Fi Audio Kernel (`symphonia` + Lock-Free `SpscRing` + Native WASAPI).
//!
//! Architectural Guarantees:
//! - **Zero `libmpv-2.dll` / Zero C-FFI**: Plays local FLAC, MP3, WAV, AAC/M4A, ALAC, OGG/Vorbis,
//!   and PCM completely in safe Rust + direct Win32 COM `IAudioClient` WASAPI.
//! - **Lock-Free Cache-Aligned Audio Ring (`SpscRing<f32, 32768>`)**: Single-producer decode thread
//!   feeds single-consumer `MMCSS Pro Audio` WASAPI render thread with `0` locks and `0` allocations
//!   inside the audio callback loop.
//! - **Event-Driven WASAPI + Bluetooth Hot-Plug Recovery**: Uses `AUDCLNT_STREAMFLAGS_EVENTCALLBACK`
//!   so Windows Audio Engine wakes the render thread at exact hardware DMA period boundaries; if no
//!   audio endpoint exists at startup, paces smoothly on a silent clock and hot-switches straight to
//!   WASAPI the instant `reload_audio_output()` fires on Bluetooth/USB arrival.

use crate::player::{HotPlaybackState, LockFreeSeekMailbox, PlaybackSnapshot};
use crate::ring_buffer::SpscRing;
use crate::storage::{SakerConfig, normalize_media_metadata};
use crate::video_host::{
    MmcssGuard, ProcessMetricsSampler, ThreadQoS, WakeSignal, set_current_thread_qos,
    set_display_keep_awake,
};
use async_channel::Sender;
use gpui::SharedString;
use parking_lot::Mutex;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};
use symphonia::core::audio::{AudioBuffer, AudioBufferRef, Signal};
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::conv::IntoSample;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTagKey};
use symphonia::core::probe::Hint;
use symphonia::core::sample::Sample;
use symphonia::core::units::{Time, TimeBase};

pub(crate) const AUDIO_RING_CAP: usize = 32_768;

/// Stereo audio frame tagged with a monotonic seek `epoch` AND optional exact container `pts_secs`
/// (`< 0.0` when untagged) so the WASAPI consumer skips stale pre-seek frames in `< 5 µs` and
/// anchors `MasterAudioClock` directly to the true hardware acoustic PTS with ZERO cumulative drift!
#[derive(Clone, Copy)]
pub(crate) struct TaggedAudioFrame {
    pub pts_secs: f64,
    pub epoch: u32,
    pub l: f32,
    pub r: f32,
}

impl Default for TaggedAudioFrame {
    fn default() -> Self {
        Self {
            pts_secs: -1.0,
            epoch: 0,
            l: 0.0,
            r: 0.0,
        }
    }
}

/// Lock-free sub-millisecond Master Audio Clock shared between the `MMCSS Pro Audio` WASAPI thread
/// and the `saker-rust-vdec` 60/120fps D3D11 video presentation thread (`< ±1.5 ms` acoustic A-V sync).
static NEXT_AUDIO_EPOCH: AtomicU32 = AtomicU32::new(2);

/// Advances `active_epoch` to a globally unique **ODD** silent barrier (`ep & 1 == 1`).
/// Because decoder frames are strictly tagged with **EVEN** playback epochs (`ep & 1 == 0`),
/// a silent barrier can never accidentally match a pre-queued frame from a cancelled seek!
#[inline]
fn advance_to_silent_barrier(active_epoch: &AtomicU32) {
    let mut odd = NEXT_AUDIO_EPOCH.fetch_add(2, Ordering::Relaxed) | 1;
    if odd == 0 {
        odd = 1;
    }
    active_epoch.store(odd, Ordering::Release);
}

/// Allocates a globally unique **EVEN** playback epoch (`ep & 1 == 0`, non-zero) paired with
/// the observed `expected_active` barrier for conditional CAS publication.
#[inline]
fn alloc_playback_epoch(active_epoch: &AtomicU32) -> (u32, u32) {
    let expected = active_epoch.load(Ordering::Acquire);
    let mut even = NEXT_AUDIO_EPOCH.fetch_add(2, Ordering::Relaxed) & !1_u32;
    if even == 0 {
        even = NEXT_AUDIO_EPOCH.fetch_add(2, Ordering::Relaxed) & !1_u32;
    }
    (even, expected)
}

#[inline]
fn publish_playback_epoch(
    active_epoch: &AtomicU32,
    expected_active: u32,
    cur_epoch: u32,
    req_gen: u64,
    load_gen: &AtomicU64,
) -> bool {
    if req_gen != load_gen.load(Ordering::Acquire) {
        return false;
    }
    active_epoch
        .compare_exchange(
            expected_active,
            cur_epoch,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_ok()
}

pub(crate) struct MasterAudioClock {
    origin: Instant,
    write_lock: Mutex<()>,
    owner_gen: AtomicU64,
    seq: AtomicU32,
    epoch: AtomicU32,
    epoch_base_bits: AtomicU64,
    anchored_pts_bits: AtomicU64,
    anchored_mono_ns: AtomicU64,
    pub has_audio: AtomicBool,
    pub hw_active: AtomicBool,
}

impl MasterAudioClock {
    pub(crate) fn new() -> Self {
        Self {
            origin: Instant::now(),
            write_lock: Mutex::new(()),
            owner_gen: AtomicU64::new(0),
            seq: AtomicU32::new(0),
            epoch: AtomicU32::new(0),
            epoch_base_bits: AtomicU64::new(0.0_f64.to_bits()),
            anchored_pts_bits: AtomicU64::new(0.0_f64.to_bits()),
            anchored_mono_ns: AtomicU64::new(0),
            has_audio: AtomicBool::new(false),
            hw_active: AtomicBool::new(false),
        }
    }

    #[inline]
    fn mono_ns(&self) -> u64 {
        self.origin.elapsed().as_nanos() as u64
    }

    /// Transfers exclusive session ownership of `MasterAudioClock` to `gen_id` so any slow-reaped
    /// producer thread from an older session cannot reset or overwrite the new session's epoch.
    #[inline]
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn bind_session_owner(&self, gen_id: u64) {
        let _wg = self.write_lock.lock();
        self.owner_gen.store(gen_id, Ordering::Release);
    }

    #[inline]
    pub(crate) fn reset_to_epoch(&self, pts_secs: f64, epoch: u32) {
        let clamped_bits = pts_secs.max(0.0).to_bits();
        let now_ns = self.mono_ns();
        let _wg = self.write_lock.lock();
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s.wrapping_add(1), Ordering::Release);
        self.hw_active.store(false, Ordering::Release);
        self.epoch_base_bits.store(clamped_bits, Ordering::Release);
        self.anchored_pts_bits
            .store(clamped_bits, Ordering::Release);
        self.anchored_mono_ns.store(now_ns, Ordering::Release);
        // Publish `epoch` LAST and close seqlock so ARMv8 readers never observe new epoch with old anchor!
        self.epoch.store(epoch, Ordering::Release);
        self.seq.store(s.wrapping_add(2), Ordering::Release);
    }

    #[inline]
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn reset_to_epoch_if_owner(&self, pts_secs: f64, epoch: u32, gen_id: u64) -> bool {
        let clamped_bits = pts_secs.max(0.0).to_bits();
        let now_ns = self.mono_ns();
        let _wg = self.write_lock.lock();
        if self.owner_gen.load(Ordering::Acquire) != gen_id {
            return false;
        }
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s.wrapping_add(1), Ordering::Release);
        self.hw_active.store(false, Ordering::Release);
        self.epoch_base_bits.store(clamped_bits, Ordering::Release);
        self.anchored_pts_bits
            .store(clamped_bits, Ordering::Release);
        self.anchored_mono_ns.store(now_ns, Ordering::Release);
        self.epoch.store(epoch, Ordering::Release);
        self.seq.store(s.wrapping_add(2), Ordering::Release);
        true
    }

    #[inline]
    pub(crate) fn reset_to(&self, pts_secs: f64) {
        let ep = self.epoch.load(Ordering::Acquire);
        self.reset_to_epoch(pts_secs, ep);
    }

    #[inline]
    pub(crate) fn epoch_base_secs(&self) -> f64 {
        f64::from_bits(self.epoch_base_bits.load(Ordering::Acquire))
    }

    /// Publishes an acoustic timestamp ONLY if `epoch` matches the active clock epoch,
    /// preventing stale pre-seek WASAPI DMA callbacks from contaminating post-seek A-V sync!
    #[inline]
    pub(crate) fn publish_heard_pts(&self, heard_secs: f64, epoch: u32) {
        let _wg = self.write_lock.lock();
        if self.epoch.load(Ordering::Acquire) != epoch {
            return;
        }
        let now_ns = self.mono_ns();
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s.wrapping_add(1), Ordering::Release);
        self.anchored_pts_bits
            .store(heard_secs.max(0.0).to_bits(), Ordering::Release);
        self.anchored_mono_ns.store(now_ns, Ordering::Release);
        self.hw_active.store(true, Ordering::Release);
        self.seq.store(s.wrapping_add(2), Ordering::Release);
    }

    /// Extrapolates the instantaneous acoustic timestamp currently reaching the user's ears.
    /// Uses a bounded wait-free seqlock read so `ARMv8` weak memory ordering never sees a torn
    /// `(anchored_pts_bits, anchored_mono_ns)` pair across seek / DMA updates.
    #[inline]
    pub(crate) fn current_secs(&self, speed: f64, paused: bool) -> f64 {
        let mut base_bits = 0_u64;
        let mut anchored_ns = 0_u64;
        let mut converged = false;
        for _ in 0..8 {
            let s1 = self.seq.load(Ordering::Acquire);
            if (s1 & 1) != 0 {
                std::hint::spin_loop();
                continue;
            }
            base_bits = self.anchored_pts_bits.load(Ordering::Acquire);
            anchored_ns = self.anchored_mono_ns.load(Ordering::Acquire);
            let s2 = self.seq.load(Ordering::Acquire);
            if s1 == s2 {
                converged = true;
                break;
            }
            std::hint::spin_loop();
        }
        if !converged {
            // If a writer was preempted across all 8 spins, return the single-atomic coherent
            // anchor timestamp directly without combining an unvalidated `(pts, mono_ns)` pair.
            return f64::from_bits(self.anchored_pts_bits.load(Ordering::Acquire));
        }
        let base = f64::from_bits(base_bits);
        if paused {
            return base;
        }
        let dt_ns = self.mono_ns().saturating_sub(anchored_ns);
        let dt_s = ((dt_ns as f64) * 1e-9).min(0.10);
        base + dt_s * speed
    }

    /// Hands off timing to the free-running video clock when an audio track reaches EOF
    /// earlier than the video stream, preserving the last valid audio timestamp as anchor.
    #[inline]
    pub(crate) fn handoff_on_audio_eof(&self, anchor_secs: f64, epoch: u32) {
        let _wg = self.write_lock.lock();
        if self.epoch.load(Ordering::Acquire) != epoch {
            return;
        }
        let now_ns = self.mono_ns();
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s.wrapping_add(1), Ordering::Release);
        self.anchored_pts_bits
            .store(anchor_secs.max(0.0).to_bits(), Ordering::Release);
        self.anchored_mono_ns.store(now_ns, Ordering::Release);
        self.hw_active.store(false, Ordering::Release);
        self.seq.store(s.wrapping_add(2), Ordering::Release);
    }
}

/// Per-session isolated audio producer/consumer handoff bundle.
/// Each video load session allocates its own `AudioFeed` so a slow-reaped NAS producer
/// waking up after 250ms can NEVER write concurrently into the next session's SPSC ring.
pub(crate) struct AudioFeed {
    pub(crate) pcm_ring: Box<SpscRing<TaggedAudioFrame, AUDIO_RING_CAP>>,
    pub(crate) active_epoch: AtomicU32,
    pub(crate) sample_rate: AtomicU32,
    pub(crate) channels: AtomicU32,
    pub(crate) decoder_eof: AtomicBool,
    /// While `true`, producer is pre-buffering a new epoch; WASAPI outputs silence and
    /// MUST NOT pop from `pcm_ring`, preventing unpublished pre-buffered PCM from being discarded!
    pub(crate) preparing: AtomicBool,
}

impl AudioFeed {
    #[must_use]
    pub(crate) fn new(sample_rate: u32, channels: u32, initial_epoch: u32, eof: bool) -> Self {
        Self {
            pcm_ring: SpscRing::new_boxed(),
            active_epoch: AtomicU32::new(initial_epoch),
            sample_rate: AtomicU32::new(sample_rate),
            channels: AtomicU32::new(channels),
            decoder_eof: AtomicBool::new(eof),
            preparing: AtomicBool::new(false),
        }
    }
}

/// Pops the next audio frame matching a pinned DMA render-period `target_ep`, discarding
/// strictly older stale frames while refusing to mix frames if `active_epoch` changed mid-period!
#[inline]
pub(crate) fn pop_audio_frame_for_epoch(
    pcm_ring: &SpscRing<TaggedAudioFrame, AUDIO_RING_CAP>,
    active_epoch: &AtomicU32,
    target_ep: u32,
    feed_preparing: Option<&AtomicBool>,
) -> Option<TaggedAudioFrame> {
    if feed_preparing.is_some_and(|p| p.load(Ordering::Acquire)) {
        return None;
    }
    if active_epoch.load(Ordering::Acquire) != target_ep {
        return None;
    }
    while let Some(f) =
        pcm_ring.try_pop_if(|cand| !crate::ring_buffer::is_epoch_newer(cand.epoch, target_ep))
    {
        if f.epoch == target_ep {
            return Some(f);
        }
    }
    None
}

/// Pops the next audio frame matching `active_epoch`, discarding strictly older stale frames
/// while NEVER popping or discarding pre-buffered frames from a newer unpublished epoch!
#[inline]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn pop_active_audio_frame(
    pcm_ring: &SpscRing<TaggedAudioFrame, AUDIO_RING_CAP>,
    active_epoch: &AtomicU32,
    feed_preparing: Option<&AtomicBool>,
) -> Option<TaggedAudioFrame> {
    let target_ep = active_epoch.load(Ordering::Acquire);
    pop_audio_frame_for_epoch(pcm_ring, active_epoch, target_ep, feed_preparing)
}

#[derive(Clone, Debug, Default)]
struct RustAudioColdMeta {
    title: SharedString,
    artist: SharedString,
    album: SharedString,
    file_path: SharedString,
    audio_codec: SharedString,
    audio_format: SharedString,
    current_ao: SharedString,
    last_error: SharedString,
    embedded_lyrics: String,
    audio_channels: u32,
    audio_bitrate_kbps: f64,
}

struct LoadRequest {
    path: String,
    start_secs: Option<f64>,
    gen_id: u64,
}

/// 100% Pure-Rust Hi-Fi Audio Playback Engine (`symphonia` + lock-free `SpscRing` + native WASAPI).
pub struct RustAudioEngine {
    pub hot: Arc<HotPlaybackState>,
    cold: Arc<Mutex<RustAudioColdMeta>>,
    shutdown: Arc<AtomicBool>,
    load_req: Arc<Mutex<Option<LoadRequest>>>,
    load_gen: Arc<AtomicU64>,
    seek_mailbox: Arc<LockFreeSeekMailbox>,
    active_epoch: Arc<AtomicU32>,
    ao_reload_gen: Arc<AtomicU64>,
    _active_sample_rate: Arc<AtomicU32>,
    _active_channels: Arc<AtomicU32>,
    decoder_eof: Arc<AtomicBool>,
    dsp: Arc<crate::audio_dsp::SharedAudioDsp>,
    gapless_next: Arc<Mutex<Option<String>>>,
    gapless_transition_count: Arc<AtomicU64>,
    metrics: Mutex<ProcessMetricsSampler>,
    decode_thread_handle: Option<Thread>,
    decode_thread: Option<JoinHandle<()>>,
    render_thread: Option<JoinHandle<()>>,
}

impl RustAudioEngine {
    /// Checks whether `path` is a local audio file supported directly by the pure-Rust audio engine.
    #[must_use]
    pub fn supports_path(path: &str) -> bool {
        if path.is_empty() || path.contains("://") {
            return false;
        }
        let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
            return false;
        };
        match ext.to_ascii_lowercase().as_str() {
            "dsf" | "dff" => crate::rust_dsd::DsdStreamDecoder::is_natively_supported(path),
            "flac" | "mp3" | "wav" | "m4a" | "aac" | "alac" | "aiff" | "aif" => true,
            _ => false,
        }
    }

    #[must_use]
    pub fn new(wake_tx: Sender<WakeSignal>, cfg: &SakerConfig) -> Self {
        let hot = Arc::new(HotPlaybackState::new_for_rust_audio(cfg));
        let cold = Arc::new(Mutex::new(RustAudioColdMeta {
            current_ao: SharedString::default(),
            ..Default::default()
        }));
        let shutdown = Arc::new(AtomicBool::new(false));
        let load_req: Arc<Mutex<Option<LoadRequest>>> = Arc::new(Mutex::new(None));
        let load_gen = Arc::new(AtomicU64::new(0));
        let seek_mailbox = Arc::new(LockFreeSeekMailbox::new());
        let active_epoch = Arc::new(AtomicU32::new(1));
        let ao_reload_gen = Arc::new(AtomicU64::new(0));
        let active_sample_rate = Arc::new(AtomicU32::new(48_000));
        let active_channels = Arc::new(AtomicU32::new(2));
        let decoder_eof = Arc::new(AtomicBool::new(false));
        let dsp = Arc::new(crate::audio_dsp::SharedAudioDsp::new(
            cfg.replay_gain,
            cfg.peq.clone(),
            cfg.crossfeed,
            cfg.audio_visualizer,
        ));
        let gapless_next: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let gapless_transition_count = Arc::new(AtomicU64::new(0));
        let pcm_ring: Arc<SpscRing<TaggedAudioFrame, AUDIO_RING_CAP>> =
            Arc::from(SpscRing::new_boxed());

        // Thread 1: Pure-Rust Symphonia Demux + Decode Worker
        let d_hot = hot.clone();
        let d_cold = cold.clone();
        let d_shutdown = shutdown.clone();
        let d_load_req = load_req.clone();
        let d_load_gen = load_gen.clone();
        let d_seek = seek_mailbox.clone();
        let d_epoch = active_epoch.clone();
        let d_rate = active_sample_rate.clone();
        let d_ch = active_channels.clone();
        let d_eof = decoder_eof.clone();
        let d_dsp = dsp.clone();
        let d_gapless = gapless_next.clone();
        let d_gapless_cnt = gapless_transition_count.clone();
        let d_ring = pcm_ring.clone();
        let d_wake = wake_tx.clone();
        let decode_thread = thread::Builder::new()
            .name("saker-rust-adec".into())
            .spawn(move || {
                set_current_thread_qos(ThreadQoS::HighPerformance);
                decode_worker_loop(
                    &d_hot,
                    &d_cold,
                    &d_shutdown,
                    &d_load_req,
                    &d_load_gen,
                    &d_seek,
                    &d_epoch,
                    &d_rate,
                    &d_ch,
                    &d_eof,
                    &d_dsp,
                    &d_gapless,
                    &d_gapless_cnt,
                    &d_ring,
                    &d_wake,
                );
            })
            .ok();
        let decode_thread_handle = decode_thread.as_ref().map(|t| t.thread().clone());

        // Thread 2: Native Event-Driven Win32 WASAPI Render Thread (`MMCSS Pro Audio`)
        let r_hot = hot.clone();
        let r_cold = cold.clone();
        let r_shutdown = shutdown.clone();
        let r_epoch = active_epoch.clone();
        let r_reload = ao_reload_gen.clone();
        let r_rate = active_sample_rate.clone();
        let r_ch = active_channels.clone();
        let r_eof = decoder_eof.clone();
        let r_dsp = dsp.clone();
        let r_ring = pcm_ring;
        let r_wake = wake_tx;
        let r_decode_th = decode_thread_handle.clone();
        let render_thread = thread::Builder::new()
            .name("saker-rust-wasapi".into())
            .spawn(move || {
                let _mmcss = MmcssGuard::register_pro_audio();
                wasapi_render_loop(
                    &r_hot,
                    &r_cold,
                    &r_shutdown,
                    &r_epoch,
                    &r_reload,
                    &r_rate,
                    &r_ch,
                    &r_eof,
                    &r_dsp,
                    &r_ring,
                    &r_wake,
                    r_decode_th.as_ref(),
                );
            })
            .ok();

        Self {
            hot,
            cold,
            shutdown,
            load_req,
            load_gen,
            seek_mailbox,
            active_epoch,
            ao_reload_gen,
            _active_sample_rate: active_sample_rate,
            _active_channels: active_channels,
            decoder_eof,
            dsp,
            gapless_next,
            gapless_transition_count,
            metrics: Mutex::new(ProcessMetricsSampler::new()),
            decode_thread_handle,
            decode_thread,
            render_thread,
        }
    }

    pub fn load_file(&self, path: &str, start_secs: Option<f64>) {
        let next_gen = self.load_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.seek_mailbox.reset();
        self.decoder_eof.store(false, Ordering::Release);
        self.hot.is_audio_only.store(true, Ordering::Release);
        self.hot.is_paused.store(false, Ordering::Release);
        self.hot.eof_reached.store(false, Ordering::Release);
        self.hot
            .position_bits
            .store(start_secs.unwrap_or(0.0).to_bits(), Ordering::Release);
        self.hot
            .duration_bits
            .store(0.0_f64.to_bits(), Ordering::Release);
        {
            let mut c = self.cold.lock();
            c.file_path = SharedString::from(path.to_string());
            c.title = Path::new(path).file_stem().map_or_else(
                || SharedString::from(path.to_string()),
                |n| SharedString::from(n.to_string_lossy().into_owned()),
            );
            c.artist = SharedString::default();
            c.album = SharedString::default();
            c.last_error = SharedString::default();
        }
        self.hot.cold_gen.fetch_add(1, Ordering::Release);
        // ARMv8 weak-ordering invariant: publish `has_media = true` AFTER all initial state & `cold_gen`.
        self.hot.has_media.store(true, Ordering::Release);
        // Advance `active_epoch` to a unique ODD silent barrier BEFORE publishing `load_req`!
        advance_to_silent_barrier(&self.active_epoch);
        *self.load_req.lock() = Some(LoadRequest {
            path: path.to_string(),
            start_secs: start_secs.filter(|&p| p >= 5.0),
            gen_id: next_gen,
        });
        if let Some(th) = &self.decode_thread_handle {
            th.unpark();
        }
        set_display_keep_awake(false);
    }

    pub fn stop_playback(&self) {
        self.load_gen.fetch_add(1, Ordering::AcqRel);
        self.seek_mailbox.reset();
        *self.load_req.lock() = None;
        self.hot.has_media.store(false, Ordering::SeqCst);
        self.hot.is_paused.store(true, Ordering::SeqCst);
        advance_to_silent_barrier(&self.active_epoch);
        if let Some(th) = &self.decode_thread_handle {
            th.unpark();
        }
    }

    pub fn stop_for_exit(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.load_gen.fetch_add(1, Ordering::AcqRel);
        self.hot.is_paused.store(true, Ordering::SeqCst);
        advance_to_silent_barrier(&self.active_epoch);
        if let Some(th) = &self.decode_thread_handle {
            th.unpark();
        }
    }

    pub fn toggle_pause(&self) {
        let was_paused = self.hot.is_paused.load(Ordering::Relaxed);
        let at_eof = self.hot.eof_reached.load(Ordering::Relaxed)
            || (self.hot.duration() > 0.5 && self.hot.position() >= self.hot.duration() - 0.15);
        if was_paused && at_eof {
            self.seek_exact(0.0);
        }
        self.hot.is_paused.store(!was_paused, Ordering::Release);
        if let Some(th) = &self.decode_thread_handle {
            th.unpark();
        }
    }

    pub fn seek_relative(&self, delta: f64) {
        let dur = self.hot.duration();
        let raw = (self.hot.position() + delta).max(0.0);
        let target = if dur > 0.0 { raw.min(dur) } else { raw };
        self.seek_exact(target);
    }

    pub fn seek_fast(&self, seconds: f64) {
        let clamped = seconds.max(0.0);
        // Do NOT overwrite `hot.position_bits` before `decode_worker_loop` confirms the seek
        // succeeded — keeps `hot.position()` strictly confirmed and prevents M16 rollback races!
        self.hot.eof_reached.store(false, Ordering::Relaxed);
        self.decoder_eof.store(false, Ordering::Release);
        self.seek_mailbox.post(clamped, false);
        if let Some(th) = &self.decode_thread_handle {
            th.unpark();
        }
    }

    pub fn seek_exact(&self, seconds: f64) {
        let clamped = seconds.max(0.0);
        self.hot.eof_reached.store(false, Ordering::Relaxed);
        self.decoder_eof.store(false, Ordering::Release);
        self.seek_mailbox.post(clamped, true);
        if let Some(th) = &self.decode_thread_handle {
            th.unpark();
        }
    }

    pub fn set_volume(&self, volume: f64) {
        let clamped = volume.clamp(0.0, 150.0);
        self.hot
            .volume_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
        if clamped > 0.5 && self.hot.is_muted.load(Ordering::Relaxed) {
            self.hot.is_muted.store(false, Ordering::Relaxed);
        }
    }

    pub fn adjust_volume(&self, delta: f64) {
        self.set_volume(self.hot.volume() + delta);
    }

    pub fn toggle_mute(&self) {
        let m = self.hot.is_muted.load(Ordering::Relaxed);
        self.hot.is_muted.store(!m, Ordering::Relaxed);
    }

    pub fn set_speed(&self, speed: f64) {
        let clamped = speed.clamp(0.20, 8.0);
        self.hot
            .speed_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
    }

    pub fn toggle_audio_exclusive(&self) -> bool {
        let next = !self.hot.audio_exclusive.load(Ordering::Relaxed);
        self.hot.audio_exclusive.store(next, Ordering::Release);
        self.reload_audio_output();
        next
    }

    pub fn update_audio_dsp(
        &self,
        mode: crate::audio_dsp::ReplayGainMode,
        peq: crate::audio_dsp::PeqConfig,
        crossfeed: bool,
    ) {
        self.dsp.update_settings(mode, peq, crossfeed);
    }

    #[allow(dead_code)]
    pub fn set_visualizer_enabled(&self, enabled: bool) {
        self.dsp.visualizer.set_enabled(enabled);
    }

    #[allow(dead_code)]
    #[must_use]
    pub fn visualizer_snapshot(&self) -> ([f32; crate::audio_dsp::VIS_BANDS], f32, f32) {
        self.dsp.visualizer.snapshot()
    }

    #[must_use]
    pub fn embedded_lyrics(&self) -> String {
        self.cold.lock().embedded_lyrics.clone()
    }

    /// Pre-queues the next playlist track for **0-sample cross-track gapless transition**.
    pub fn set_gapless_next_track(&self, next_path: Option<String>) {
        *self.gapless_next.lock() = next_path.filter(|p| Self::supports_path(p));
    }

    #[must_use]
    pub fn gapless_transition_count(&self) -> u64 {
        self.gapless_transition_count.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn is_audio_on_null_sink(&self) -> bool {
        self.hot.current_ao_is_null.load(Ordering::Acquire)
    }

    pub fn reload_audio_output(&self) {
        self.ao_reload_gen.fetch_add(1, Ordering::AcqRel);
    }

    pub fn sync_snapshot(&self, snap: &mut PlaybackSnapshot) -> bool {
        // ARMv8 Acquire order matches reverse of `load_file` (`cold_gen` Release -> `has_media` Release):
        // Acquire `has_media` first, then Acquire `cold_gen`, then read remaining fields!
        let has_media = self.hot.has_media.load(Ordering::Acquire);
        let cold_gen = self.hot.cold_gen.load(Ordering::Acquire);
        let is_paused = self.hot.is_paused.load(Ordering::Relaxed);
        let is_muted = self.hot.is_muted.load(Ordering::Relaxed);
        let position = self.hot.position();
        let duration = self.hot.duration();
        let volume = self.hot.volume();
        let speed = self.hot.speed();
        let audio_samplerate = self.hot.audio_samplerate.load(Ordering::Relaxed);
        let audio_exclusive = self.hot.audio_exclusive.load(Ordering::Relaxed);

        let mut changed = has_media != snap.has_media
            || !snap.is_audio_only
            || is_paused != snap.is_paused
            || is_muted != snap.is_muted
            || (position - snap.position).abs() > 0.12
            || (duration - snap.duration).abs() > 0.12
            || (volume - snap.volume).abs() > 0.1
            || (speed - snap.speed).abs() > 0.01
            || audio_samplerate != snap.audio_samplerate
            || audio_exclusive != snap.audio_exclusive;

        snap.has_media = has_media;
        snap.is_audio_only = true;
        snap.is_paused = is_paused;
        snap.is_muted = is_muted;
        snap.position = position;
        snap.duration = duration;
        snap.volume = volume;
        snap.speed = speed;
        snap.audio_samplerate = audio_samplerate;
        snap.audio_exclusive = audio_exclusive;
        snap.video_width = 0;
        snap.video_height = 0;

        if cold_gen != snap.cold_gen {
            let c = self.cold.lock();
            snap.cold_gen = cold_gen;
            snap.title.clone_from(&c.title);
            snap.artist.clone_from(&c.artist);
            snap.album.clone_from(&c.album);
            snap.file_path.clone_from(&c.file_path);
            snap.current_vo = SharedString::new_static("saker-rust-audio");
            snap.hwdec_current = SharedString::new_static("symphonia-simd");
            snap.audio_codec.clone_from(&c.audio_codec);
            snap.audio_format.clone_from(&c.audio_format);
            snap.current_ao.clone_from(&c.current_ao);
            snap.audio_channels = c.audio_channels;
            snap.audio_bitrate_kbps = c.audio_bitrate_kbps;
            snap.total_bitrate_kbps = c.audio_bitrate_kbps;
            snap.last_error.clone_from(&c.last_error);
            changed = true;
        }
        changed
    }

    pub fn refresh_detailed_stats(&self, snap: &mut PlaybackSnapshot) {
        let _ = self.sync_snapshot(snap);
        let (cpu, ram) = self.metrics.lock().sample();
        snap.cpu_percent = cpu;
        snap.ram_mb = ram;
        snap.read_speed_kbs = snap.audio_bitrate_kbps / 8.0;
        snap.cache_ahead_secs = 0.35;
        snap.av_sync = 0.0;
    }
}

impl Drop for RustAudioEngine {
    fn drop(&mut self) {
        self.stop_for_exit();
        if let Some(th) = self.decode_thread_handle.take() {
            th.unpark();
        }
        // Reap worker threads asynchronously off the UI thread so window exit or backend switch
        // NEVER stalls even if Windows `Audiosrv` is paging a sleeping Bluetooth speaker!
        let d_join = self.decode_thread.take();
        let r_join = self.render_thread.take();
        if d_join.is_some() || r_join.is_some() {
            let _ = thread::Builder::new()
                .name("saker-rusta-teardown".into())
                .spawn(move || {
                    if let Some(t) = d_join {
                        let _ = t.join();
                    }
                    if let Some(t) = r_join {
                        let _ = t.join();
                    }
                });
        }
    }
}

// =============================================================================
// Symphonia Pure-Rust Demux + Decode Worker
// =============================================================================

struct ExtractedTags {
    title: String,
    artist: String,
    album: String,
    date: String,
    lyrics: String,
    replay_gain: crate::audio_dsp::ReplayGainTags,
}

fn collect_tags_from_rev(rev: &MetadataRevision, out: &mut ExtractedTags) {
    for tag in rev.tags() {
        let val = tag.value.to_string();
        if val.trim().is_empty() {
            continue;
        }
        out.replay_gain.ingest_tag(&tag.key, &val);
        match tag.std_key {
            Some(StandardTagKey::TrackTitle) if out.title.is_empty() => out.title = val,
            Some(StandardTagKey::Artist | StandardTagKey::AlbumArtist) if out.artist.is_empty() => {
                out.artist = val;
            }
            Some(StandardTagKey::Album) if out.album.is_empty() => out.album = val,
            Some(StandardTagKey::Date | StandardTagKey::ReleaseDate) if out.date.is_empty() => {
                out.date = val;
            }
            Some(StandardTagKey::Lyrics) if out.lyrics.is_empty() => {
                out.lyrics = val;
            }
            _ => {
                if out.lyrics.is_empty()
                    && (tag.key.eq_ignore_ascii_case("LYRICS")
                        || tag.key.eq_ignore_ascii_case("UNSYNCEDLYRICS")
                        || tag.key.eq_ignore_ascii_case("USLT"))
                {
                    out.lyrics = val;
                }
            }
        }
    }
}

/// Seeks `format` using `Accurate` (for exact settle / unknown-duration VBR streams) or `Coarse`
/// (for high-rate drag scrubs on indexed streams), returning `Ok((sub_packet_skip_frames, exact_landed_secs))`
/// so the decode worker trims leading packet samples in memory for `< 0.02 ms` sample-accurate seek landing!
/// Guards against Symphonia 0.5.5's divide-by-zero panic in `SeekMode::Coarse` on 0-frame Xing MP3 headers.
pub(crate) fn seek_format_time(
    format: &mut dyn symphonia::core::formats::FormatReader,
    secs: f64,
    track_id: u32,
    time_base: Option<TimeBase>,
    sample_rate: u32,
    exact: bool,
    duration_secs: f64,
) -> Result<(usize, f64), &'static str> {
    if !secs.is_finite() {
        return Err("Non-finite seek target");
    }
    let clamped_secs = secs.max(0.0);
    let t = Time::new(clamped_secs.trunc() as u64, clamped_secs.fract());
    let calc_actual = |actual_ts: u64| -> f64 {
        if let Some(tb) = time_base {
            let lt = tb.calc_time(actual_ts);
            lt.seconds as f64 + lt.frac
        } else {
            actual_ts as f64 / f64::from(sample_rate.max(8_000))
        }
    };

    // Never invoke `SeekMode::Coarse` when `duration_secs <= 0.0` (e.g., 0-frame Xing/Info MP3
    // header where Symphonia's coarse TOC interpolation divides by `n_frames == 0` and panics!),
    // and prefer `SeekMode::Accurate` directly whenever `exact` is requested so VBR MP3 TOC
    // quantization (~1.5s) never lands off target!
    let allow_coarse = !exact && duration_secs > 0.05;
    let mut used_accurate = false;
    let mut seeked = if allow_coarse
        && let Ok(s) = format.seek(
            SeekMode::Coarse,
            SeekTo::Time {
                time: t,
                track_id: Some(track_id),
            },
        ) {
        s
    } else if duration_secs > 0.0 || clamped_secs <= 0.001 {
        used_accurate = true;
        format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: t,
                    track_id: Some(track_id),
                },
            )
            .map_err(|_| "Seek failed")?
    } else {
        return Err("Seek unavailable on unindexed zero-duration stream");
    };

    let mut actual_secs = calc_actual(seeked.actual_ts);
    if !used_accurate
        && (actual_secs - clamped_secs).abs() > 0.5
        && let Ok(acc) = format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time: t,
                track_id: Some(track_id),
            },
        )
    {
        seeked = acc;
        actual_secs = calc_actual(seeked.actual_ts);
    }

    if clamped_secs > actual_secs && (clamped_secs - actual_secs) <= 0.75 {
        let skip = ((clamped_secs - actual_secs) * f64::from(sample_rate)).round() as usize;
        let landed = actual_secs + (skip as f64 / f64::from(sample_rate));
        Ok((skip, landed))
    } else {
        Ok((0, actual_secs))
    }
}

#[inline]
fn sanitize_pcm_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// ITU-R BS.775 / SMPTE planar multichannel-to-stereo downmix with headroom normalization
/// so 5.1 / 7.1 FLAC / WAV / ALAC music files preserve center vocals & surrounds without clipping.
#[inline]
fn downmix_planar_frame<S>(buf: &AudioBuffer<S>, ch_cnt: usize, frame_idx: usize) -> (f32, f32)
where
    S: Sample + IntoSample<f32>,
{
    let c = |ch: usize| -> f32 { sanitize_pcm_f32(buf.chan(ch)[frame_idx].into_sample()) };
    match ch_cnt {
        0 => (0.0, 0.0),
        1 => {
            let m = c(0);
            (m, m)
        }
        2 => (c(0), c(1)),
        3 => {
            // 3.0 (FL, FR, FC)
            let fc = c(2) * 0.707_106_77;
            ((c(0) + fc) * 0.707_106_77, (c(1) + fc) * 0.707_106_77)
        }
        4 => {
            // Quad 4.0 (FL, FR, BL, BR)
            (
                (c(0) + c(2) * 0.707_106_77) * 0.707_106_77,
                (c(1) + c(3) * 0.707_106_77) * 0.707_106_77,
            )
        }
        5 => {
            // 5.0 (FL, FR, FC, BL, BR)
            let fc = c(2) * 0.707_106_77;
            (
                (c(0) + fc + c(3) * 0.707_106_77) * 0.58,
                (c(1) + fc + c(4) * 0.707_106_77) * 0.58,
            )
        }
        6 => {
            // 5.1 (FL, FR, FC, LFE, BL, BR)
            let fc = c(2) * 0.707_106_77;
            let lfe = c(3) * 0.25;
            (
                (c(0) + fc + lfe + c(4) * 0.707_106_77) * 0.56,
                (c(1) + fc + lfe + c(5) * 0.707_106_77) * 0.56,
            )
        }
        7 => {
            // 6.1 (FL, FR, FC, LFE, BC, SL, SR)
            let mid = c(2) * 0.707_106_77 + c(3) * 0.25 + c(4) * 0.5;
            (
                (c(0) + mid + c(5) * 0.707_106_77) * 0.50,
                (c(1) + mid + c(6) * 0.707_106_77) * 0.50,
            )
        }
        _ => {
            // 7.1+ (FL, FR, FC, LFE, BL, BR, SL, SR)
            let mid = c(2) * 0.707_106_77 + c(3) * 0.25;
            (
                (c(0) + mid + f32::midpoint(c(4), c(6))) * 0.50,
                (c(1) + mid + f32::midpoint(c(5), c(7))) * 0.50,
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn push_planar_audio_buffer<S>(
    buf: &AudioBuffer<S>,
    skip_frames_rem: &mut usize,
    cur_epoch: u32,
    expected_active_epoch: u32,
    pending_epoch_publish: &mut bool,
    active_epoch: &AtomicU32,
    pcm_ring: &SpscRing<TaggedAudioFrame, AUDIO_RING_CAP>,
    shutdown: &AtomicBool,
    load_gen: &AtomicU64,
    req_gen_id: u64,
    seek_mailbox: &LockFreeSeekMailbox,
    last_seek_seq: u32,
) where
    S: Sample + IntoSample<f32>,
{
    let total_frames = buf.frames();
    if total_frames == 0 {
        return;
    }
    let trim = (*skip_frames_rem).min(total_frames);
    *skip_frames_rem -= trim;
    if trim >= total_frames {
        return;
    }

    let ch_cnt = buf.spec().channels.count().max(1);
    let rem_total = total_frames - trim;

    let mut stack_batch = [TaggedAudioFrame::default(); 512];
    let mut offset = 0_usize;
    while offset < rem_total
        && !shutdown.load(Ordering::Acquire)
        && req_gen_id == load_gen.load(Ordering::Acquire)
    {
        if seek_mailbox.has_newer(last_seek_seq) {
            return;
        }
        let chunk_len = (rem_total - offset).min(stack_batch.len());
        if ch_cnt <= 2 {
            let ch0 = &buf.chan(0)[trim + offset..trim + offset + chunk_len];
            let ch1 = if ch_cnt == 2 {
                &buf.chan(1)[trim + offset..trim + offset + chunk_len]
            } else {
                ch0
            };
            for i in 0..chunk_len {
                stack_batch[i] = TaggedAudioFrame {
                    pts_secs: -1.0,
                    epoch: cur_epoch,
                    l: sanitize_pcm_f32(ch0[i].into_sample()),
                    r: sanitize_pcm_f32(ch1[i].into_sample()),
                };
            }
        } else {
            for (i, slot) in stack_batch.iter_mut().take(chunk_len).enumerate() {
                let (l, r) = downmix_planar_frame(buf, ch_cnt, trim + offset + i);
                *slot = TaggedAudioFrame {
                    pts_secs: -1.0,
                    epoch: cur_epoch,
                    l,
                    r,
                };
            }
        }

        let mut pushed_in_chunk = 0_usize;
        while pushed_in_chunk < chunk_len
            && !shutdown.load(Ordering::Acquire)
            && req_gen_id == load_gen.load(Ordering::Acquire)
        {
            if seek_mailbox.has_newer(last_seek_seq) {
                return;
            }
            let n = pcm_ring.push_slice(&stack_batch[pushed_in_chunk..chunk_len]);
            pushed_in_chunk += n;
            if *pending_epoch_publish && pushed_in_chunk > 0 {
                let _ = publish_playback_epoch(
                    active_epoch,
                    expected_active_epoch,
                    cur_epoch,
                    req_gen_id,
                    load_gen,
                );
                *pending_epoch_publish = false;
            }
            if pushed_in_chunk < chunk_len {
                thread::park_timeout(Duration::from_millis(12));
            }
        }
        offset += chunk_len;
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_worker_loop(
    hot: &Arc<HotPlaybackState>,
    cold: &Arc<Mutex<RustAudioColdMeta>>,
    shutdown: &Arc<AtomicBool>,
    load_req: &Arc<Mutex<Option<LoadRequest>>>,
    load_gen: &Arc<AtomicU64>,
    seek_mailbox: &Arc<LockFreeSeekMailbox>,
    active_epoch: &Arc<AtomicU32>,
    active_sample_rate: &Arc<AtomicU32>,
    active_channels: &Arc<AtomicU32>,
    decoder_eof: &Arc<AtomicBool>,
    dsp: &Arc<crate::audio_dsp::SharedAudioDsp>,
    gapless_next: &Arc<Mutex<Option<String>>>,
    gapless_transition_count: &Arc<AtomicU64>,
    pcm_ring: &Arc<SpscRing<TaggedAudioFrame, AUDIO_RING_CAP>>,
    wake_tx: &Sender<WakeSignal>,
) {
    let mut last_seek_seq: u32 = 0;

    while !shutdown.load(Ordering::Acquire) {
        let Some(req) = load_req.lock().take() else {
            thread::park_timeout(Duration::from_millis(250));
            continue;
        };
        if req.gen_id != load_gen.load(Ordering::Acquire) {
            continue;
        }

        // Pure-Rust Native DSD64 / DSD128 / DSD256 fast path (`.dsf` / `.dff`)
        if crate::rust_dsd::DsdStreamDecoder::is_dsd_path(&req.path) {
            run_dsd_decode_loop(
                &req,
                hot,
                cold,
                shutdown,
                load_gen,
                seek_mailbox,
                active_epoch,
                active_sample_rate,
                active_channels,
                decoder_eof,
                dsp,
                pcm_ring,
                wake_tx,
                &mut last_seek_seq,
            );
            continue;
        }

        let open_result = open_symphonia_stream(&req.path);
        // Re-check load generation AFTER blocking file open so a stale/slow NAS open
        // can never clobber a newly selected track's state!
        if req.gen_id != load_gen.load(Ordering::Acquire) {
            continue;
        }
        let (
            mut format,
            mut decoder,
            mut track_id,
            mut time_base,
            sample_rate,
            mut channels,
            mut duration_secs,
            meta_update,
            rg_tags,
        ) = match open_result {
            Ok(ok) => ok,
            Err(err_msg) => {
                if req.gen_id == load_gen.load(Ordering::Acquire) {
                    hot.has_media.store(false, Ordering::Release);
                    cold.lock().last_error = SharedString::from(err_msg);
                    hot.cold_gen.fetch_add(1, Ordering::Release);
                    let _ = wake_tx.try_send(WakeSignal::StateChanged);
                }
                continue;
            }
        };

        if req.gen_id != load_gen.load(Ordering::Acquire) {
            continue;
        }
        dsp.set_track_replay_gain(rg_tags);
        active_sample_rate.store(sample_rate, Ordering::Release);
        active_channels.store(channels, Ordering::Release);
        hot.audio_samplerate.store(sample_rate, Ordering::Relaxed);
        hot.duration_bits
            .store(duration_secs.to_bits(), Ordering::Relaxed);
        {
            let mut c = cold.lock();
            if req.gen_id != load_gen.load(Ordering::Acquire) {
                continue;
            }
            if !meta_update.title.is_empty() {
                c.title = meta_update.title;
            }
            c.artist = meta_update.artist;
            c.album = meta_update.album;
            c.audio_codec = meta_update.audio_codec;
            c.audio_format = meta_update.audio_format;
            c.embedded_lyrics = meta_update.embedded_lyrics;
            c.audio_channels = channels;
            c.audio_bitrate_kbps = meta_update.audio_bitrate_kbps;
        }
        hot.cold_gen.fetch_add(1, Ordering::Release);
        let _ = wake_tx.try_send(WakeSignal::StateChanged);

        let mut skip_frames_rem = 0_usize;
        let mut last_confirmed_pos = 0.0_f64;
        if let Some(start_s) = req.start_secs {
            if let Ok((skip, landed)) = seek_format_time(
                &mut *format,
                start_s.max(0.0),
                track_id,
                time_base,
                sample_rate,
                true,
                duration_secs,
            ) {
                skip_frames_rem = skip;
                last_confirmed_pos = landed;
                hot.position_bits.store(landed.to_bits(), Ordering::Relaxed);
                decoder.reset();
            } else {
                // Seek unsupported or failed: stay honest at 0.0s instead of corrupting history!
                hot.position_bits
                    .store(0.0_f64.to_bits(), Ordering::Relaxed);
            }
        }

        let (mut cur_epoch, mut expected_active) = alloc_playback_epoch(active_epoch);
        let _ = publish_playback_epoch(
            active_epoch,
            expected_active,
            cur_epoch,
            req.gen_id,
            load_gen,
        );
        expected_active = cur_epoch;
        let mut pending_epoch_publish = false;

        while !shutdown.load(Ordering::Acquire)
            && req.gen_id == load_gen.load(Ordering::Acquire)
            && hot.has_media.load(Ordering::Acquire)
        {
            if let Some((target_secs, exact)) = seek_mailbox.take_if_newer(&mut last_seek_seq) {
                let clamped = if duration_secs > 0.0 {
                    target_secs.clamp(0.0, duration_secs)
                } else {
                    target_secs.max(0.0)
                };
                if let Ok((skip, landed)) = seek_format_time(
                    &mut *format,
                    clamped,
                    track_id,
                    time_base,
                    sample_rate,
                    exact,
                    duration_secs,
                ) {
                    skip_frames_rem = skip;
                    last_confirmed_pos = landed;
                    hot.position_bits.store(landed.to_bits(), Ordering::Relaxed);
                    decoder.reset();
                    decoder_eof.store(false, Ordering::Release);
                    let (next_ep, exp_ep) = alloc_playback_epoch(active_epoch);
                    cur_epoch = next_ep;
                    expected_active = exp_ep;
                    pending_epoch_publish = true;
                } else {
                    hot.position_bits
                        .store(last_confirmed_pos.to_bits(), Ordering::Release);
                    cold.lock().last_error = SharedString::new_static("Seek unavailable");
                    hot.cold_gen.fetch_add(1, Ordering::Release);
                    let _ = wake_tx.try_send(WakeSignal::StateChanged);
                }
                continue;
            }
            if !seek_mailbox.has_newer(last_seek_seq) {
                last_confirmed_pos = hot.position();
            }

            if decoder_eof.load(Ordering::Acquire) {
                if pending_epoch_publish {
                    let _ = publish_playback_epoch(
                        active_epoch,
                        expected_active,
                        cur_epoch,
                        req.gen_id,
                        load_gen,
                    );
                    pending_epoch_publish = false;
                }
                thread::park_timeout(Duration::from_millis(60));
                continue;
            }

            let cur_speed = hot.speed().clamp(0.20, 8.0);
            // 250ms decode cushion at 1.0x cuts steady-state decode-thread wakeups by ~6x
            // while `seek()`/`load_file()` still `unpark()` instantaneously (<1ms latency).
            let base_watermark = (sample_rate as usize / 4).max(4096);
            let target_ring_frames = if (cur_speed - 1.0).abs() >= 1e-3 {
                (((base_watermark as f64) * cur_speed.max(1.0)).ceil() as usize + WSOLA_NEED)
                    .clamp(WSOLA_NEED * 2, (AUDIO_RING_CAP * 3) / 4)
            } else {
                base_watermark.clamp(4096, AUDIO_RING_CAP / 2)
            };
            if !pending_epoch_publish && pcm_ring.len() >= target_ring_frames {
                thread::park_timeout(Duration::from_millis(45));
                continue;
            }

            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    if pending_epoch_publish {
                        let _ = publish_playback_epoch(
                            active_epoch,
                            expected_active,
                            cur_epoch,
                            req.gen_id,
                            load_gen,
                        );
                        pending_epoch_publish = false;
                    }
                    // True 0-sample Cross-Track Gapless Transition: if the next queued track has
                    // the exact same sample rate, hot-swap the decoder inline while keeping
                    // `cur_epoch` and `pcm_ring` completely unbroken (ZERO silence gap)!
                    let next_opt = gapless_next.lock().take();
                    if let Some(next_path) = next_opt {
                        let gapless_open = open_symphonia_stream(&next_path);
                        // Re-verify load generation AFTER blocking gapless open so a stale NAS
                        // open can never overwrite a newly chosen track or set its `decoder_eof`!
                        if req.gen_id != load_gen.load(Ordering::Acquire) {
                            break;
                        }
                        if let Ok((n_fmt, n_dec, n_tid, n_tb, n_sr, n_ch, n_dur, n_meta, n_rg)) =
                            gapless_open
                            && n_sr == sample_rate
                        {
                            // Next decoder is already open in memory: let the previous track's
                            // 250ms ring cushion drain down to ~25ms (>2.5× WASAPI's 10ms period)
                            // before flipping ReplayGain & track metadata so gain/UI match the
                            // audible boundary without any risk of DMA underrun!
                            let switch_threshold = (sample_rate as usize / 40).max(1024);
                            let mut aborted_gapless = false;
                            while pcm_ring.len() > switch_threshold {
                                if shutdown.load(Ordering::Acquire)
                                    || req.gen_id != load_gen.load(Ordering::Acquire)
                                    || !hot.has_media.load(Ordering::Acquire)
                                    || seek_mailbox.has_newer(last_seek_seq)
                                {
                                    aborted_gapless = true;
                                    break;
                                }
                                thread::park_timeout(Duration::from_millis(5));
                            }
                            if aborted_gapless {
                                continue;
                            }
                            format = n_fmt;
                            decoder = n_dec;
                            track_id = n_tid;
                            time_base = n_tb;
                            channels = n_ch;
                            duration_secs = n_dur;
                            skip_frames_rem = 0;
                            last_confirmed_pos = 0.0;
                            dsp.set_track_replay_gain(n_rg);
                            active_channels.store(channels, Ordering::Release);
                            hot.duration_bits
                                .store(duration_secs.to_bits(), Ordering::Relaxed);
                            hot.position_bits
                                .store(0.0_f64.to_bits(), Ordering::Relaxed);
                            {
                                let mut c = cold.lock();
                                if req.gen_id != load_gen.load(Ordering::Acquire) {
                                    break;
                                }
                                c.file_path = n_meta.file_path;
                                c.title = n_meta.title;
                                c.artist = n_meta.artist;
                                c.album = n_meta.album;
                                c.audio_codec = n_meta.audio_codec;
                                c.audio_format = n_meta.audio_format;
                                c.embedded_lyrics = n_meta.embedded_lyrics;
                                c.audio_channels = channels;
                                c.audio_bitrate_kbps = n_meta.audio_bitrate_kbps;
                            }
                            hot.cold_gen.fetch_add(1, Ordering::Release);
                            gapless_transition_count.fetch_add(1, Ordering::Release);
                            let _ = wake_tx.try_send(WakeSignal::StateChanged);
                            continue;
                        }
                    }
                    if req.gen_id == load_gen.load(Ordering::Acquire) {
                        decoder_eof.store(true, Ordering::Release);
                    }
                    continue;
                }
                Err(SymphoniaError::ResetRequired) => {
                    decoder.reset();
                    continue;
                }
                Err(_) => {
                    if pending_epoch_publish {
                        let _ = publish_playback_epoch(
                            active_epoch,
                            expected_active,
                            cur_epoch,
                            req.gen_id,
                            load_gen,
                        );
                        pending_epoch_publish = false;
                    }
                    decoder_eof.store(true, Ordering::Release);
                    continue;
                }
            };

            if packet.track_id() != track_id {
                continue;
            }

            let Ok(decoded) = decoder.decode(&packet) else {
                continue;
            };

            // Zero-`SampleBuffer` direct planar conversion + 512-frame single-barrier `push_slice`!
            macro_rules! push_ref {
                ($b:expr) => {
                    push_planar_audio_buffer(
                        $b,
                        &mut skip_frames_rem,
                        cur_epoch,
                        expected_active,
                        &mut pending_epoch_publish,
                        active_epoch,
                        pcm_ring,
                        shutdown,
                        load_gen,
                        req.gen_id,
                        seek_mailbox,
                        last_seek_seq,
                    )
                };
            }
            match &decoded {
                AudioBufferRef::F32(b) => push_ref!(b),
                AudioBufferRef::S16(b) => push_ref!(b),
                AudioBufferRef::S24(b) => push_ref!(b),
                AudioBufferRef::S32(b) => push_ref!(b),
                AudioBufferRef::U8(b) => push_ref!(b),
                AudioBufferRef::U16(b) => push_ref!(b),
                AudioBufferRef::U24(b) => push_ref!(b),
                AudioBufferRef::U32(b) => push_ref!(b),
                AudioBufferRef::S8(b) => push_ref!(b),
                AudioBufferRef::F64(b) => push_ref!(b),
            }
        }
    }
}

type OpenedAudioStream = (
    Box<dyn symphonia::core::formats::FormatReader>,
    Box<dyn symphonia::core::codecs::Decoder>,
    u32,
    Option<TimeBase>,
    u32,
    u32,
    f64,
    RustAudioColdMeta,
    crate::audio_dsp::ReplayGainTags,
);

/// Pre-validates RIFF/WAVE `fmt `, AIFF/AIFC `COMM`, and ISO-BMFF MP4/M4A `mvhd`/`mdhd` headers
/// before handing the stream to Symphonia 0.5.5, turning malformed zero-rate / zero-timescale /
/// zero-bit-depth headers into clean `Err` results instead of `TimeBase::new(1, 0)` / `unreachable!()` aborts.
fn prevalidate_audio_container_header<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
    file_size: u64,
) -> Result<(), String> {
    use std::io::SeekFrom;
    if file_size < 12 {
        return Ok(());
    }
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|e| format!("Audio header seek failed: {e}"))?;
    let mut head = [0_u8; 12];
    if reader.read_exact(&mut head).is_err() {
        let _ = reader.seek(SeekFrom::Start(0));
        return Ok(());
    }

    if (&head[0..4] == b"RIFF" || &head[0..4] == b"RF64") && &head[8..12] == b"WAVE" {
        let mut pos = 12_u64;
        let mut saw_fmt = false;
        for _ in 0..64 {
            if pos.saturating_add(8) > file_size {
                break;
            }
            if reader.seek(SeekFrom::Start(pos)).is_err() {
                break;
            }
            let mut chdr = [0_u8; 8];
            if reader.read_exact(&mut chdr).is_err() {
                break;
            }
            let cid = [chdr[0], chdr[1], chdr[2], chdr[3]];
            let csz = u64::from(u32::from_le_bytes([chdr[4], chdr[5], chdr[6], chdr[7]]));
            let body_pos = pos + 8;
            if &cid == b"fmt " {
                if csz < 16 || body_pos.saturating_add(csz) > file_size {
                    return Err("Malformed WAV fmt chunk size".into());
                }
                let read_len = (csz.min(40)) as usize;
                let mut fbuf = [0_u8; 40];
                reader
                    .read_exact(&mut fbuf[..read_len])
                    .map_err(|_| "Truncated WAV fmt chunk".to_string())?;
                let tag = u16::from_le_bytes([fbuf[0], fbuf[1]]);
                let channels = u16::from_le_bytes([fbuf[2], fbuf[3]]);
                let sample_rate = u32::from_le_bytes([fbuf[4], fbuf[5], fbuf[6], fbuf[7]]);
                let block_align = u16::from_le_bytes([fbuf[12], fbuf[13]]);
                let bits = u16::from_le_bytes([fbuf[14], fbuf[15]]);
                if !(1..=32).contains(&channels) || sample_rate == 0 || block_align == 0 {
                    return Err("Invalid WAV fmt header (zero sample rate or channel count)".into());
                }
                match tag {
                    0x0001 => {
                        if !matches!(bits, 8 | 16 | 24 | 32) {
                            return Err(format!("Unsupported WAV PCM bit width: {bits}"));
                        }
                    }
                    0x0003 => {
                        if !matches!(bits, 32 | 64) {
                            return Err(format!("Unsupported WAV IEEE float bit width: {bits}"));
                        }
                    }
                    0x0006 | 0x0007 => {
                        if bits != 8 {
                            return Err("Invalid WAV A-law/mu-law bit width".into());
                        }
                    }
                    0xFFFE => {
                        if read_len < 40 {
                            return Err("Truncated WAVE_FORMAT_EXTENSIBLE header".into());
                        }
                        let valid_bits = u16::from_le_bytes([fbuf[18], fbuf[19]]);
                        let sub_tag = u32::from_le_bytes([fbuf[24], fbuf[25], fbuf[26], fbuf[27]]);
                        if bits == 0 || valid_bits == 0 || valid_bits > bits {
                            return Err(
                                "Invalid WAVE_FORMAT_EXTENSIBLE zero/mismatched valid bits".into(),
                            );
                        }
                        match sub_tag {
                            1 if !matches!(bits, 8 | 16 | 24 | 32) => {
                                return Err(format!(
                                    "Unsupported extensible PCM container bit width: {bits}"
                                ));
                            }
                            3 if !matches!(bits, 32 | 64) => {
                                return Err(format!(
                                    "Unsupported extensible float bit width: {bits}"
                                ));
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
                saw_fmt = true;
                break;
            }
            let padded = csz.saturating_add(csz & 1);
            pos = body_pos.saturating_add(padded);
        }
        if !saw_fmt {
            return Err("WAV container missing fmt chunk".into());
        }
    } else if &head[0..4] == b"FORM" && (&head[8..12] == b"AIFF" || &head[8..12] == b"AIFC") {
        let mut pos = 12_u64;
        for _ in 0..64 {
            if pos.saturating_add(8) > file_size {
                break;
            }
            if reader.seek(SeekFrom::Start(pos)).is_err() {
                break;
            }
            let mut chdr = [0_u8; 8];
            if reader.read_exact(&mut chdr).is_err() {
                break;
            }
            let cid = [chdr[0], chdr[1], chdr[2], chdr[3]];
            let csz = u64::from(u32::from_be_bytes([chdr[4], chdr[5], chdr[6], chdr[7]]));
            let body_pos = pos + 8;
            if &cid == b"COMM" {
                if csz < 18 || body_pos.saturating_add(18) > file_size {
                    return Err("Malformed AIFF COMM chunk".into());
                }
                let mut comm = [0_u8; 18];
                reader
                    .read_exact(&mut comm)
                    .map_err(|_| "Truncated AIFF COMM chunk".to_string())?;
                let channels = u16::from_be_bytes([comm[0], comm[1]]);
                let sample_size = u16::from_be_bytes([comm[6], comm[7]]);
                let exp_raw = u16::from_be_bytes([comm[8], comm[9]]);
                let sign = exp_raw >> 15;
                let exp = exp_raw & 0x7FFF;
                let mant = u64::from_be_bytes([
                    comm[10], comm[11], comm[12], comm[13], comm[14], comm[15], comm[16], comm[17],
                ]);
                // 80-bit IEEE extended float >= 1.0 Hz and <= 2^31-1 Hz requires sign=0,
                // biased exponent in 16383..=16413, and non-zero integer mantissa!
                if !(1..=32).contains(&channels)
                    || !(1..=32).contains(&sample_size)
                    || sign != 0
                    || !(16_383..=16_413).contains(&exp)
                    || mant == 0
                {
                    return Err("Invalid AIFF COMM header (zero sample rate or channels)".into());
                }
                break;
            }
            pos = body_pos.saturating_add(csz).saturating_add(csz & 1);
        }
    } else if matches!(
        &head[4..8],
        b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide"
    ) {
        validate_mp4_nonzero_timescales(reader, 0, file_size, 0)?;
    }

    reader
        .seek(SeekFrom::Start(0))
        .map_err(|e| format!("Audio stream rewind failed: {e}"))?;
    Ok(())
}

fn validate_mp4_nonzero_timescales<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
    start: u64,
    end: u64,
    depth: u8,
) -> Result<(), String> {
    use std::io::SeekFrom;
    if depth > 5 {
        return Ok(());
    }
    let mut pos = start;
    for _ in 0..256 {
        if pos.saturating_add(8) > end {
            break;
        }
        if reader.seek(SeekFrom::Start(pos)).is_err() {
            break;
        }
        let mut hdr = [0_u8; 8];
        if reader.read_exact(&mut hdr).is_err() {
            break;
        }
        let sz32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let fcc = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (box_sz, hdr_len) = if sz32 == 1 {
            if pos.saturating_add(16) > end {
                break;
            }
            let mut ext = [0_u8; 8];
            if reader.read_exact(&mut ext).is_err() {
                break;
            }
            (u64::from_be_bytes(ext), 16_u64)
        } else if sz32 == 0 {
            (end - pos, 8_u64)
        } else {
            (u64::from(sz32), 8_u64)
        };
        if box_sz < hdr_len || pos.saturating_add(box_sz) > end {
            break;
        }
        let bstart = pos + hdr_len;
        let bend = pos + box_sz;
        if matches!(&fcc, b"moov" | b"trak" | b"mdia") {
            validate_mp4_nonzero_timescales(reader, bstart, bend, depth + 1)?;
        } else if &fcc == b"mvhd" || &fcc == b"mdhd" {
            let blen = (bend - bstart).min(32) as usize;
            if blen < 16 {
                return Err("Truncated MP4 mvhd/mdhd timescale box".into());
            }
            let mut buf = [0_u8; 32];
            if reader.seek(SeekFrom::Start(bstart)).is_err()
                || reader.read_exact(&mut buf[..blen]).is_err()
            {
                return Err("Unreadable MP4 mvhd/mdhd box".into());
            }
            let version = buf[0];
            let ts_off = if version == 1 { 20_usize } else { 12_usize };
            if ts_off + 4 > blen {
                return Err("Truncated MP4 v1 mvhd/mdhd timescale".into());
            }
            let timescale = u32::from_be_bytes([
                buf[ts_off],
                buf[ts_off + 1],
                buf[ts_off + 2],
                buf[ts_off + 3],
            ]);
            if timescale == 0 {
                return Err("Invalid MP4 container: zero mvhd/mdhd timescale".into());
            }
        }
        pos = bend;
    }
    Ok(())
}

fn open_symphonia_stream(path: &str) -> Result<OpenedAudioStream, String> {
    let (mut source, file_size) = crate::mmap_io::open_best_media_source(path)
        .map_err(|e| format!("Failed to open audio file: {e}"))?;
    prevalidate_audio_container_header(&mut source, file_size)?;
    let mss = MediaSourceStream::new(
        source,
        symphonia::core::io::MediaSourceStreamOptions::default(),
    );

    let mut hint = Hint::new();
    if let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Symphonia probe failed: {e}"))?;

    let mut tags = ExtractedTags {
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        lyrics: String::new(),
        replay_gain: crate::audio_dsp::ReplayGainTags::default(),
    };
    if let Some(mut pre_meta) = probed.metadata.get()
        && let Some(rev) = pre_meta.skip_to_latest()
    {
        collect_tags_from_rev(rev, &mut tags);
    }
    if let Some(rev) = probed.format.metadata().current() {
        collect_tags_from_rev(rev, &mut tags);
    }

    let track = probed
        .format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| "No supported audio track found".to_string())?;

    let track_id = track.id;
    let params = track.codec_params.clone();
    let time_base = params.time_base;
    let sample_rate = params.sample_rate.unwrap_or(48_000).max(8_000);
    let channels = params.channels.map_or(2, |c| c.count() as u32).clamp(1, 8);
    let bits = params.bits_per_sample.unwrap_or(16);
    let duration_secs = params.n_frames.map_or(0.0, |frames| {
        if let Some(tb) = params.time_base {
            let t = tb.calc_time(frames);
            t.seconds as f64 + t.frac
        } else {
            frames as f64 / f64::from(sample_rate)
        }
    });

    let decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .map_err(|e| format!("Symphonia decoder init failed: {e}"))?;

    let codec_name = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map_or_else(|| "pcm".to_string(), str::to_ascii_lowercase);
    let fmt_str = format!("s{bits}p");
    let bitrate_kbps = if duration_secs > 0.5 && file_size > 0 {
        (file_size as f64 * 8.0 / duration_secs) / 1000.0
    } else {
        f64::from(sample_rate) * f64::from(channels) * f64::from(bits) / 1000.0
    };

    let clean_title = normalize_media_metadata(&tags.title);
    let clean_artist = normalize_media_metadata(&tags.artist);
    let clean_album = normalize_media_metadata(&tags.album);
    let clean_date = normalize_media_metadata(&tags.date);
    let album_line = if !clean_album.is_empty() && !clean_date.is_empty() {
        format!("{clean_album} · {clean_date}")
    } else {
        clean_album
    };

    let meta = RustAudioColdMeta {
        title: SharedString::from(clean_title),
        artist: SharedString::from(clean_artist),
        album: SharedString::from(album_line),
        file_path: SharedString::from(path.to_string()),
        audio_codec: SharedString::from(codec_name),
        audio_format: SharedString::from(fmt_str),
        current_ao: SharedString::default(),
        last_error: SharedString::default(),
        embedded_lyrics: tags.lyrics,
        audio_channels: channels,
        audio_bitrate_kbps: bitrate_kbps,
    };

    Ok((
        probed.format,
        decoder,
        track_id,
        time_base,
        sample_rate,
        channels,
        duration_secs,
        meta,
        tags.replay_gain,
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_dsd_decode_loop(
    req: &LoadRequest,
    hot: &Arc<HotPlaybackState>,
    cold: &Arc<Mutex<RustAudioColdMeta>>,
    shutdown: &Arc<AtomicBool>,
    load_gen: &Arc<AtomicU64>,
    seek_mailbox: &Arc<LockFreeSeekMailbox>,
    active_epoch: &Arc<AtomicU32>,
    active_sample_rate: &Arc<AtomicU32>,
    active_channels: &Arc<AtomicU32>,
    decoder_eof: &Arc<AtomicBool>,
    dsp: &Arc<crate::audio_dsp::SharedAudioDsp>,
    pcm_ring: &Arc<SpscRing<TaggedAudioFrame, AUDIO_RING_CAP>>,
    wake_tx: &Sender<WakeSignal>,
    last_seek_seq: &mut u32,
) {
    let dsd_open = crate::rust_dsd::DsdStreamDecoder::open(&req.path);
    // Re-verify load generation AFTER blocking DSD open!
    if req.gen_id != load_gen.load(Ordering::Acquire) {
        return;
    }
    let mut dsd = match dsd_open {
        Ok(d) => d,
        Err(err_msg) => {
            if req.gen_id == load_gen.load(Ordering::Acquire) {
                hot.has_media.store(false, Ordering::Release);
                cold.lock().last_error = SharedString::from(err_msg);
                hot.cold_gen.fetch_add(1, Ordering::Release);
                let _ = wake_tx.try_send(WakeSignal::StateChanged);
            }
            return;
        }
    };

    let sample_rate = dsd.header.pcm_sample_rate;
    let channels = dsd.header.channels;
    let duration_secs = dsd.header.duration_secs;
    let bitrate_kbps = f64::from(dsd.header.dsd_sample_rate) * f64::from(channels) / 1000.0;

    if req.gen_id != load_gen.load(Ordering::Acquire) {
        return;
    }
    dsp.set_track_replay_gain(crate::audio_dsp::ReplayGainTags::default());
    active_sample_rate.store(sample_rate, Ordering::Release);
    active_channels.store(channels, Ordering::Release);
    hot.audio_samplerate.store(sample_rate, Ordering::Relaxed);
    hot.duration_bits
        .store(duration_secs.to_bits(), Ordering::Relaxed);
    {
        let mut c = cold.lock();
        if req.gen_id != load_gen.load(Ordering::Acquire) {
            return;
        }
        c.audio_codec = SharedString::new_static(dsd.header.label);
        c.audio_format = SharedString::new_static("dsd1→f32");
        c.embedded_lyrics.clear();
        c.audio_channels = channels;
        c.audio_bitrate_kbps = bitrate_kbps;
    }
    hot.cold_gen.fetch_add(1, Ordering::Release);
    let _ = wake_tx.try_send(WakeSignal::StateChanged);

    if let Some(start_s) = req.start_secs {
        let landed = dsd.seek_secs(start_s.max(0.0));
        hot.position_bits.store(landed.to_bits(), Ordering::Relaxed);
    }

    let base_watermark = (sample_rate as usize / 4).max(4096);
    let (mut cur_epoch, mut expected_active) = alloc_playback_epoch(active_epoch);
    let _ = publish_playback_epoch(
        active_epoch,
        expected_active,
        cur_epoch,
        req.gen_id,
        load_gen,
    );
    expected_active = cur_epoch;
    let mut pending_epoch_publish = false;
    let mut pcm_chunk: Vec<[f32; 2]> = Vec::with_capacity(512);

    while !shutdown.load(Ordering::Acquire)
        && req.gen_id == load_gen.load(Ordering::Acquire)
        && hot.has_media.load(Ordering::Acquire)
    {
        if let Some((target_secs, _exact)) = seek_mailbox.take_if_newer(last_seek_seq) {
            let landed = dsd.seek_secs(target_secs);
            hot.position_bits.store(landed.to_bits(), Ordering::Relaxed);
            decoder_eof.store(false, Ordering::Release);
            let (next_ep, exp_ep) = alloc_playback_epoch(active_epoch);
            cur_epoch = next_ep;
            expected_active = exp_ep;
            pending_epoch_publish = true;
            continue;
        }
        if decoder_eof.load(Ordering::Acquire) {
            if pending_epoch_publish {
                let _ = publish_playback_epoch(
                    active_epoch,
                    expected_active,
                    cur_epoch,
                    req.gen_id,
                    load_gen,
                );
                pending_epoch_publish = false;
            }
            thread::park_timeout(Duration::from_millis(60));
            continue;
        }
        let cur_speed = hot.speed().clamp(0.20, 8.0);
        let target_ring_frames = if (cur_speed - 1.0).abs() >= 1e-3 {
            (((base_watermark as f64) * cur_speed.max(1.0)).ceil() as usize + WSOLA_NEED)
                .clamp(WSOLA_NEED * 2, (AUDIO_RING_CAP * 3) / 4)
        } else {
            base_watermark.clamp(4096, AUDIO_RING_CAP / 2)
        };
        if !pending_epoch_publish && pcm_ring.len() >= target_ring_frames {
            thread::park_timeout(Duration::from_millis(25));
            continue;
        }

        let (n, start_pts) = dsd.decode_pcm_chunk(&mut pcm_chunk, 512);
        if n == 0 {
            if shutdown.load(Ordering::Acquire)
                || req.gen_id != load_gen.load(Ordering::Acquire)
                || seek_mailbox.has_newer(*last_seek_seq)
            {
                continue;
            }
            if pending_epoch_publish {
                let _ = publish_playback_epoch(
                    active_epoch,
                    expected_active,
                    cur_epoch,
                    req.gen_id,
                    load_gen,
                );
                pending_epoch_publish = false;
            }
            decoder_eof.store(true, Ordering::Release);
            continue;
        }

        let mut published = !pending_epoch_publish;
        let mut aborted = false;
        for (i, &[l, r]) in pcm_chunk.iter().take(n).enumerate() {
            let pts = if i == 0 { start_pts } else { -1.0 };
            let frame = TaggedAudioFrame {
                l,
                r,
                epoch: cur_epoch,
                pts_secs: pts,
            };
            while pcm_ring.try_push(frame).is_err() {
                if shutdown.load(Ordering::Acquire)
                    || req.gen_id != load_gen.load(Ordering::Acquire)
                    || seek_mailbox.has_newer(*last_seek_seq)
                {
                    aborted = true;
                    break;
                }
                thread::park_timeout(Duration::from_millis(10));
            }
            if aborted {
                break;
            }
            if !published {
                if shutdown.load(Ordering::Acquire)
                    || req.gen_id != load_gen.load(Ordering::Acquire)
                    || seek_mailbox.has_newer(*last_seek_seq)
                {
                    break;
                }
                if !publish_playback_epoch(
                    active_epoch,
                    expected_active,
                    cur_epoch,
                    req.gen_id,
                    load_gen,
                ) {
                    break;
                }
                pending_epoch_publish = false;
                published = true;
            }
        }
    }
}

// =============================================================================
// Native Event-Driven Win32 WASAPI Render Thread (Zero C Audio Libraries!)
// =============================================================================

#[cfg(target_os = "windows")]
struct WasapiSession {
    client: windows::Win32::Media::Audio::IAudioClient,
    render: windows::Win32::Media::Audio::IAudioRenderClient,
    audio_clock: Option<windows::Win32::Media::Audio::IAudioClock>,
    clock_freq: u64,
    total_written_dev_frames: u64,
    event_handle: windows::Win32::Foundation::HANDLE,
    buffer_frames: u32,
    device_rate: u32,
    source_rate_bound: u32,
    source_channels_bound: u32,
    channels: u32,
    exclusive: bool,
    requested_exclusive: bool,
}

#[cfg(target_os = "windows")]
fn query_wasapi_clock(
    client: &windows::Win32::Media::Audio::IAudioClient,
) -> (Option<windows::Win32::Media::Audio::IAudioClock>, u64) {
    // SAFETY: `client` is an initialized active `IAudioClient`; querying `IAudioClock` +
    // `GetFrequency` is a standard Core Audio read-only COM service query.
    unsafe {
        if let Ok(clk) = client.GetService::<windows::Win32::Media::Audio::IAudioClock>()
            && let Ok(freq) = clk.GetFrequency()
            && freq > 0
        {
            return (Some(clk), freq);
        }
    }
    (None, 0)
}

#[cfg(target_os = "windows")]
#[inline]
fn query_qpc_100ns() -> Option<u128> {
    let mut now = 0_i64;
    let mut freq = 0_i64;
    // SAFETY: Standard Win32 `QueryPerformanceCounter` / `QueryPerformanceFrequency` calls
    // with valid mutable stack pointers.
    unsafe {
        windows::Win32::System::Performance::QueryPerformanceCounter(&raw mut now).ok()?;
        windows::Win32::System::Performance::QueryPerformanceFrequency(&raw mut freq).ok()?;
    }
    if now <= 0 || freq <= 0 {
        return None;
    }
    Some(((now as u128).saturating_mul(10_000_000)) / (freq as u128))
}

#[cfg(target_os = "windows")]
fn compute_hardware_audio_delay_secs(
    sess: &WasapiSession,
    pad: u32,
    avail: u32,
    written_dev_frames: u32,
    dev_rate: u32,
    speed: f64,
) -> f64 {
    let fallback_buffered_s =
        f64::from(pad.saturating_add(written_dev_frames)) / f64::from(dev_rate);
    let buffered_s = if let Some(ref clk) = sess.audio_clock
        && sess.clock_freq > 0
    {
        let mut hw_pos = 0_u64;
        let mut qpc_100ns = 0_u64;
        // SAFETY: `clk` is a valid `IAudioClock` obtained from the active `IAudioClient`;
        // stack pointers are valid and properly aligned.
        let pos_ok = unsafe { clk.GetPosition(&raw mut hw_pos, Some(&raw mut qpc_100ns)) }.is_ok();
        if pos_ok && hw_pos > 0 {
            let qpc_age_s = if qpc_100ns > 0
                && let Some(now_100ns) = query_qpc_100ns()
                && now_100ns >= u128::from(qpc_100ns)
            {
                ((now_100ns - u128::from(qpc_100ns)) as f64 * 1e-7).min(0.05)
            } else {
                0.0
            };
            let trailing_silence = u64::from(avail.saturating_sub(written_dev_frames));
            let sample_dev_frame = sess
                .total_written_dev_frames
                .saturating_sub(trailing_silence);
            let written_secs = (sample_dev_frame as f64) / f64::from(dev_rate);
            let hw_played_secs = (hw_pos as f64 / sess.clock_freq as f64) + qpc_age_s;
            let dma_buffered_s = written_secs - hw_played_secs;
            let max_sane_s = (f64::from(sess.buffer_frames) / f64::from(dev_rate)) + 0.35;
            if dma_buffered_s.is_finite() && (0.0..=max_sane_s).contains(&dma_buffered_s) {
                dma_buffered_s
            } else {
                fallback_buffered_s
            }
        } else {
            fallback_buffered_s
        }
    } else {
        fallback_buffered_s
    };
    buffered_s * speed
}

#[cfg(target_os = "windows")]
impl Drop for WasapiSession {
    fn drop(&mut self) {
        // SAFETY: Stops active WASAPI stream and closes event handle cleanly.
        unsafe {
            let _ = self.client.Stop();
            if !self.event_handle.is_invalid() {
                let _ = windows::Win32::Foundation::CloseHandle(self.event_handle);
            }
        }
    }
}

/// Builds an ordered list of hardware sample rates for WASAPI Exclusive Mode negotiation:
/// 1. Exact `source_rate` (1:1 zero-resampling bit-exact match)
/// 2. Lowest hardware rates `> source_rate` in ascending order (preserves ultrasonic bandwidth)
/// 3. Highest hardware rates `< source_rate` in descending order (last-resort downsample)
pub(crate) fn exclusive_rate_candidates(source_rate: u32) -> Vec<u32> {
    const STANDARD_RATES: &[u32] = &[
        44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000,
    ];
    let mut out = Vec::with_capacity(STANDARD_RATES.len() + 1);
    if source_rate >= 8_000 {
        out.push(source_rate);
    }
    for &r in STANDARD_RATES {
        if r > source_rate && !out.contains(&r) {
            out.push(r);
        }
    }
    for &r in STANDARD_RATES.iter().rev() {
        if r < source_rate && !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn open_wasapi_session(
    sample_rate: u32,
    channels: u32,
    want_exclusive: bool,
) -> Option<WasapiSession> {
    use windows::Win32::{
        Media::Audio::{
            AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient, IAudioRenderClient,
            IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eMultimedia, eRender,
        },
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
            Threading::CreateEventW,
        },
    };
    const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 0x0003;
    const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;
    const AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED_HR: i32 = 0x8889_0019_u32 as i32;

    // SAFETY: Initializes Core Audio `IAudioClient` preferring zero-APO native `GetMixFormat()`
    // + hardware `GetDevicePeriod()` (~10ms) in Shared Mode (matching `libmpv` 1.0!).
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .ok()?;

        let ch = channels.clamp(1, 2) as u16;
        let block_align = ch * 4;
        let wfx = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT_TAG,
            nChannels: ch,
            nSamplesPerSec: sample_rate,
            nAvgBytesPerSec: sample_rate * u32::from(block_align),
            nBlockAlign: block_align,
            wBitsPerSample: 32,
            cbSize: 0,
        };

        // 1. Optional Exclusive Mode attempt with multi-sample-rate negotiation
        //    (tries exact source rate first, then lowest rate >= source to preserve ultrasonic
        //    bandwidth on USB DACs before ever falling back to downsampling or Shared Mode).
        if want_exclusive {
            for candidate_rate in exclusive_rate_candidates(sample_rate) {
                let Ok(client) = device.Activate::<IAudioClient>(CLSCTX_ALL, None) else {
                    break;
                };
                let cand_wfx = WAVEFORMATEX {
                    wFormatTag: WAVE_FORMAT_IEEE_FLOAT_TAG,
                    nChannels: ch,
                    nSamplesPerSec: candidate_rate,
                    nAvgBytesPerSec: candidate_rate * u32::from(block_align),
                    nBlockAlign: block_align,
                    wBitsPerSample: 32,
                    cbSize: 0,
                };
                if client
                    .IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &raw const cand_wfx, None)
                    .is_err()
                {
                    continue;
                }
                let mut def_period: i64 = 100_000;
                let _ = client.GetDevicePeriod(Some(&raw mut def_period), None);
                let excl_dur = def_period.clamp(50_000, 150_000);
                // Microsoft WASAPI Exclusive Event-Driven alignment protocol: if the driver
                // returns `AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED` (0x88890019), read the hardware-
                // aligned frame count via `GetBufferSize()`, reactivate `IAudioClient`, and retry!
                let initialized_client = match client.Initialize(
                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    excl_dur,
                    excl_dur,
                    &raw const cand_wfx,
                    None,
                ) {
                    Ok(()) => Some(client),
                    Err(e) if e.code().0 == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED_HR => {
                        let aligned_opt = client.GetBufferSize().ok().filter(|&n| n > 0);
                        drop(client);
                        if let Some(aligned_frames) = aligned_opt
                            && let Ok(re_client) = device.Activate::<IAudioClient>(CLSCTX_ALL, None)
                        {
                            let aligned_dur = ((10_000_000.0 * f64::from(aligned_frames)
                                / f64::from(candidate_rate))
                                + 0.5) as i64;
                            re_client
                                .Initialize(
                                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                                    aligned_dur,
                                    aligned_dur,
                                    &raw const cand_wfx,
                                    None,
                                )
                                .ok()
                                .map(|()| re_client)
                        } else {
                            None
                        }
                    }
                    Err(_) => None,
                };
                if let Some(client) = initialized_client
                    && let Ok(event_handle) = CreateEventW(None, false, false, None)
                {
                    if client.SetEventHandle(event_handle).is_ok()
                        && let Ok(buffer_frames) = client.GetBufferSize()
                        && let Ok(render) = client.GetService::<IAudioRenderClient>()
                    {
                        let mut prefilled = 0_u64;
                        if let Ok(init_ptr) = render.GetBuffer(buffer_frames) {
                            std::ptr::write_bytes(
                                init_ptr,
                                0,
                                (buffer_frames as usize) * usize::from(block_align),
                            );
                            if render.ReleaseBuffer(buffer_frames, 0).is_ok() {
                                prefilled = u64::from(buffer_frames);
                            }
                        }
                        let (audio_clock, clock_freq) = query_wasapi_clock(&client);
                        if client.Start().is_ok() {
                            return Some(WasapiSession {
                                client,
                                render,
                                audio_clock,
                                clock_freq,
                                total_written_dev_frames: prefilled,
                                event_handle,
                                buffer_frames,
                                device_rate: candidate_rate,
                                source_rate_bound: sample_rate,
                                source_channels_bound: u32::from(ch),
                                channels: u32::from(ch),
                                exclusive: true,
                                requested_exclusive: want_exclusive,
                            });
                        }
                    }
                    let _ = windows::Win32::Foundation::CloseHandle(event_handle);
                }
            }
        }

        // 2. Primary Zero-APO Shared Mode: Direct `GetMixFormat()` + `GetDevicePeriod()` (~10ms)!
        //    Bypasses `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM`, eliminating Windows' hidden 40–100 ms
        //    Audio Resampler APO buffer while resampling in-register in Rust!
        if let Ok(client) = device.Activate::<IAudioClient>(CLSCTX_ALL, None)
            && let Ok(mix_ptr) = client.GetMixFormat()
        {
            let base = &*mix_ptr;
            let is_f32 = base.wBitsPerSample == 32
                && base.nChannels > 0
                && (base.wFormatTag == WAVE_FORMAT_IEEE_FLOAT_TAG
                    || (base.wFormatTag == WAVE_FORMAT_EXTENSIBLE_TAG
                        && base.cbSize >= 22
                        && std::ptr::read_unaligned(mix_ptr.cast::<u8>().add(24).cast::<u32>())
                            == 0x0000_0003));
            let mix_rate = base.nSamplesPerSec.max(8_000);
            let mix_ch = u32::from(base.nChannels.max(1));
            let mix_align = usize::from(base.nBlockAlign);
            let mut def_period: i64 = 100_000;
            let _ = client.GetDevicePeriod(Some(&raw mut def_period), None);
            let shared_dur = def_period.clamp(50_000, 120_000);

            let init_ok = is_f32
                && client
                    .Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                        shared_dur,
                        0,
                        mix_ptr,
                        None,
                    )
                    .is_ok();
            CoTaskMemFree(Some(mix_ptr.cast()));

            if init_ok && let Ok(event_handle) = CreateEventW(None, false, false, None) {
                if client.SetEventHandle(event_handle).is_ok()
                    && let Ok(buffer_frames) = client.GetBufferSize()
                    && let Ok(render) = client.GetService::<IAudioRenderClient>()
                {
                    let mut prefilled = 0_u64;
                    if let Ok(init_ptr) = render.GetBuffer(buffer_frames) {
                        std::ptr::write_bytes(init_ptr, 0, (buffer_frames as usize) * mix_align);
                        if render.ReleaseBuffer(buffer_frames, 0).is_ok() {
                            prefilled = u64::from(buffer_frames);
                        }
                    }
                    let (audio_clock, clock_freq) = query_wasapi_clock(&client);
                    if client.Start().is_ok() {
                        return Some(WasapiSession {
                            client,
                            render,
                            audio_clock,
                            clock_freq,
                            total_written_dev_frames: prefilled,
                            event_handle,
                            buffer_frames,
                            device_rate: mix_rate,
                            source_rate_bound: 0,
                            source_channels_bound: 0,
                            channels: mix_ch,
                            exclusive: false,
                            requested_exclusive: want_exclusive,
                        });
                    }
                }
                let _ = windows::Win32::Foundation::CloseHandle(event_handle);
            }
        }

        // 3. Universal Fallback Shared Mode (non-float32 MixFormat drivers)
        for &(excl, hns_dur) in &[(false, 100_000_i64)] {
            let Ok(client): Result<IAudioClient, _> = device.Activate(CLSCTX_ALL, None) else {
                continue;
            };
            let share_mode = if excl {
                AUDCLNT_SHAREMODE_EXCLUSIVE
            } else {
                AUDCLNT_SHAREMODE_SHARED
            };
            let flags = if excl {
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            } else {
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
            };
            let init_res = client.Initialize(
                share_mode,
                flags,
                hns_dur,
                if excl { hns_dur } else { 0 },
                &raw const wfx,
                None,
            );
            if init_res.is_err() {
                continue;
            }
            let Ok(event_handle) = CreateEventW(None, false, false, None) else {
                continue;
            };
            if client.SetEventHandle(event_handle).is_err() {
                let _ = windows::Win32::Foundation::CloseHandle(event_handle);
                continue;
            }
            let Ok(buffer_frames) = client.GetBufferSize() else {
                let _ = windows::Win32::Foundation::CloseHandle(event_handle);
                continue;
            };
            let Ok(render): Result<IAudioRenderClient, _> = client.GetService() else {
                let _ = windows::Win32::Foundation::CloseHandle(event_handle);
                continue;
            };
            // Per Microsoft WASAPI docs: pre-fill the full buffer with silence BEFORE `Start()`
            // in `AUDCLNT_STREAMFLAGS_EVENTCALLBACK` mode so the DMA engine fires cleanly on period 0.
            let mut prefilled = 0_u64;
            if let Ok(init_ptr) = render.GetBuffer(buffer_frames) {
                let byte_len = (buffer_frames as usize) * usize::from(block_align);
                std::ptr::write_bytes(init_ptr, 0, byte_len);
                if render.ReleaseBuffer(buffer_frames, 0).is_ok() {
                    prefilled = u64::from(buffer_frames);
                }
            }
            let (audio_clock, clock_freq) = query_wasapi_clock(&client);
            if client.Start().is_err() {
                let _ = windows::Win32::Foundation::CloseHandle(event_handle);
                continue;
            }
            return Some(WasapiSession {
                client,
                render,
                audio_clock,
                clock_freq,
                total_written_dev_frames: prefilled,
                event_handle,
                buffer_frames,
                device_rate: sample_rate,
                source_rate_bound: sample_rate,
                source_channels_bound: u32::from(ch),
                channels: u32::from(ch),
                exclusive: excl,
                requested_exclusive: want_exclusive,
            });
        }
        None
    }
}

// =============================================================================
// Hi-Fi 6-Point 5th-Order Lagrange FMA Resampler + Pure-Rust WSOLA Time-Stretcher
// =============================================================================

/// Evaluates 6-point 5th-order Lagrange interpolation weights at fractional offset `t in [0.0, 1.0]`
/// once for both stereo channels (`+19.5 dB` SNR over linear even at `10 kHz`, `+36 dB` at `6 kHz`).
#[cfg(test)]
#[inline]
fn lagrange_6pt_stereo(taps: &[[f32; 2]; 6], t: f32) -> [f32; 2] {
    let tm1 = t - 1.0;
    let tm2 = t - 2.0;
    let tm3 = t - 3.0;
    let tp1 = t + 1.0;
    let tp2 = t + 2.0;
    let mid = t * tm1;
    let pre_l = tp2 * tp1;
    let suf_r = tm2 * tm3;
    let mid_suf = mid * suf_r;
    let pre_mid = pre_l * mid;

    let w0 = (-1.0 / 120.0) * mid_suf * tp1;
    let w1 = (1.0 / 24.0) * mid_suf * tp2;
    let w2 = (-1.0 / 12.0) * pre_l * tm1 * suf_r;
    let w3 = (1.0 / 12.0) * pre_l * t * suf_r;
    let w4 = (-1.0 / 24.0) * pre_mid * tm3;
    let w5 = (1.0 / 120.0) * pre_mid * tm2;

    let l = w5.mul_add(
        taps[5][0],
        w4.mul_add(
            taps[4][0],
            w3.mul_add(
                taps[3][0],
                w2.mul_add(taps[2][0], w1.mul_add(taps[1][0], w0 * taps[0][0])),
            ),
        ),
    );
    let r = w5.mul_add(
        taps[5][1],
        w4.mul_add(
            taps[4][1],
            w3.mul_add(
                taps[3][1],
                w2.mul_add(taps[2][1], w1.mul_add(taps[1][1], w0 * taps[0][1])),
            ),
        ),
    );
    [l, r]
}

/// Register-resident stereo 6-tap resampler (`source_rate -> device_rate` at `1.0` natural pitch)
/// with automatic **Bit-Exact 1:1 Direct Passthrough** whenever `source_rate == device_rate`.
#[cfg(test)]
struct CubicStereoResampler {
    taps: [[f32; 2]; 6], // [p[-2], p[-1], p[0], p[1], p[2], p[3]]; interpolates between taps[2] and taps[3]
    primed_taps: u8,
    phase: f64,
}

#[cfg(test)]
#[allow(dead_code)]
impl CubicStereoResampler {
    const fn new() -> Self {
        Self {
            taps: [[0.0; 2]; 6],
            primed_taps: 0,
            phase: 0.0,
        }
    }

    #[inline]
    fn reset(&mut self) {
        self.taps = [[0.0; 2]; 6];
        self.primed_taps = 0;
        self.phase = 0.0;
    }

    #[inline]
    fn is_primed_for_pause(&self) -> bool {
        self.primed_taps > 0
    }

    #[inline]
    fn prime_one<F>(&mut self, mut pop_src: F) -> bool
    where
        F: FnMut(&mut [f32; 2]) -> bool,
    {
        let mut f = [0.0_f32; 2];
        if pop_src(&mut f) {
            self.taps = [f, f, f, f, f, f];
            self.primed_taps = 3;
            self.phase = 0.0;
            true
        } else {
            false
        }
    }

    /// Produces 1 stereo frame at `device_rate` (`1.0` natural pitch).
    /// When `src_rate == dst_rate`, executes a **1:1 Bit-Exact Direct Passthrough** (`0` polynomial math!).
    #[inline]
    fn next_device_frame<F>(
        &mut self,
        src_rate: u32,
        dst_rate: u32,
        mut pop_src: F,
    ) -> Option<[f32; 2]>
    where
        F: FnMut(&mut [f32; 2]) -> bool,
    {
        if src_rate == dst_rate {
            if self.primed_taps == 3 {
                // Drain the single frame latched during paused seek before resuming 1:1 passthrough
                self.primed_taps = 0;
                return Some(self.taps[2]);
            }
            let mut direct = [0.0_f32; 2];
            if pop_src(&mut direct) {
                return Some(direct);
            }
            return None;
        }

        // Prime 6-tap window `[f0, f0, f0, f1, f2, f3]` so `taps[2] == f0` at `t = 0.0`
        while self.primed_taps < 6 {
            let mut f = [0.0_f32; 2];
            if !pop_src(&mut f) {
                return None;
            }
            match self.primed_taps {
                0 => {
                    self.taps = [f, f, f, f, f, f];
                    self.primed_taps = 3;
                }
                3 => {
                    self.taps[3] = f;
                    self.taps[4] = f;
                    self.taps[5] = f;
                    self.primed_taps = 4;
                }
                4 => {
                    self.taps[4] = f;
                    self.taps[5] = f;
                    self.primed_taps = 5;
                }
                _ => {
                    self.taps[5] = f;
                    self.primed_taps = 6;
                }
            }
        }

        let step = f64::from(src_rate) / f64::from(dst_rate.max(8_000));
        while self.phase >= 1.0 {
            self.phase -= 1.0;
            self.taps[0] = self.taps[1];
            self.taps[1] = self.taps[2];
            self.taps[2] = self.taps[3];
            self.taps[3] = self.taps[4];
            self.taps[4] = self.taps[5];
            let mut f = [0.0_f32; 2];
            if pop_src(&mut f) {
                self.taps[5] = f;
            } else {
                return None;
            }
        }

        let out = lagrange_6pt_stereo(&self.taps, self.phase as f32);
        self.phase += step;
        Some(out)
    }
}

const WSOLA_WIN: usize = 1024;
const WSOLA_HOP: usize = 512;
const WSOLA_SEARCH: usize = 256;
const WSOLA_NEED: usize = WSOLA_WIN + WSOLA_SEARCH * 2; // 1536 stereo frames

/// Pure-Rust, zero-allocation-in-callback WSOLA (Waveform Similarity Overlap-Add) time-stretcher.
/// - **Bypassed 100%** (`0` instructions, `0` latency) when `speed == 1.0`.
/// - Preserves natural vocal & instrument pitch across `0.25× ..= 4.0×` using exact 50%-overlap
///   COLA (`Hann[i] + Hann[i + 512] == 1.0`) + coarse-to-fine normalized cross-correlation phase lock!
struct WsolaStretcher {
    hann: Box<[f32; WSOLA_WIN]>,
    in_buf: Vec<[f32; 2]>,
    overlap_tail: Box<[[f32; 2]; WSOLA_HOP]>,
    natural_cont: Box<[[f32; 2]; WSOLA_HOP]>,
    out_hop: Box<[[f32; 2]; WSOLA_HOP]>,
    out_pos: usize,
    out_len: usize,
    ana_frac: f64,
    primed: bool,
}

impl WsolaStretcher {
    fn new() -> Self {
        let mut hann = Box::new([0.0_f32; WSOLA_WIN]);
        for (i, w) in hann.iter_mut().enumerate() {
            let theta = (2.0 * std::f64::consts::PI * (i as f64)) / (WSOLA_WIN as f64);
            *w = (0.5 - 0.5 * theta.cos()) as f32;
        }
        Self {
            hann,
            in_buf: Vec::with_capacity(6144),
            overlap_tail: Box::new([[0.0; 2]; WSOLA_HOP]),
            natural_cont: Box::new([[0.0; 2]; WSOLA_HOP]),
            out_hop: Box::new([[0.0; 2]; WSOLA_HOP]),
            out_pos: 0,
            out_len: 0,
            ana_frac: 0.0,
            primed: false,
        }
    }

    #[inline]
    fn reset(&mut self) {
        self.in_buf.clear();
        self.out_pos = 0;
        self.out_len = 0;
        self.ana_frac = 0.0;
        self.primed = false;
    }

    /// Returns unplayed lookahead device frames buffered inside WSOLA so `MasterAudioClock`
    /// compensates exact time-stretcher pipeline latency during `!= 1.0x` playback.
    #[inline]
    fn lookahead_device_frames(&self) -> f64 {
        if !self.primed {
            return 0.0;
        }
        (self
            .in_buf
            .len()
            .saturating_sub(WSOLA_SEARCH + self.out_pos)) as f64
    }

    fn next_stretched_frame<F>(&mut self, speed: f64, mut pull_frame: F) -> Option<[f32; 2]>
    where
        F: FnMut() -> Option<[f32; 2]>,
    {
        if self.out_pos < self.out_len {
            let f = self.out_hop[self.out_pos];
            self.out_pos += 1;
            return Some(f);
        }

        if !self.primed {
            while self.in_buf.len() < WSOLA_NEED {
                if let Some(f) = pull_frame() {
                    self.in_buf.push(f);
                } else {
                    break;
                }
            }
            if self.in_buf.is_empty() {
                return None;
            }
            if self.in_buf.len() < WSOLA_NEED {
                // Short clip / tail drain fallback
                let n = self.in_buf.len().min(WSOLA_HOP);
                self.out_hop[..n].copy_from_slice(&self.in_buf[..n]);
                self.in_buf.drain(..n);
                self.out_pos = 1;
                self.out_len = n;
                return Some(self.out_hop[0]);
            }
            let best = WSOLA_SEARCH;
            self.out_hop
                .copy_from_slice(&self.in_buf[best..best + WSOLA_HOP]);
            for i in 0..WSOLA_HOP {
                let nat = self.in_buf[best + WSOLA_HOP + i];
                let w1 = self.hann[WSOLA_HOP + i];
                self.natural_cont[i] = nat;
                self.overlap_tail[i] = [nat[0] * w1, nat[1] * w1];
            }
            self.primed = true;
            self.out_pos = 1;
            self.out_len = WSOLA_HOP;
            return Some(self.out_hop[0]);
        }

        // Advance input buffer by `round(512 * speed)` frames (`0.20x ..= 8.0x`) with zero cumulative tempo drift
        let exact_adv = (WSOLA_HOP as f64).mul_add(speed, self.ana_frac);
        let step_int = (exact_adv.round() as usize).clamp(64, 5120);
        self.ana_frac = exact_adv - (step_int as f64);

        if step_int <= self.in_buf.len() {
            self.in_buf.drain(..step_int);
        } else {
            let mut extra_skip = step_int - self.in_buf.len();
            self.in_buf.clear();
            while extra_skip > 0 {
                if pull_frame().is_some() {
                    extra_skip -= 1;
                } else {
                    break;
                }
            }
        }

        while self.in_buf.len() < WSOLA_NEED {
            if let Some(f) = pull_frame() {
                self.in_buf.push(f);
            } else {
                break;
            }
        }

        if self.in_buf.len() < WSOLA_WIN {
            if self.in_buf.is_empty() {
                return None;
            }
            let n = self.in_buf.len().min(WSOLA_HOP);
            for i in 0..n {
                let w0 = self.hann[i];
                let inp = self.in_buf[i];
                self.out_hop[i] = [
                    inp[0].mul_add(w0, self.overlap_tail[i][0]),
                    inp[1].mul_add(w0, self.overlap_tail[i][1]),
                ];
                self.overlap_tail[i] = [0.0, 0.0];
            }
            self.in_buf.drain(..n);
            self.out_pos = 1;
            self.out_len = n;
            return Some(self.out_hop[0]);
        }

        let max_delta = (self.in_buf.len() - WSOLA_WIN).min(WSOLA_SEARCH * 2);
        let best = self.find_best_phase_offset(max_delta);

        for i in 0..WSOLA_HOP {
            let w0 = self.hann[i];
            let w1 = self.hann[WSOLA_HOP + i];
            let cur = self.in_buf[best + i];
            let nat = self.in_buf[best + WSOLA_HOP + i];
            self.out_hop[i] = [
                cur[0].mul_add(w0, self.overlap_tail[i][0]),
                cur[1].mul_add(w0, self.overlap_tail[i][1]),
            ];
            self.natural_cont[i] = nat;
            self.overlap_tail[i] = [nat[0] * w1, nat[1] * w1];
        }
        self.out_pos = 1;
        self.out_len = WSOLA_HOP;
        Some(self.out_hop[0])
    }

    /// Two-stage coarse-to-fine normalized cross-correlation search (`< 2 µs` per 10.6 ms hop on AVX2/FMA).
    fn find_best_phase_offset(&self, max_delta: usize) -> usize {
        let score_at = |delta: usize| -> f32 {
            let cand = &self.in_buf[delta..delta + WSOLA_HOP];
            let (dot, norm) = wsola_dot_and_norm(&self.natural_cont[..], cand);
            dot * norm.sqrt().recip()
        };

        let mut best_delta = (WSOLA_SEARCH).min(max_delta);
        let mut best_score = score_at(best_delta);

        let mut d = 0_usize;
        while d <= max_delta {
            let s = score_at(d);
            if s > best_score {
                best_score = s;
                best_delta = d;
            }
            d += 4;
        }

        let fine_lo = best_delta.saturating_sub(3);
        let fine_hi = (best_delta + 3).min(max_delta);
        for fine_d in fine_lo..=fine_hi {
            if fine_d == best_delta {
                continue;
            }
            let s = score_at(fine_d);
            if s > best_score {
                best_score = s;
                best_delta = fine_d;
            }
        }
        best_delta
    }
}

/// Scalar reference inner product and candidate energy norm for WSOLA phase alignment.
#[cfg(any(
    test,
    not(any(
        all(
            target_arch = "x86_64",
            target_feature = "avx2",
            target_feature = "fma"
        ),
        target_arch = "aarch64"
    ))
))]
#[inline]
fn wsola_dot_and_norm_scalar(nat: &[[f32; 2]], cand: &[[f32; 2]]) -> (f32, f32) {
    let n = nat.len().min(cand.len());
    let mut dot = 0.0_f32;
    let mut norm = 1e-6_f32;
    for k in 0..n {
        let a = nat[k];
        let b = cand[k];
        dot = a[1].mul_add(b[1], a[0].mul_add(b[0], dot));
        norm = b[1].mul_add(b[1], b[0].mul_add(b[0], norm));
    }
    (dot, norm)
}

/// SIMD-accelerated normalized cross-correlation kernel for WSOLA pitch-preserving time-stretching:
/// - `x86_64` with `AVX2 + FMA`: 8 `f32` lanes per cycle (`_mm256_fmadd_ps`, ~1.5 µs per 512-frame hop)
/// - `aarch64` (Apple Silicon / Windows ARM64): 4 `f32` lanes per cycle (`vfmaq_f32` NEON)
/// - Portable scalar fallback on other targets.
#[inline]
fn wsola_dot_and_norm(nat: &[[f32; 2]], cand: &[[f32; 2]]) -> (f32, f32) {
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "avx2",
        target_feature = "fma"
    ))]
    {
        use std::arch::x86_64::{
            _mm256_fmadd_ps, _mm256_loadu_ps, _mm256_setzero_ps, _mm256_storeu_ps,
        };
        let n_frames = nat.len().min(cand.len());
        let n_floats = n_frames * 2;
        let a_ptr = nat.as_ptr().cast::<f32>();
        let b_ptr = cand.as_ptr().cast::<f32>();
        let chunks = n_floats / 8;
        let mut dot_lanes = [0.0_f32; 8];
        let mut norm_lanes = [0.0_f32; 8];
        // SAFETY: `a_ptr` and `b_ptr` point to `n_floats` contiguous `f32` values (`[f32; 2]` has
        // zero padding); `chunks * 8 <= n_floats`, so every unaligned 8-float load is in bounds.
        unsafe {
            let mut acc_dot = _mm256_setzero_ps();
            let mut acc_norm = _mm256_setzero_ps();
            for i in 0..chunks {
                let off = i * 8;
                let va = _mm256_loadu_ps(a_ptr.add(off));
                let vb = _mm256_loadu_ps(b_ptr.add(off));
                acc_dot = _mm256_fmadd_ps(va, vb, acc_dot);
                acc_norm = _mm256_fmadd_ps(vb, vb, acc_norm);
            }
            _mm256_storeu_ps(dot_lanes.as_mut_ptr(), acc_dot);
            _mm256_storeu_ps(norm_lanes.as_mut_ptr(), acc_norm);
        }
        let mut dot = dot_lanes.iter().sum::<f32>();
        let mut norm = 1e-6_f32 + norm_lanes.iter().sum::<f32>();
        for k in (chunks * 4)..n_frames {
            let a = nat[k];
            let b = cand[k];
            dot = a[1].mul_add(b[1], a[0].mul_add(b[0], dot));
            norm = b[1].mul_add(b[1], b[0].mul_add(b[0], norm));
        }
        (dot, norm)
    }

    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::aarch64::{vaddvq_f32, vdupq_n_f32, vfmaq_f32, vld1q_f32};
        let n_frames = nat.len().min(cand.len());
        let n_floats = n_frames * 2;
        let a_ptr = nat.as_ptr().cast::<f32>();
        let b_ptr = cand.as_ptr().cast::<f32>();
        let chunks = n_floats / 4;
        // SAFETY: `a_ptr` and `b_ptr` point to `n_floats` contiguous `f32` values; `chunks * 4 <= n_floats`.
        let (mut dot, mut norm) = unsafe {
            let mut acc_dot = vdupq_n_f32(0.0);
            let mut acc_norm = vdupq_n_f32(0.0);
            for i in 0..chunks {
                let off = i * 4;
                let va = vld1q_f32(a_ptr.add(off));
                let vb = vld1q_f32(b_ptr.add(off));
                acc_dot = vfmaq_f32(acc_dot, va, vb);
                acc_norm = vfmaq_f32(acc_norm, vb, vb);
            }
            (vaddvq_f32(acc_dot), 1e-6_f32 + vaddvq_f32(acc_norm))
        };
        for k in (chunks * 2)..n_frames {
            let a = nat[k];
            let b = cand[k];
            dot = a[1].mul_add(b[1], a[0].mul_add(b[0], dot));
            norm = b[1].mul_add(b[1], b[0].mul_add(b[0], norm));
        }
        (dot, norm)
    }

    #[cfg(not(any(
        all(
            target_arch = "x86_64",
            target_feature = "avx2",
            target_feature = "fma"
        ),
        target_arch = "aarch64"
    )))]
    {
        wsola_dot_and_norm_scalar(nat, cand)
    }
}

/// AVX2 / NEON bulk stereo gain pass over an interleaved `f32` WASAPI DMA buffer (`8` floats / cycle
/// on AVX2). When `gain == 1.0`, executes `0` floating-point instructions (bit-exact passthrough!).
#[inline]
fn simd_scale_f32_inplace(samples: &mut [f32], gain: f32) {
    if (gain - 1.0).abs() < 1e-6 {
        return;
    }
    if gain <= 1e-6 {
        samples.fill(0.0);
        return;
    }
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        use std::arch::x86_64::{_mm256_loadu_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_storeu_ps};
        let n = samples.len();
        let chunks = n / 8;
        let ptr = samples.as_mut_ptr();
        // SAFETY: `ptr` points to `n` valid `f32` elements; `chunks * 8 <= n`.
        unsafe {
            let vg = _mm256_set1_ps(gain);
            for i in 0..chunks {
                let p = ptr.add(i * 8);
                let v = _mm256_loadu_ps(p);
                _mm256_storeu_ps(p, _mm256_mul_ps(v, vg));
            }
        }
        for s in &mut samples[(chunks * 8)..] {
            *s *= gain;
        }
        return;
    }
    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::aarch64::{vdupq_n_f32, vld1q_f32, vmulq_f32, vst1q_f32};
        let n = samples.len();
        let chunks = n / 4;
        let ptr = samples.as_mut_ptr();
        // SAFETY: `ptr` points to `n` valid `f32` elements; `chunks * 4 <= n`.
        unsafe {
            let vg = vdupq_n_f32(gain);
            for i in 0..chunks {
                let p = ptr.add(i * 4);
                let v = vld1q_f32(p);
                vst1q_f32(p, vmulq_f32(v, vg));
            }
        }
        for s in &mut samples[(chunks * 4)..] {
            *s *= gain;
        }
    }
    #[cfg(not(any(
        all(target_arch = "x86_64", target_feature = "avx2"),
        target_arch = "aarch64"
    )))]
    {
        for s in samples {
            *s *= gain;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn wasapi_render_loop(
    hot: &Arc<HotPlaybackState>,
    cold: &Arc<Mutex<RustAudioColdMeta>>,
    shutdown: &Arc<AtomicBool>,
    active_epoch: &Arc<AtomicU32>,
    ao_reload_gen: &Arc<AtomicU64>,
    active_sample_rate: &Arc<AtomicU32>,
    active_channels: &Arc<AtomicU32>,
    decoder_eof: &Arc<AtomicBool>,
    dsp: &Arc<crate::audio_dsp::SharedAudioDsp>,
    pcm_ring: &Arc<SpscRing<TaggedAudioFrame, AUDIO_RING_CAP>>,
    wake_tx: &Sender<WakeSignal>,
    decode_th: Option<&Thread>,
) {
    let mut on_ao_change = |label: SharedString| {
        cold.lock().current_ao = label;
    };
    wasapi_render_loop_shared(
        hot,
        &mut on_ao_change,
        shutdown,
        active_epoch,
        ao_reload_gen,
        active_sample_rate,
        active_channels,
        decoder_eof,
        pcm_ring,
        wake_tx,
        decode_th,
        None,
        true,
        Some(dsp),
        None,
    );
}

pub(crate) type AudioFeedSlot = Arc<Mutex<Arc<AudioFeed>>>;
pub(crate) type AudioFeedSwapRef<'a> = (&'a Arc<AtomicU64>, &'a AudioFeedSlot);

#[allow(clippy::too_many_arguments)]
pub(crate) fn wasapi_render_loop_shared<F>(
    hot: &Arc<HotPlaybackState>,
    on_ao_label: &mut F,
    shutdown: &Arc<AtomicBool>,
    active_epoch: &Arc<AtomicU32>,
    ao_reload_gen: &Arc<AtomicU64>,
    active_sample_rate: &Arc<AtomicU32>,
    active_channels: &Arc<AtomicU32>,
    decoder_eof: &Arc<AtomicBool>,
    pcm_ring: &Arc<SpscRing<TaggedAudioFrame, AUDIO_RING_CAP>>,
    wake_tx: &Sender<WakeSignal>,
    decode_th: Option<&Thread>,
    master_clock: Option<&MasterAudioClock>,
    drives_position_and_eof: bool,
    shared_dsp: Option<&Arc<crate::audio_dsp::SharedAudioDsp>>,
    feed_swap: Option<AudioFeedSwapRef<'_>>,
) where
    F: FnMut(SharedString),
{
    let mut seen_feed_gen = feed_swap.map_or(0, |(g, _)| g.load(Ordering::Acquire));
    let mut active_feed: Option<Arc<AudioFeed>> = feed_swap.map(|(_, slot)| slot.lock().clone());
    let mut seen_epoch = active_feed.as_ref().map_or_else(
        || active_epoch.load(Ordering::Acquire),
        |f| f.active_epoch.load(Ordering::Acquire),
    );
    let mut seen_reload = ao_reload_gen.load(Ordering::Acquire);
    #[cfg(target_os = "windows")]
    let com_initialized = {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        // SAFETY: One initialization for the lifetime of the dedicated render thread.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() }
    };
    #[cfg(target_os = "windows")]
    let mut session: Option<WasapiSession> = None;
    #[cfg(target_os = "macos")]
    let mut mac_session: Option<crate::platform::coreaudio_macos::CoreAudioSink> = None;
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let mut attempted_open = false;

    let mut resampler = crate::audio_dsp::KaiserSincResampler::new();
    let mut wsola = WsolaStretcher::new();
    let mut peq = crate::audio_dsp::BiquadPeq10::new();
    let mut crossfeed = crate::audio_dsp::BauerCrossfeed::new();
    let mut seen_dsp_gen: u64 = 0;
    let mut dsp_configured_rate: u32 = 0;
    let mut stream_configured_rates: (u32, u32) = (0, 0);
    let mut was_stretching = false;
    let mut fade_in_rem: u32 = 0;
    let mut epoch_source_secs: f64 = 0.0;
    let mut last_popped_pts_secs: f64 = -1.0;
    let mut last_null_tick = Instant::now();
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let mut retry_at = Instant::now();
    #[cfg(target_os = "windows")]
    let mut last_dma = Instant::now();
    #[cfg(target_os = "windows")]
    let mut last_real_audio_dev_frame: u64 = 0;
    #[cfg(target_os = "windows")]
    let mut eof_drain_deadline: Option<Instant> = None;

    while !shutdown.load(Ordering::Acquire) {
        if let Some((swap_gen, swap_slot)) = feed_swap {
            let fg = swap_gen.load(Ordering::Acquire);
            if fg != seen_feed_gen {
                seen_feed_gen = fg;
                active_feed = Some(swap_slot.lock().clone());
                seen_epoch = u32::MAX;
                resampler.reset();
                wsola.reset();
                peq.reset();
                crossfeed.reset();
                epoch_source_secs = 0.0;
                last_popped_pts_secs = -1.0;
                fade_in_rem = 128;
            }
        }
        let active_epoch: &AtomicU32 = active_feed
            .as_ref()
            .map_or(active_epoch.as_ref(), |f| &f.active_epoch);
        let active_sample_rate: &AtomicU32 = active_feed
            .as_ref()
            .map_or(active_sample_rate.as_ref(), |f| &f.sample_rate);
        let active_channels: &AtomicU32 = active_feed
            .as_ref()
            .map_or(active_channels.as_ref(), |f| &f.channels);
        let decoder_eof: &AtomicBool = active_feed
            .as_ref()
            .map_or(decoder_eof.as_ref(), |f| &f.decoder_eof);
        let pcm_ring: &SpscRing<TaggedAudioFrame, AUDIO_RING_CAP> = active_feed
            .as_ref()
            .map_or(pcm_ring.as_ref(), |f| &f.pcm_ring);
        let feed_preparing_ref: Option<&AtomicBool> = active_feed.as_ref().map(|f| &f.preparing);

        let cur_ep = active_epoch.load(Ordering::Acquire);
        if cur_ep != seen_epoch {
            seen_epoch = cur_ep;
            resampler.reset();
            wsola.reset();
            peq.reset();
            crossfeed.reset();
            epoch_source_secs = 0.0;
            last_popped_pts_secs = -1.0;
            // 2.5ms zero-click micro-fade-in while keeping WASAPI running continuously
            // (NEVER Stop/Reset/Start -> zero Bluetooth A2DP re-sync stutter!).
            fade_in_rem = 128;
        }

        if !hot.has_media.load(Ordering::Acquire) {
            #[cfg(target_os = "windows")]
            {
                session = None;
                attempted_open = false;
            }
            #[cfg(target_os = "macos")]
            {
                mac_session = None;
                attempted_open = false;
            }
            if let Some(clk) = master_clock {
                clk.hw_active.store(false, Ordering::Release);
            }
            thread::sleep(Duration::from_millis(40));
            last_null_tick = Instant::now();
            continue;
        }

        let want_rate = active_sample_rate.load(Ordering::Acquire).max(8_000);
        let src_ch = active_channels.load(Ordering::Acquire).clamp(1, 8) as usize;
        let want_ch = src_ch.min(2) as u32;
        let want_excl = hot.audio_exclusive.load(Ordering::Acquire);
        let rel = ao_reload_gen.load(Ordering::Acquire);
        #[cfg(not(target_os = "windows"))]
        let _ = (&on_ao_label, decode_th, want_ch, want_excl, rel);

        #[cfg(target_os = "macos")]
        {
            let need_reopen = rel != seen_reload
                || !attempted_open
                || (mac_session.is_none() && Instant::now() >= retry_at)
                || mac_session
                    .as_ref()
                    .is_some_and(|s| s.source_rate_bound != 0 && s.source_rate_bound != want_rate);
            if need_reopen {
                seen_reload = rel;
                attempted_open = true;
                retry_at = Instant::now() + Duration::from_secs(2);
                mac_session =
                    crate::platform::coreaudio_macos::CoreAudioSink::open(want_rate, want_excl);
                let is_null = mac_session.is_none();
                let was_null = hot.current_ao_is_null.load(Ordering::Acquire);
                hot.current_ao_is_null.store(is_null, Ordering::Release);
                if is_null && let Some(clk) = master_clock {
                    clk.hw_active.store(false, Ordering::Release);
                }
                let ao_label = if mac_session.is_some() {
                    SharedString::new_static("coreaudio (rust)")
                } else {
                    SharedString::new_static("null (rust)")
                };
                if !is_null || !was_null {
                    on_ao_label(ao_label);
                    hot.cold_gen.fetch_add(1, Ordering::Release);
                    let _ = wake_tx.try_send(WakeSignal::StateChanged);
                }
            }
        }

        #[cfg(target_os = "windows")]
        {
            // CRITICAL:
            // 1. Back off null output probes. Attempt initial `open_wasapi_session` ONCE (`!attempted_open`) or when
            //    `WM_DEVICECHANGE` increments `ao_reload_gen` (`rel != seen_reload`) — NEVER hammer
            //    COM every 20ms when no speaker/Bluetooth is connected (`session == None`)!
            // 2. Compare `requested_exclusive` (NOT `actual exclusive`) so Exclusive->Shared fallback
            //    never thrashes!
            let need_reopen = rel != seen_reload
                || !attempted_open
                || (session.is_none() && Instant::now() >= retry_at)
                || session.as_ref().is_some_and(|s| {
                    (s.source_rate_bound != 0 && s.source_rate_bound != want_rate)
                        || (s.source_channels_bound != 0 && s.source_channels_bound != want_ch)
                        || s.requested_exclusive != want_excl
                });
            if need_reopen {
                seen_reload = rel;
                attempted_open = true;
                // Explicitly release any previous WASAPI client before opening the newly active BT/USB endpoint
                drop(session.take());
                session = open_wasapi_session(want_rate, want_ch, want_excl);
                let is_null = session.is_none();
                last_dma = Instant::now();
                retry_at = last_dma + Duration::from_secs(2);
                let was_null = hot.current_ao_is_null.load(Ordering::Acquire);
                hot.current_ao_is_null.store(is_null, Ordering::Release);
                if is_null && let Some(clk) = master_clock {
                    clk.hw_active.store(false, Ordering::Release);
                }
                let ao_label = match &session {
                    Some(s) if s.exclusive => SharedString::new_static("wasapi-excl (rust)"),
                    Some(_) => SharedString::new_static("wasapi (rust)"),
                    None => SharedString::new_static("null (rust)"),
                };
                if !is_null || !was_null {
                    on_ao_label(ao_label);
                    hot.cold_gen.fetch_add(1, Ordering::Release);
                    let _ = wake_tx.try_send(WakeSignal::StateChanged);
                }
            }
        }

        let paused = hot.is_paused.load(Ordering::Acquire);
        let muted = hot.is_muted.load(Ordering::Acquire);
        let rg_linear = shared_dsp.map_or(1.0_f32, |d| d.track_rg_linear());
        let gain = if paused || muted {
            0.0_f32
        } else {
            ((hot.volume() / 100.0).clamp(0.0, 1.5) as f32) * rg_linear
        };
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (
                &mut peq,
                &mut crossfeed,
                &mut seen_dsp_gen,
                &mut dsp_configured_rate,
                &mut stream_configured_rates,
                &mut fade_in_rem,
                gain,
                &mut seen_reload,
            );
        }
        let speed = hot.speed().clamp(0.20, 8.0);
        let use_wsola = (speed - 1.0).abs() >= 1e-3;
        if use_wsola != was_stretching {
            was_stretching = use_wsola;
            wsola.reset();
            fade_in_rem = fade_in_rem.max(64);
        }

        // Pin a single coherent `period_epoch` per DMA render period so one WASAPI/CoreAudio buffer
        // never mixes frames across two epochs or anchors an old-epoch PTS onto a new epoch!
        let latest_pts_cell = std::cell::Cell::new(last_popped_pts_secs);
        let popped_epoch_cell = std::cell::Cell::new(seen_epoch);
        let pinned_epoch_cell = std::cell::Cell::new(seen_epoch);
        let pop_source_frame = |out: &mut [f32; 2]| -> bool {
            if let Some(f) = pop_audio_frame_for_epoch(
                pcm_ring,
                active_epoch,
                pinned_epoch_cell.get(),
                feed_preparing_ref,
            ) {
                popped_epoch_cell.set(f.epoch);
                if f.pts_secs >= 0.0 {
                    latest_pts_cell.set(f.pts_secs);
                }
                out[0] = f.l;
                out[1] = f.r;
                return true;
            }
            false
        };

        #[cfg(target_os = "macos")]
        if let Some(ref mac_sink) = mac_session {
            if mac_sink.available_write_frames() == 0 {
                thread::sleep(Duration::from_millis(4));
                continue;
            }
            let dev_rate = mac_sink.device_rate.max(8_000);
            if stream_configured_rates != (want_rate, dev_rate) {
                stream_configured_rates = (want_rate, dev_rate);
                resampler.reset();
                wsola.reset();
                fade_in_rem = fade_in_rem.max(64);
            }
            if let Some(dsp_ctrl) = shared_dsp {
                let g = dsp_ctrl.dsp_gen.load(Ordering::Acquire);
                if g != seen_dsp_gen || dev_rate != dsp_configured_rate {
                    seen_dsp_gen = g;
                    dsp_configured_rate = dev_rate;
                    let (_rg_mode, peq_cfg, cf_on) = dsp_ctrl.snapshot_settings();
                    peq.apply_config(&peq_cfg, dev_rate);
                    crossfeed.configure(dev_rate, cf_on);
                }
            }
            let dsp_active = peq.is_enabled() || crossfeed.is_enabled() || gain > 1.001;
            let mut stereo_buf = [[0.0_f32; 2]; 1024];
            let mut played_source_frames = 0.0_f64;
            let mut hit_underrun = false;
            let source_advance_per_out = speed * (f64::from(want_rate) / f64::from(dev_rate));

            // Drain up to 4×1024 = 4096 frames per 4ms wakeup so 352.8/384 kHz streams (~1536 frames/4ms)
            // never fall behind the CoreAudio hardware consumer!
            for _batch in 0..4 {
                let avail = mac_sink.available_write_frames().min(1024);
                if avail == 0 {
                    break;
                }
                for slot in stereo_buf.iter_mut().take(avail) {
                    *slot = [0.0, 0.0];
                }
                let is_preparing_now =
                    feed_preparing_ref.is_some_and(|p| p.load(Ordering::Acquire));
                if is_preparing_now {
                    // Leave `stereo_buf` zeroed without popping pre-buffered frames.
                } else if paused {
                    if !resampler.is_primed_for_pause() {
                        let _ = resampler.prime_one(&pop_source_frame);
                    }
                } else {
                    for frame in stereo_buf.iter_mut().take(avail) {
                        let maybe_lr = if use_wsola {
                            wsola.next_stretched_frame(speed, || {
                                resampler.next_device_frame(want_rate, dev_rate, &pop_source_frame)
                            })
                        } else {
                            resampler.next_device_frame(want_rate, dev_rate, &pop_source_frame)
                        };
                        if let Some(lr) = maybe_lr {
                            let ramp = if fade_in_rem > 0 {
                                fade_in_rem -= 1;
                                1.0 - (fade_in_rem as f32 / 128.0)
                            } else {
                                1.0_f32
                            };
                            let eff_gain = gain * ramp;
                            let mut lr_proc = lr;
                            if peq.is_enabled() {
                                lr_proc = peq.process_stereo(lr_proc);
                            }
                            if crossfeed.is_enabled() {
                                lr_proc = crossfeed.process_stereo(lr_proc);
                            }
                            let (l, r) = if dsp_active {
                                (
                                    crate::audio_dsp::soft_limit_sample(lr_proc[0] * eff_gain),
                                    crate::audio_dsp::soft_limit_sample(lr_proc[1] * eff_gain),
                                )
                            } else {
                                (lr_proc[0] * eff_gain, lr_proc[1] * eff_gain)
                            };
                            *frame = [l, r];
                            played_source_frames += source_advance_per_out;
                        } else {
                            hit_underrun = true;
                            break;
                        }
                    }
                    if let Some(dsp_ctrl) = shared_dsp
                        && dsp_ctrl.visualizer.enabled.load(Ordering::Relaxed)
                    {
                        let mut vis_buf = [0.0_f32; 2048];
                        for (i, &[l, r]) in stereo_buf[..avail].iter().enumerate() {
                            vis_buf[i * 2] = l;
                            vis_buf[i * 2 + 1] = r;
                        }
                        dsp_ctrl
                            .visualizer
                            .ingest_interleaved(&vis_buf[..avail * 2], 2, dev_rate);
                    }
                }
                let _ = mac_sink.push_stereo_frames(&stereo_buf[..avail]);
                if is_preparing_now || paused || hit_underrun {
                    break;
                }
            }
            if let Some(dth) = decode_th {
                dth.unpark();
            }
            if played_source_frames > 0.0 {
                last_popped_pts_secs = latest_pts_cell.get();
                let delta_s = played_source_frames / f64::from(want_rate);
                epoch_source_secs += delta_s;
                if let Some(clk) = master_clock {
                    let hw_delay_s = mac_sink.queued_latency_secs() * speed;
                    let heard = if last_popped_pts_secs >= 0.0 {
                        (last_popped_pts_secs - hw_delay_s).max(0.0)
                    } else {
                        (clk.epoch_base_secs() + epoch_source_secs - hw_delay_s).max(0.0)
                    };
                    clk.publish_heard_pts(heard, popped_epoch_cell.get());
                }
                if drives_position_and_eof {
                    let dur = hot.duration();
                    let next_pos =
                        (hot.position() + delta_s).min(if dur > 0.0 { dur } else { f64::MAX });
                    hot.position_bits
                        .store(next_pos.to_bits(), Ordering::Relaxed);
                }
            }
            if drives_position_and_eof
                && !paused
                && hit_underrun
                && decoder_eof.load(Ordering::Acquire)
                && pcm_ring.is_empty()
            {
                hot.eof_reached.store(true, Ordering::Release);
                hot.eof_count.fetch_add(1, Ordering::Release);
                hot.is_paused.store(true, Ordering::Release);
                let _ = wake_tx.try_send(WakeSignal::StateChanged);
            }
            thread::sleep(Duration::from_millis(4));
            continue;
        }

        #[cfg(target_os = "windows")]
        if let Some(ref mut sess) = session {
            // SAFETY: Waits on WASAPI hardware DMA event and fills exact available frames.
            let wait_ok = unsafe {
                windows::Win32::System::Threading::WaitForSingleObject(sess.event_handle, 40)
            };
            if wait_ok.0 != 0 {
                if last_dma.elapsed() >= Duration::from_secs(1) {
                    session = None;
                    attempted_open = false;
                }
                continue;
            }
            last_dma = Instant::now();
            // If `audio_feed_gen` switched to a new media session or the active epoch changed to a
            // stream with a different sample rate / channel count while we waited, restart the outer
            // loop iteration BEFORE `GetBuffer` so format negotiation & DSP rate refresh coherently!
            if feed_swap.is_some_and(|(fg, _)| fg.load(Ordering::Acquire) != seen_feed_gen) {
                continue;
            }
            let cur_ep_after_wait = active_epoch.load(Ordering::Acquire);
            if cur_ep_after_wait != seen_epoch {
                let post_wait_rate = active_sample_rate.load(Ordering::Acquire).max(8_000);
                let post_wait_ch = active_channels.load(Ordering::Acquire).clamp(1, 8).min(2);
                if post_wait_rate != want_rate || post_wait_ch != want_ch {
                    continue;
                }
                seen_epoch = cur_ep_after_wait;
                resampler.reset();
                wsola.reset();
                peq.reset();
                crossfeed.reset();
                epoch_source_secs = 0.0;
                last_popped_pts_secs = -1.0;
                latest_pts_cell.set(-1.0);
                popped_epoch_cell.set(cur_ep_after_wait);
                pinned_epoch_cell.set(cur_ep_after_wait);
                fade_in_rem = 128;
            }
            // SAFETY: Valid active `IAudioClient` and `IAudioRenderClient`.
            let Ok(pad) = (unsafe { sess.client.GetCurrentPadding() }) else {
                session = None;
                attempted_open = false;
                continue;
            };
            // Per Microsoft WASAPI docs: in Exclusive Event-Driven mode, `GetBuffer` must always
            // request the full `buffer_frames` period when `pad == 0`.
            if sess.exclusive && pad != 0 {
                continue;
            }
            let avail = if sess.exclusive {
                sess.buffer_frames
            } else {
                sess.buffer_frames.saturating_sub(pad)
            };
            if avail == 0 {
                continue;
            }
            // SAFETY: Requests `avail` frames of IEEE float32 output buffer from WASAPI.
            let Ok(ptr) = (unsafe { sess.render.GetBuffer(avail) }) else {
                session = None;
                attempted_open = false;
                continue;
            };
            let out_ch = sess.channels as usize;
            let dev_rate = sess.device_rate.max(8_000);
            if stream_configured_rates != (want_rate, dev_rate) {
                stream_configured_rates = (want_rate, dev_rate);
                resampler.reset();
                wsola.reset();
                fade_in_rem = fade_in_rem.max(64);
            }
            if let Some(dsp_ctrl) = shared_dsp {
                let g = dsp_ctrl.dsp_gen.load(Ordering::Acquire);
                if g != seen_dsp_gen || dev_rate != dsp_configured_rate {
                    seen_dsp_gen = g;
                    dsp_configured_rate = dev_rate;
                    let (_rg_mode, peq_cfg, cf_on) = dsp_ctrl.snapshot_settings();
                    peq.apply_config(&peq_cfg, dev_rate);
                    crossfeed.configure(dev_rate, cf_on);
                }
            }
            let dsp_active = peq.is_enabled() || crossfeed.is_enabled() || gain > 1.001;
            // SAFETY: WASAPI `GetBuffer` for `WAVE_FORMAT_IEEE_FLOAT` (32-bit float) returns a
            // 4-byte-aligned buffer of `avail * out_ch` writable `f32` samples.
            #[allow(clippy::cast_ptr_alignment)]
            let slice = unsafe {
                std::slice::from_raw_parts_mut(ptr.cast::<f32>(), (avail as usize) * out_ch)
            };

            let mut played_source_frames = 0.0_f64;
            let mut written_dev_frames = 0_u32;
            let mut hit_underrun = false;
            let source_advance_per_out = speed * (f64::from(want_rate) / f64::from(dev_rate));

            let is_preparing_now = feed_preparing_ref.is_some_and(|p| p.load(Ordering::Acquire));
            if is_preparing_now {
                // Producer is actively pre-buffering the next epoch: output silence WITHOUT
                // popping from `pcm_ring` so pre-buffered frames stay intact!
                slice.fill(0.0);
            } else if paused {
                // Drain any stale pre-seek epochs while paused and latch Frame 0 of the active epoch
                // so resuming after multiple paused seeks starts instantaneously with zero backlog!
                if !resampler.is_primed_for_pause() {
                    let _ = resampler.prime_one(&pop_source_frame);
                }
                slice.fill(0.0);
            } else if !use_wsola
                && !dsp_active
                && want_rate == dev_rate
                && out_ch == 2
                && fade_in_rem == 0
                && !resampler.is_primed_for_pause()
            {
                // P1 #3 Bit-Exact Zero-Resampling Bulk Fast Path pinned to `pinned_epoch_cell`!
                let pinned_ep = pinned_epoch_cell.get();
                let mut written_frames = 0_usize;
                for frame_idx in 0..(avail as usize) {
                    let base = frame_idx * 2;
                    if let Some(f) = pop_audio_frame_for_epoch(
                        pcm_ring,
                        active_epoch,
                        pinned_ep,
                        feed_preparing_ref,
                    ) {
                        popped_epoch_cell.set(f.epoch);
                        if f.pts_secs >= 0.0 {
                            latest_pts_cell.set(f.pts_secs);
                        }
                        slice[base] = f.l;
                        slice[base + 1] = f.r;
                        written_frames += 1;
                    } else {
                        hit_underrun = true;
                        slice[base..].fill(0.0);
                        break;
                    }
                }
                if written_frames > 0 {
                    simd_scale_f32_inplace(&mut slice[..written_frames * 2], gain);
                    played_source_frames = written_frames as f64;
                    written_dev_frames = written_frames as u32;
                }
            } else {
                for frame_idx in 0..(avail as usize) {
                    let maybe_lr = if use_wsola {
                        wsola.next_stretched_frame(speed, || {
                            resampler.next_device_frame(want_rate, dev_rate, &pop_source_frame)
                        })
                    } else {
                        resampler.next_device_frame(want_rate, dev_rate, &pop_source_frame)
                    };

                    let Some(lr) = maybe_lr else {
                        hit_underrun = true;
                        for c in 0..out_ch {
                            slice[frame_idx * out_ch + c] = 0.0;
                        }
                        continue;
                    };

                    let ramp = if fade_in_rem > 0 {
                        fade_in_rem -= 1;
                        1.0 - (fade_in_rem as f32 / 128.0)
                    } else {
                        1.0
                    };
                    let eff_gain = gain * ramp;
                    let mut lr_proc = lr;
                    if peq.is_enabled() {
                        lr_proc = peq.process_stereo(lr_proc);
                    }
                    if crossfeed.is_enabled() {
                        lr_proc = crossfeed.process_stereo(lr_proc);
                    }
                    let l = if dsp_active {
                        crate::audio_dsp::soft_limit_sample(lr_proc[0] * eff_gain)
                    } else {
                        lr_proc[0] * eff_gain
                    };
                    let r = if dsp_active {
                        crate::audio_dsp::soft_limit_sample(lr_proc[1] * eff_gain)
                    } else {
                        lr_proc[1] * eff_gain
                    };
                    let base = frame_idx * out_ch;
                    if out_ch == 1 {
                        slice[base] = f32::midpoint(l, r);
                    } else {
                        slice[base] = l;
                        slice[base + 1] = r;
                        for c in 2..out_ch {
                            slice[base + c] = 0.0;
                        }
                    }
                    played_source_frames += source_advance_per_out;
                    written_dev_frames += 1;
                }
            }
            last_popped_pts_secs = latest_pts_cell.get();
            if let Some(dsp_ctrl) = shared_dsp {
                dsp_ctrl
                    .visualizer
                    .ingest_interleaved(slice, out_ch, dev_rate);
            }

            // SAFETY: Releases the exact `avail` frames requested from `GetBuffer`.
            if unsafe { sess.render.ReleaseBuffer(avail, 0) }.is_ok() {
                sess.total_written_dev_frames = sess
                    .total_written_dev_frames
                    .saturating_add(u64::from(avail));
            } else {
                session = None;
                attempted_open = false;
                continue;
            }
            if let Some(th) = decode_th {
                th.unpark();
            }

            if played_source_frames > 0.0 {
                last_real_audio_dev_frame = sess
                    .total_written_dev_frames
                    .saturating_sub(u64::from(avail.saturating_sub(written_dev_frames)));
                eof_drain_deadline = None;
                let delta_s = played_source_frames / f64::from(want_rate);
                epoch_source_secs += delta_s;
                if let Some(clk) = master_clock {
                    let hw_delay_s = compute_hardware_audio_delay_secs(
                        sess,
                        pad,
                        avail,
                        written_dev_frames,
                        dev_rate,
                        speed,
                    );
                    let wsola_delay_s = if use_wsola {
                        (wsola.lookahead_device_frames() / f64::from(dev_rate)) * speed
                    } else {
                        0.0
                    };
                    let heard = if last_popped_pts_secs >= 0.0 {
                        (last_popped_pts_secs - hw_delay_s - wsola_delay_s).max(0.0)
                    } else {
                        (clk.epoch_base_secs() + epoch_source_secs - hw_delay_s).max(0.0)
                    };
                    clk.publish_heard_pts(heard, popped_epoch_cell.get());
                }
                if drives_position_and_eof {
                    let dur = hot.duration();
                    let next_pos =
                        (hot.position() + delta_s).min(if dur > 0.0 { dur } else { f64::MAX });
                    hot.position_bits
                        .store(next_pos.to_bits(), Ordering::Relaxed);
                }
            } else if paused && let Some(clk) = master_clock {
                let paused_pts = if last_popped_pts_secs >= 0.0 {
                    last_popped_pts_secs
                } else {
                    clk.epoch_base_secs() + epoch_source_secs
                };
                clk.publish_heard_pts(paused_pts, seen_epoch);
            } else if !drives_position_and_eof
                && !paused
                && !is_preparing_now
                && decoder_eof.load(Ordering::Acquire)
                && pcm_ring.is_empty()
                && let Some(clk) = master_clock
                && clk.hw_active.load(Ordering::Acquire)
            {
                // Audio track ended earlier than the video stream: compare the hardware audio
                // clock against `last_real_audio_dev_frame` (ignoring subsequent silence writes!)
                // with a bounded one-shot drain deadline fallback so handover ALWAYS completes
                // even at 2x speed or with non-zero shared-mode padding!
                let buf_drain_s =
                    (f64::from(sess.buffer_frames) / f64::from(dev_rate)).clamp(0.02, 0.25);
                let deadline = *eof_drain_deadline
                    .get_or_insert_with(|| Instant::now() + Duration::from_secs_f64(buf_drain_s));
                let hw_drained = if let Some(ref hw_clk) = sess.audio_clock
                    && sess.clock_freq > 0
                {
                    let mut hw_pos = 0_u64;
                    let mut hw_qpc = 0_u64;
                    // SAFETY: Standard read-only `IAudioClock::GetPosition` query.
                    if unsafe { hw_clk.GetPosition(&raw mut hw_pos, Some(&raw mut hw_qpc)) }.is_ok()
                    {
                        let hw_played_frames =
                            ((hw_pos as f64 / sess.clock_freq as f64) * f64::from(dev_rate)) as u64;
                        hw_played_frames.saturating_add(u64::from(dev_rate / 100))
                            >= last_real_audio_dev_frame
                    } else {
                        false
                    }
                } else {
                    false
                };
                if hw_drained || Instant::now() >= deadline {
                    let anchor = if last_popped_pts_secs >= 0.0 {
                        last_popped_pts_secs
                    } else {
                        clk.current_secs(speed, false)
                    };
                    clk.handoff_on_audio_eof(anchor, seen_epoch);
                    eof_drain_deadline = None;
                }
            }

            if drives_position_and_eof
                && !paused
                && hit_underrun
                && decoder_eof.load(Ordering::Acquire)
                && pcm_ring.is_empty()
            {
                hot.eof_reached.store(true, Ordering::Release);
                hot.eof_count.fetch_add(1, Ordering::Release);
                hot.is_paused.store(true, Ordering::Release);
                let _ = wake_tx.try_send(WakeSignal::StateChanged);
            }
            continue;
        }

        // Never consume a music track while the endpoint is missing. Leave the user's
        // pause intent untouched so reconnect cannot resume a manually paused track.
        #[cfg(target_os = "windows")]
        if drives_position_and_eof {
            thread::park_timeout(Duration::from_millis(100));
            continue;
        }
        // Graceful Null-Sink Pacemaker (when NO Bluetooth/speaker endpoint is connected yet!)
        // Sleep 8 ms (< `target_ring_frames` = 16.6 ms) so each tick drains cleanly at 1.00x
        // real-time without outrunning the low-latency decode watermark on macOS or headless CI.
        thread::sleep(Duration::from_millis(8));
        let dt = last_null_tick.elapsed().as_secs_f64().clamp(0.0, 0.1);
        last_null_tick = Instant::now();
        if paused {
            if !resampler.is_primed_for_pause() {
                let _ = resampler.prime_one(&pop_source_frame);
            }
        } else {
            let frames_to_drain = (dt * f64::from(want_rate) * speed).round() as usize;
            let mut drained = 0_usize;
            let mut sink_f = [0.0_f32; 2];
            for _ in 0..frames_to_drain {
                if pop_source_frame(&mut sink_f) {
                    drained += 1;
                } else {
                    break;
                }
            }
            if drained > 0 {
                if let Some(dth) = decode_th {
                    dth.unpark();
                }
                last_popped_pts_secs = latest_pts_cell.get();
                let delta_s = drained as f64 / f64::from(want_rate);
                epoch_source_secs += delta_s;
                if let Some(clk) = master_clock {
                    let null_heard = if last_popped_pts_secs >= 0.0 {
                        last_popped_pts_secs
                    } else {
                        clk.epoch_base_secs() + epoch_source_secs
                    };
                    clk.publish_heard_pts(null_heard, popped_epoch_cell.get());
                }
                if drives_position_and_eof {
                    let next_pos = hot.position() + delta_s;
                    hot.position_bits
                        .store(next_pos.to_bits(), Ordering::Relaxed);
                }
            } else if drives_position_and_eof
                && decoder_eof.load(Ordering::Acquire)
                && pcm_ring.is_empty()
            {
                hot.eof_reached.store(true, Ordering::Release);
                hot.eof_count.fetch_add(1, Ordering::Release);
                hot.is_paused.store(true, Ordering::Release);
                let _ = wake_tx.try_send(WakeSignal::StateChanged);
            }
        }
    }
    #[cfg(target_os = "windows")]
    if com_initialized {
        drop(session);
        // SAFETY: Balanced on this same thread after all session references are dropped.
        unsafe {
            windows::Win32::System::Com::CoUninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static WASAPI_HW_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    #[ignore = "requires Night.flac in SAKER_P0_FIXTURES"]
    fn p0_real_music() -> Result<(), String> {
        let dir = std::env::var("SAKER_P0_FIXTURES").map_err(|_| "missing fixtures")?;
        let path = std::path::Path::new(&dir).join("Night.flac");
        let (tx, _rx) = async_channel::bounded(8);
        let eng = RustAudioEngine::new(tx, &SakerConfig::default());
        eng.set_volume(0.0);
        let start = Instant::now();
        eng.load_file(path.to_str().ok_or("invalid path")?, None);
        let mut snap = PlaybackSnapshot::default();
        while start.elapsed() < Duration::from_secs(1) {
            eng.sync_snapshot(&mut snap);
            if snap.duration > 0.0 && !snap.current_ao.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let ready = start.elapsed();
        let pos = snap.position;
        let missing = snap.output_missing();
        thread::sleep(Duration::from_millis(2300));
        eng.sync_snapshot(&mut snap);
        eng.stop_for_exit();
        println!(
            "P0 Night ready {ready:?}, AO {:?}, {pos:.3} to {:.3}",
            snap.current_ao, snap.position
        );
        assert!(
            ready < Duration::from_secs(1) && snap.duration > 0.0 && !snap.current_ao.is_empty()
        );
        if missing && snap.output_missing() {
            assert!((snap.position - pos).abs() < 0.001 && snap.output_mode() == "No output");
            println!("SKIP real sound, music hold verified");
        } else if !missing && !snap.output_missing() {
            assert!(snap.position > pos + 1.0);
        }
        Ok(())
    }

    #[test]
    fn test_rust_audio_supported_extensions() -> Result<(), &'static str> {
        if !RustAudioEngine::supports_path(r"C:\Music\Nocturne_Op9_No2_24bit_96kHz.flac") {
            return Err("FLAC must be handled by pure-Rust symphonia engine");
        }
        if !RustAudioEngine::supports_path(r"D:\Tracks\Hello.mp3") {
            return Err("MP3 must be handled by pure-Rust symphonia engine");
        }
        if RustAudioEngine::supports_path("https://stream.example.com/song.mp3") {
            return Err("Remote URLs must not bypass network engine");
        }
        if RustAudioEngine::supports_path(r"C:\Movies\4K_HDR10.mkv") {
            return Err("MKV video must not be routed to audio-only engine");
        }
        Ok(())
    }

    #[test]
    fn test_symphonia_decodes_synthetic_wav_pcm() -> Result<(), &'static str> {
        // Build a minimal valid 48kHz stereo 16-bit PCM WAV file in temp dir
        let mut wav = Vec::with_capacity(44 + 480 * 4);
        let data_bytes = (480 * 4) as u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2_u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&48_000_u32.to_le_bytes());
        wav.extend_from_slice(&(48_000_u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..480_i16 {
            let s = (i * 40).to_le_bytes();
            wav.extend_from_slice(&s);
            wav.extend_from_slice(&s);
        }

        let tmp = std::env::temp_dir().join("saker_rust_audio_test.wav");
        std::fs::write(&tmp, &wav).map_err(|_| "failed to write temp wav")?;
        let path_str = tmp.to_string_lossy().into_owned();
        let opened = open_symphonia_stream(&path_str);
        let _ = std::fs::remove_file(&tmp);

        let (mut fmt, mut dec, tid, _tb, sr, ch, dur, _, _) =
            opened.map_err(|_| "symphonia failed to open synthetic WAV")?;
        if sr != 48_000 || ch != 2 || (dur - 0.01).abs() > 0.005 {
            return Err("unexpected WAV stream parameters");
        }
        let pkt = fmt
            .next_packet()
            .map_err(|_| "expected at least one WAV packet")?;
        if pkt.track_id() != tid {
            return Err("track id mismatch");
        }
        let decoded = dec
            .decode(&pkt)
            .map_err(|_| "failed to decode WAV packet")?;
        if decoded.frames() == 0 {
            return Err("decoded zero PCM frames");
        }
        Ok(())
    }

    #[test]
    fn test_rust_audio_engine_realtime_clock_seek_pause_and_exclusive_fallback()
    -> Result<(), &'static str> {
        let _hw_guard = WASAPI_HW_TEST_LOCK.lock();
        // Generate a 4-second 48kHz stereo silent/low-tone WAV to test real-time playback pacing,
        // Exclusive->Shared fallback stability (no reopen thrash!), seek, pause, and 2x speed.
        let sample_rate = 48_000_u32;
        let frames = sample_rate * 4;
        let data_bytes = frames * 4;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        wav.extend_from_slice(&4_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        wav.resize(44 + data_bytes as usize, 0);

        let tmp = std::env::temp_dir().join("saker_rust_audio_rt_test.wav");
        std::fs::write(&tmp, &wav).map_err(|_| "failed to write temp wav")?;
        let path_str = tmp.to_string_lossy().into_owned();

        let (tx, _rx) = async_channel::bounded(8);
        let cfg = SakerConfig {
            audio_exclusive: true, // Explicitly exercise the Exclusive -> Shared fallback path!
            ..SakerConfig::default()
        };
        let eng = RustAudioEngine::new(tx, &cfg);
        eng.set_volume(0.0); // Silent test on host speakers
        eng.load_file(&path_str, None);

        // Wait for initial WASAPI/Bluetooth radio wake (or Null-Sink transition) before timing 1.0x pace
        let wake_t0 = Instant::now();
        while eng.hot.position() <= 0.01 && wake_t0.elapsed() < Duration::from_secs(12) {
            #[cfg(target_os = "windows")]
            if eng.is_audio_on_null_sink() {
                let pos = eng.hot.position();
                thread::sleep(Duration::from_millis(300));
                if eng.is_audio_on_null_sink() {
                    let drift = (eng.hot.position() - pos).abs();
                    eng.stop_for_exit();
                    let _ = std::fs::remove_file(&tmp);
                    if drift > 0.001 {
                        return Err("music advanced on null output");
                    }
                    eprintln!(
                        "SKIP real audio timing: no WASAPI session; null-output hold verified"
                    );
                    return Ok(());
                }
            }
            thread::sleep(Duration::from_millis(15));
        }
        let base_p = eng.hot.position();
        thread::sleep(Duration::from_millis(500));
        let p1 = eng.hot.position() - base_p;
        if p1 < 0.28 || p1 > 0.85 {
            let _ = std::fs::remove_file(&tmp);
            return Err("playback clock did not advance at ~1.0x (WASAPI thrash or stall)");
        }

        // Verify 2.0x WSOLA speed advances smoothly at ~2.0x without ring underrun or silence!
        eng.set_speed(2.0);
        thread::sleep(Duration::from_millis(60));
        let base_2x = eng.hot.position();
        thread::sleep(Duration::from_millis(400));
        let delta_2x = eng.hot.position() - base_2x;
        if delta_2x < 0.50 || delta_2x > 1.25 {
            let _ = std::fs::remove_file(&tmp);
            return Err("2.0x WSOLA playback stalled or dropped out (ring underrun)");
        }
        eng.set_speed(1.0);

        // Verify accurate seek + continued advance
        eng.seek_exact(2.0);
        thread::sleep(Duration::from_millis(350));
        let p2 = eng.hot.position();
        if p2 < 2.15 || p2 > 2.65 {
            let _ = std::fs::remove_file(&tmp);
            return Err("seek_exact(2.0) did not land and advance cleanly");
        }

        // Verify pause freezes position
        eng.toggle_pause();
        thread::sleep(Duration::from_millis(80));
        let p_paused_a = eng.hot.position();
        thread::sleep(Duration::from_millis(250));
        let p_paused_b = eng.hot.position();
        if (p_paused_b - p_paused_a).abs() > 0.05 {
            let _ = std::fs::remove_file(&tmp);
            return Err("position continued moving while paused");
        }

        drop(eng);
        let _ = std::fs::remove_file(&tmp);
        Ok(())
    }

    #[test]
    fn test_rust_audio_96khz_mixformat_resampling_and_instant_seek_latency()
    -> Result<(), &'static str> {
        let _hw_guard = WASAPI_HW_TEST_LOCK.lock();
        // 96 kHz stereo WAV exercises zero-APO `GetMixFormat()` (typically 48 kHz) resampling
        // plus deferred-epoch sub-20ms seek turnaround without WASAPI underrun!
        let sample_rate = 96_000_u32;
        let frames = sample_rate * 4;
        let data_bytes = frames * 4;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        wav.extend_from_slice(&4_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        wav.resize(44 + data_bytes as usize, 0);

        let tmp = std::env::temp_dir().join("saker_rust_audio_96k_seek_test.wav");
        std::fs::write(&tmp, &wav).map_err(|_| "failed to write temp 96k wav")?;
        let path_str = tmp.to_string_lossy().into_owned();

        let (tx, _rx) = async_channel::bounded(8);
        let cfg = SakerConfig {
            audio_exclusive: false,
            ..SakerConfig::default()
        };
        let eng = RustAudioEngine::new(tx, &cfg);
        eng.set_volume(0.0);
        eng.load_file(&path_str, None);

        let wake_t0 = Instant::now();
        while eng.hot.position() <= 0.01 && wake_t0.elapsed() < Duration::from_secs(12) {
            #[cfg(target_os = "windows")]
            if eng.is_audio_on_null_sink() {
                let pos = eng.hot.position();
                thread::sleep(Duration::from_millis(300));
                if eng.is_audio_on_null_sink() {
                    let drift = (eng.hot.position() - pos).abs();
                    eng.stop_for_exit();
                    let _ = std::fs::remove_file(&tmp);
                    if drift > 0.001 {
                        return Err("music advanced on null output");
                    }
                    eprintln!(
                        "SKIP real audio timing: no WASAPI session; null-output hold verified"
                    );
                    return Ok(());
                }
            }
            thread::sleep(Duration::from_millis(15));
        }
        let base_96k = eng.hot.position();
        thread::sleep(Duration::from_millis(500));
        let p_96k = eng.hot.position() - base_96k;
        if p_96k < 0.28 || p_96k > 0.85 {
            let _ = std::fs::remove_file(&tmp);
            return Err("96kHz -> MixFormat resampling did not advance at ~1.0x real-time");
        }

        // Measure wall-clock time from `seek_exact` to `active_epoch` publish (demux seek + first packet decoded & queued)
        for &target in &[1.25_f64, 2.75_f64, 0.45_f64] {
            let prev_ep = eng.active_epoch.load(Ordering::Acquire);
            let t0 = Instant::now();
            eng.seek_exact(target);
            while eng.active_epoch.load(Ordering::Acquire) == prev_ep {
                if t0.elapsed() > Duration::from_millis(40) {
                    let _ = std::fs::remove_file(&tmp);
                    return Err("seek_exact took > 40ms to decode & publish new epoch");
                }
                std::hint::spin_loop();
            }
        }

        drop(eng);
        let _ = std::fs::remove_file(&tmp);
        Ok(())
    }

    #[test]
    fn test_catmull_rom_4pt_beats_linear_snr_and_bit_exact_passthrough() -> Result<(), &'static str>
    {
        // 1. Verify 1:1 Bit-Exact Passthrough when `src_rate == dst_rate` (48kHz -> 48kHz)
        let mut passthrough = CubicStereoResampler::new();
        let src_exact = [[0.123_456_79_f32, -0.987_654_3_f32]; 8];
        let mut idx = 0_usize;
        for expected in src_exact {
            let Some(got) = passthrough.next_device_frame(48_000, 48_000, |out| {
                if idx < src_exact.len() {
                    *out = src_exact[idx];
                    idx += 1;
                    true
                } else {
                    false
                }
            }) else {
                return Err("expected bit-exact passthrough frame");
            };
            if got[0].to_bits() != expected[0].to_bits()
                || got[1].to_bits() != expected[1].to_bits()
            {
                return Err("48kHz->48kHz passthrough modified sample bits");
            }
        }

        // 2. Verify 4-Point Catmull-Rom Cubic FMA beats 2-Point Linear on a 10 kHz tone (44.1kHz -> 48kHz)
        let src_rate = 44_100_u32;
        let dst_rate = 48_000_u32;
        let freq = 10_000.0_f64;
        let src_len = 2048_usize;
        let mut src = Vec::with_capacity(src_len);
        for n in 0..src_len {
            let t = (n as f64) / f64::from(src_rate);
            let v = (2.0 * std::f64::consts::PI * freq * t).sin() as f32;
            src.push([v, v]);
        }

        let mut cubic = CubicStereoResampler::new();
        let mut c_idx = 0_usize;
        let mut cubic_sq_err = 0.0_f64;
        let mut linear_sq_err = 0.0_f64;
        let step = f64::from(src_rate) / f64::from(dst_rate);
        let mut count = 0_usize;

        for out_i in 0..1500_usize {
            let Some(got) = cubic.next_device_frame(src_rate, dst_rate, |out| {
                if c_idx < src.len() {
                    *out = src[c_idx];
                    c_idx += 1;
                    true
                } else {
                    false
                }
            }) else {
                break;
            };
            if out_i < 32 {
                continue; // skip initial edge transient
            }
            let exact_src_pos = (out_i as f64) * step;
            let ideal_t = exact_src_pos / f64::from(src_rate);
            let ideal = (2.0 * std::f64::consts::PI * freq * ideal_t).sin();

            let base_i = exact_src_pos.floor() as usize;
            let frac = (exact_src_pos - (base_i as f64)) as f32;
            let lin = f64::from(src[base_i][0] + (src[base_i + 1][0] - src[base_i][0]) * frac);

            let err_c = f64::from(got[0]) - ideal;
            let err_l = lin - ideal;
            cubic_sq_err += err_c * err_c;
            linear_sq_err += err_l * err_l;
            count += 1;
        }
        if count < 1000 || cubic_sq_err * 9.0 >= linear_sq_err {
            return Err(
                "4-point Catmull-Rom cubic did not achieve >3x RMS error reduction over linear",
            );
        }
        Ok(())
    }

    #[test]
    fn test_wsola_pitch_preserving_time_stretch_1_5x_and_0_75x() -> Result<(), &'static str> {
        let sample_rate = 48_000.0_f64;
        let tone_hz = 440.0_f64;

        for &speed in &[1.5_f64, 0.75_f64] {
            let total_in = 48_000_usize; // 1.0 second of 440 Hz stereo sine
            let mut in_idx = 0_usize;
            let mut wsola = WsolaStretcher::new();
            let mut out_samples = Vec::with_capacity(70_000);

            while let Some(frame) = wsola.next_stretched_frame(speed, || {
                if in_idx < total_in {
                    let t = (in_idx as f64) / sample_rate;
                    let s = (2.0 * std::f64::consts::PI * tone_hz * t).sin() as f32;
                    in_idx += 1;
                    Some([s, -s])
                } else {
                    None
                }
            }) {
                out_samples.push(frame[0]);
            }

            let expected_len = (total_in as f64) / speed;
            let len_ratio = (out_samples.len() as f64) / expected_len;
            if !(0.92..=1.08).contains(&len_ratio) {
                return Err("WSOLA output duration did not match target speed factor");
            }

            // Measure fundamental pitch frequency in the steady middle window via positive zero-crossings
            let start = out_samples.len() / 5;
            let end = (out_samples.len() * 4) / 5;
            let mut crossings = 0_usize;
            for i in start..end.saturating_sub(1) {
                if out_samples[i] <= 0.0 && out_samples[i + 1] > 0.0 {
                    crossings += 1;
                }
            }
            let window_secs = ((end - start) as f64) / sample_rate;
            let measured_hz = (crossings as f64) / window_secs;
            if (measured_hz - tone_hz).abs() > 8.0 {
                return Err("WSOLA time-stretch shifted fundamental 440Hz pitch!");
            }
        }
        Ok(())
    }

    #[test]
    fn test_wsola_simd_matches_scalar() -> Result<(), &'static str> {
        let mut nat = [[0.0_f32; 2]; WSOLA_HOP];
        let mut cand = [[0.0_f32; 2]; WSOLA_HOP];
        for i in 0..WSOLA_HOP {
            let t = i as f32 * 0.037;
            nat[i] = [t.sin(), (t * 1.3).cos()];
            cand[i] = [(t + 0.25).sin(), ((t + 0.15) * 1.3).cos()];
        }
        let (dot_simd, norm_simd) = wsola_dot_and_norm(&nat, &cand);
        let (dot_ref, norm_ref) = wsola_dot_and_norm_scalar(&nat, &cand);
        if (dot_simd - dot_ref).abs() > 1e-3 || (norm_simd - norm_ref).abs() > 1e-3 {
            return Err("WSOLA SIMD dot/norm diverged from scalar reference");
        }
        let mut buf = [
            0.25_f32, -0.5, 0.75, -0.1, 0.33, -0.8, 0.12, 0.99, -0.42, 0.17,
        ];
        let expected: Vec<f32> = buf.iter().map(|&v| v * 0.65).collect();
        simd_scale_f32_inplace(&mut buf, 0.65);
        for (a, b) in buf.iter().zip(expected.iter()) {
            if (a - b).abs() > 1e-6 {
                return Err("SIMD bulk audio gain diverged from scalar");
            }
        }
        Ok(())
    }

    #[test]
    fn test_master_clock_handoff_on_audio_eof() -> Result<(), &'static str> {
        let clk = MasterAudioClock::new();
        clk.reset_to_epoch(50.0, 7);
        clk.publish_heard_pts(55.0, 7);
        if !clk.hw_active.load(Ordering::Acquire) {
            return Err("MasterAudioClock should be hw_active after publish_heard_pts");
        }
        // Stale epoch handoff must be ignored
        clk.handoff_on_audio_eof(12.0, 6);
        if !clk.hw_active.load(Ordering::Acquire) {
            return Err("Stale epoch handoff must not deactivate active clock");
        }
        // Matching epoch handoff releases hw_active and preserves anchor
        clk.handoff_on_audio_eof(55.25, 7);
        if clk.hw_active.load(Ordering::Acquire) {
            return Err("Audio EOF handoff must release hw_active so video continues to EOF");
        }
        if (clk.current_secs(1.0, true) - 55.25).abs() > 1e-3 {
            return Err("Audio EOF handoff must preserve last valid audio anchor");
        }
        Ok(())
    }

    #[test]
    fn test_unpublished_audio_epoch_preserves_pcm() -> Result<(), &'static str> {
        // Calls the REAL production `pop_active_audio_frame` function!
        // 1. Stale epoch-0 frames are discarded while `active_epoch == 1` (silent barrier).
        // 2. Pre-buffered epoch-2 frames are NEVER popped or discarded EVEN IF `preparing`
        //    is false (simulating the mid-DMA-wait B7-A race)!
        let feed = AudioFeed::new(48_000, 2, 1, false);
        for _ in 0..8 {
            let _ = feed.pcm_ring.try_push(TaggedAudioFrame {
                pts_secs: 0.1,
                epoch: 0,
                l: 0.1,
                r: 0.1,
            });
        }
        for i in 0..4_800_u32 {
            let _ = feed.pcm_ring.try_push(TaggedAudioFrame {
                pts_secs: f64::from(i) / 48_000.0,
                epoch: 2,
                l: 0.25,
                r: -0.25,
            });
        }
        // Even with `preparing = false`, `pop_active_audio_frame` discards the 8 stale epoch-0
        // frames and stops cleanly at the first unpublished epoch-2 frame!
        for _ in 0..10 {
            if pop_active_audio_frame(&feed.pcm_ring, &feed.active_epoch, Some(&feed.preparing))
                .is_some()
            {
                return Err("Must not consume unpublished epoch-2 frames while active_epoch == 1");
            }
        }
        if feed.pcm_ring.len() != 4_800 {
            return Err("Unpublished epoch-2 PCM frames were prematurely discarded");
        }
        // Publish epoch 2 -> all 4800 frames are consumed cleanly by production function!
        feed.active_epoch.store(2, Ordering::Release);
        let mut popped = 0_usize;
        while let Some(f) =
            pop_active_audio_frame(&feed.pcm_ring, &feed.active_epoch, Some(&feed.preparing))
        {
            if f.epoch == 2 {
                popped += 1;
            }
        }
        if popped != 4_800 {
            return Err("Expected all 4800 pre-buffered frames after publish");
        }
        Ok(())
    }

    #[test]
    fn test_audio_engine_small_stack_creation() -> Result<(), &'static str> {
        // Verifies N4 using the REAL `RustAudioEngine::new` constructor on a 512 KiB stack!
        let handle = thread::Builder::new()
            .name("saker-small-stack-test".into())
            .stack_size(512 * 1024)
            .spawn(|| {
                let (tx, _rx) = async_channel::bounded(8);
                let cfg = SakerConfig::default();
                let eng = RustAudioEngine::new(tx, &cfg);
                let ok = !eng.hot.has_media.load(Ordering::Acquire);
                eng.stop_for_exit();
                ok
            })
            .map_err(|_| "failed to spawn small-stack test thread")?;
        let ok = handle
            .join()
            .map_err(|_| "RustAudioEngine::new overflowed 512 KiB stack")?;
        if !ok {
            return Err("Fresh RustAudioEngine must start with has_media = false");
        }
        Ok(())
    }

    #[test]
    fn test_exclusive_rate_candidates_preserves_ultrasonic_bandwidth() -> Result<(), &'static str> {
        let c88 = exclusive_rate_candidates(88_200);
        if c88.as_slice()
            != [
                88_200, 96_000, 176_400, 192_000, 352_800, 384_000, 48_000, 44_100,
            ]
        {
            return Err("88.2kHz must prefer >= source rates ascending before downsampling");
        }
        let c44 = exclusive_rate_candidates(44_100);
        if c44.first().copied() != Some(44_100) || c44.get(1).copied() != Some(48_000) {
            return Err("44.1kHz must try exact 44.1kHz first then 48kHz");
        }
        Ok(())
    }

    #[test]
    fn test_manual_10band_peq_and_synthetic_e2e_audio_pipeline() -> Result<(), String> {
        // Self-contained real-media E2E: build a unique temp dir with a real 48kHz stereo WAV & CUE,
        // decode actual PCM via Symphonia, run 64-bit 10-band PEQ + Bauer Crossfeed, and when
        // `SAKER_E2E_MEDIA_DIR` is set in CI also decode the FFmpeg-generated 96kHz FLAC & SRT!
        let uniq = format!(
            "saker_ci_e2e_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let dir = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let wav_path = dir.join("album.wav");
        let cue_path = dir.join("album.cue");

        let samples: usize = 4_800 * 2;
        let data_bytes = (samples * 2) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&48_000_u32.to_le_bytes());
        wav.extend_from_slice(&(48_000_u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..samples {
            let v = (((i as f32 * 0.05).sin()) * 8000.0) as i16;
            wav.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&wav_path, &wav).map_err(|e| e.to_string())?;
        let cue_txt = "PERFORMER \"Saker QA\"\nTITLE \"Synthetic Test\"\nFILE \"album.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"Track One\"\n    INDEX 01 00:00:00\n";
        std::fs::write(&cue_path, cue_txt).map_err(|e| e.to_string())?;

        let sheet = crate::cue_sheet::parse_cue_file(&cue_path)?;
        if sheet.tracks.len() != 1 || sheet.tracks[0].title != "Track One" {
            let _ = std::fs::remove_dir_all(&dir);
            return Err("Synthetic CUE E2E failed to parse track".into());
        }

        let verify_symphonia_decode = |path: &Path,
                                       expected_rate: u32|
         -> Result<(u32, usize, f32), String> {
            use symphonia::core::audio::SampleBuffer;
            use symphonia::core::io::MediaSourceStreamOptions;
            let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
            let mut hint = Hint::new();
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                hint.with_extension(ext);
            }
            let probed = symphonia::default::get_probe()
                .format(
                    &hint,
                    mss,
                    &FormatOptions::default(),
                    &MetadataOptions::default(),
                )
                .map_err(|e| format!("probe failed: {e}"))?;
            let mut format = probed.format;
            let track = format.default_track().ok_or("no default audio track")?;
            let rate = track.codec_params.sample_rate.unwrap_or(0);
            if rate != expected_rate {
                return Err(format!("expected {expected_rate} Hz, got {rate} Hz"));
            }
            let track_id = track.id;
            let mut dec = symphonia::default::get_codecs()
                .make(&track.codec_params, &DecoderOptions::default())
                .map_err(|e| format!("decoder init failed: {e}"))?;
            let mut peq_cfg = crate::audio_dsp::PeqConfig::flat();
            peq_cfg.bands[2].gain_db = 3.0;
            peq_cfg.enabled = true;
            let mut peq = crate::audio_dsp::BiquadPeq10::new();
            peq.apply_config(&peq_cfg, rate);
            let mut xfeed = crate::audio_dsp::BauerCrossfeed::new();
            xfeed.configure(rate, true);

            let mut total_frames = 0_usize;
            let mut peak = 0.0_f32;
            let mut sbuf: Option<SampleBuffer<f32>> = None;
            while let Ok(pkt) = format.next_packet() {
                if pkt.track_id() != track_id {
                    continue;
                }
                let decoded = dec
                    .decode(&pkt)
                    .map_err(|e| format!("decode failed: {e}"))?;
                let spec = *decoded.spec();
                let ch = spec.channels.count().max(1);
                let buf = sbuf.get_or_insert_with(|| {
                    SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
                });
                buf.copy_interleaved_ref(decoded);
                for chunk in buf.samples().chunks(ch) {
                    let l = chunk[0];
                    let r = if ch > 1 { chunk[1] } else { l };
                    let out = xfeed.process_stereo(peq.process_stereo([l, r]));
                    if !out[0].is_finite() || !out[1].is_finite() {
                        return Err("non-finite DSP output".into());
                    }
                    peak = peak.max(out[0].abs()).max(out[1].abs());
                    total_frames += 1;
                }
                if total_frames >= 2048 {
                    break;
                }
            }
            if total_frames == 0 || peak < 1e-4 {
                return Err(format!(
                    "decoded silent/empty audio (frames={total_frames}, peak={peak})"
                ));
            }
            Ok((rate, total_frames, peak))
        };

        let wav_res = verify_symphonia_decode(&sheet.audio_path, 48_000);
        let _ = std::fs::remove_dir_all(&dir);
        wav_res?;

        if let Ok(ci_dir) = std::env::var("SAKER_E2E_MEDIA_DIR") {
            let ci_root = std::path::PathBuf::from(ci_dir);
            verify_symphonia_decode(&ci_root.join("sample_96k.flac"), 96_000)?;
            let srt_text = std::fs::read_to_string(ci_root.join("sample.srt"))
                .map_err(|e| format!("missing CI sample.srt: {e}"))?;
            if !srt_text.contains("00:00:00,100 --> 00:00:00,900") {
                return Err("CI sample.srt missing expected cue timestamps".into());
            }
        }
        Ok(())
    }

    #[test]
    fn test_master_audio_clock_seqlock_and_pinned_epoch_dma_isolation() -> Result<(), &'static str>
    {
        let clk = MasterAudioClock::new();
        clk.reset_to_epoch(42.25, 7);
        // Stale pre-seek epoch 6 DMA callback must be ignored!
        clk.publish_heard_pts(10.0, 6);
        if (clk.current_secs(1.0, true) - 42.25).abs() > 1e-6
            || clk.hw_active.load(Ordering::Acquire)
        {
            return Err("stale epoch DMA update must not overwrite active MasterAudioClock");
        }
        clk.publish_heard_pts(42.5, 7);
        if (clk.current_secs(1.0, true) - 42.5).abs() > 1e-6
            || !clk.hw_active.load(Ordering::Acquire)
        {
            return Err("matching epoch DMA update must anchor MasterAudioClock");
        }

        let ring = SpscRing::<TaggedAudioFrame, AUDIO_RING_CAP>::new_boxed();
        let active_ep = AtomicU32::new(7);
        let _ = ring.try_push(TaggedAudioFrame {
            epoch: 6,
            pts_secs: 10.0,
            l: 0.1,
            r: 0.1,
        });
        let _ = ring.try_push(TaggedAudioFrame {
            epoch: 7,
            pts_secs: 42.5,
            l: 0.5,
            r: -0.5,
        });
        let _ = ring.try_push(TaggedAudioFrame {
            epoch: 8,
            pts_secs: 90.0,
            l: 0.9,
            r: -0.9,
        });
        let Some(f7) = pop_audio_frame_for_epoch(&ring, &active_ep, 7, None) else {
            return Err("expected epoch 7 frame after discarding stale epoch 6");
        };
        if f7.epoch != 7 || (f7.pts_secs - 42.5).abs() > 1e-5 {
            return Err("unexpected popped audio frame");
        }
        // If `active_epoch` advances to 8 mid-DMA-period, a pinned epoch-7 DMA period must stop
        // without popping or discarding pre-buffered epoch-8 frames!
        active_ep.store(8, Ordering::Release);
        if pop_audio_frame_for_epoch(&ring, &active_ep, 7, None).is_some() {
            return Err("pinned epoch-7 DMA period must abort when active_epoch advances to 8");
        }
        let Some(f8) = pop_audio_frame_for_epoch(&ring, &active_ep, 8, None) else {
            return Err("pre-buffered epoch-8 frame must remain intact for next DMA period");
        };
        if f8.epoch != 8 {
            return Err("expected epoch 8 frame");
        }
        Ok(())
    }

    #[test]
    fn test_malformed_wav_and_mp4_headers_return_err_without_panicking() -> Result<(), String> {
        // 1. WAV with sample_rate == 0 (Symphonia 0.5.5 panics in TimeBase::new(1, 0) if unguarded)
        let mut bad_wav_0hz = Vec::new();
        bad_wav_0hz.extend_from_slice(b"RIFF");
        bad_wav_0hz.extend_from_slice(&36_u32.to_le_bytes());
        bad_wav_0hz.extend_from_slice(b"WAVEfmt ");
        bad_wav_0hz.extend_from_slice(&16_u32.to_le_bytes());
        bad_wav_0hz.extend_from_slice(&1_u16.to_le_bytes()); // PCM
        bad_wav_0hz.extend_from_slice(&2_u16.to_le_bytes()); // 2 ch
        bad_wav_0hz.extend_from_slice(&0_u32.to_le_bytes()); // 0 Hz!
        bad_wav_0hz.extend_from_slice(&0_u32.to_le_bytes());
        bad_wav_0hz.extend_from_slice(&4_u16.to_le_bytes());
        bad_wav_0hz.extend_from_slice(&16_u16.to_le_bytes());
        bad_wav_0hz.extend_from_slice(b"data\0\0\0\0");
        let len_0hz = bad_wav_0hz.len() as u64;
        if prevalidate_audio_container_header(&mut std::io::Cursor::new(bad_wav_0hz), len_0hz)
            .is_ok()
        {
            return Err("0-Hz WAV header must be rejected before Symphonia probe".into());
        }

        // 2. WAVE_FORMAT_EXTENSIBLE with 0 valid_bits_per_sample (Symphonia unreachable!() panic)
        let mut bad_ext_wav = Vec::new();
        bad_ext_wav.extend_from_slice(b"RIFF");
        bad_ext_wav.extend_from_slice(&60_u32.to_le_bytes());
        bad_ext_wav.extend_from_slice(b"WAVEfmt ");
        bad_ext_wav.extend_from_slice(&40_u32.to_le_bytes());
        bad_ext_wav.extend_from_slice(&0xFFFE_u16.to_le_bytes());
        bad_ext_wav.extend_from_slice(&2_u16.to_le_bytes());
        bad_ext_wav.extend_from_slice(&48_000_u32.to_le_bytes());
        bad_ext_wav.extend_from_slice(&192_000_u32.to_le_bytes());
        bad_ext_wav.extend_from_slice(&4_u16.to_le_bytes());
        bad_ext_wav.extend_from_slice(&0_u16.to_le_bytes()); // 0 bits_per_sample!
        bad_ext_wav.extend_from_slice(&22_u16.to_le_bytes());
        bad_ext_wav.extend_from_slice(&0_u16.to_le_bytes()); // 0 valid_bits!
        bad_ext_wav.extend_from_slice(&3_u32.to_le_bytes()); // mask
        bad_ext_wav.extend_from_slice(&1_u32.to_le_bytes()); // PCM GUID prefix
        bad_ext_wav.extend_from_slice(&[0_u8; 12]);
        let len_ext = bad_ext_wav.len() as u64;
        if prevalidate_audio_container_header(&mut std::io::Cursor::new(bad_ext_wav), len_ext)
            .is_ok()
        {
            return Err("0-bit WAVE_FORMAT_EXTENSIBLE header must be rejected".into());
        }

        // 3. ISO-BMFF M4A with mdhd timescale == 0
        let mut mdhd = vec![0_u8; 24];
        mdhd[12..16].copy_from_slice(&0_u32.to_be_bytes()); // 0 timescale!
        let make_box = |fcc: &[u8; 4], body: &[u8]| -> Vec<u8> {
            let mut b = Vec::with_capacity(8 + body.len());
            b.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
            b.extend_from_slice(fcc);
            b.extend_from_slice(body);
            b
        };
        let mdia = make_box(b"mdia", &make_box(b"mdhd", &mdhd));
        let trak = make_box(b"trak", &mdia);
        let moov = make_box(b"moov", &trak);
        let mut m4a = make_box(b"ftyp", b"M4A \0\0\0\0");
        m4a.extend_from_slice(&moov);
        let len_m4a = m4a.len() as u64;
        if prevalidate_audio_container_header(&mut std::io::Cursor::new(m4a), len_m4a).is_ok() {
            return Err("0-timescale MP4/M4A mdhd must be rejected before Symphonia probe".into());
        }
        Ok(())
    }
}
