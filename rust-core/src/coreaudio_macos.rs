//! Native macOS Apple Silicon `CoreAudio` (`AudioToolbox.framework` `AudioQueue`) wait-free stereo
//! float32 output sink for Saker's Pure-Rust Hi-Fi Music Engine (`v1.5`).
//!
//! Architecture:
//! - Zero external crate dependencies: links macOS system `AudioToolbox.framework` directly.
//! - Real-time callback thread is **100% wait-free & allocation-free**: reads stereo `f32` frames
//!   from a lock-free `SpscRing<[f32; 2], 8192>` and writes straight into `AudioQueueBuffer.mAudioData`.
//! - Supports arbitrary native sample rates (44.1 / 48 / 88.2 / 96 / 176.4 / 192 kHz) so macOS
//!   `CoreAudio` + Saker's 32-Tap Kaiser Sinc NEON + 10-Band 64-bit PEQ + Crossfeed + DSD64/128/256 +
//!   24-Band FFT Spectrum work end-to-end on Apple Silicon.

use crate::ring_buffer::SpscRing;
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const K_AUDIO_FORMAT_LINEAR_PCM: u32 = 0x6C70_636D; // 'lpcm'
const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1 << 0;
const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;
const NUM_AQ_BUFFERS: usize = 3;
const COREAUDIO_RING_CAP: usize = 8192;

#[repr(C)]
#[allow(clippy::struct_field_names)]
#[derive(Clone, Copy)]
struct AudioStreamBasicDescription {
    m_sample_rate: f64,
    m_format_id: u32,
    m_format_flags: u32,
    m_bytes_per_packet: u32,
    m_frames_per_packet: u32,
    m_bytes_per_frame: u32,
    m_channels_per_frame: u32,
    m_bits_per_channel: u32,
    m_reserved: u32,
}

#[repr(C)]
#[allow(clippy::struct_field_names)]
struct AudioQueueBuffer {
    m_audio_data_bytes_capacity: u32,
    m_audio_data: *mut c_void,
    m_audio_data_byte_size: u32,
    m_user_data: *mut c_void,
    m_packet_description_capacity: u32,
    m_packet_descriptions: *mut c_void,
    m_packet_description_count: u32,
}

type AudioQueueRef = *mut c_void;
type AudioQueueBufferRef = *mut AudioQueueBuffer;
type OSStatus = i32;
type AudioQueueOutputCallback =
    unsafe extern "C" fn(*mut c_void, AudioQueueRef, AudioQueueBufferRef);

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioQueueNewOutput(
        in_format: *const AudioStreamBasicDescription,
        in_callback_proc: AudioQueueOutputCallback,
        in_user_data: *mut c_void,
        in_callback_run_loop: *mut c_void,
        in_callback_run_loop_mode: *mut c_void,
        in_flags: u32,
        out_aq: *mut AudioQueueRef,
    ) -> OSStatus;

    fn AudioQueueAllocateBuffer(
        in_aq: AudioQueueRef,
        in_buffer_byte_size: u32,
        out_buffer: *mut AudioQueueBufferRef,
    ) -> OSStatus;

    fn AudioQueueEnqueueBuffer(
        in_aq: AudioQueueRef,
        in_buffer: AudioQueueBufferRef,
        in_num_packet_descs: u32,
        in_packet_descs: *const c_void,
    ) -> OSStatus;

    fn AudioQueueStart(in_aq: AudioQueueRef, in_start_time: *const c_void) -> OSStatus;
    fn AudioQueueStop(in_aq: AudioQueueRef, in_immediate: u8) -> OSStatus;
    fn AudioQueueDispose(in_aq: AudioQueueRef, in_immediate: u8) -> OSStatus;
}

struct CoreAudioShared {
    ring: SpscRing<[f32; 2], COREAUDIO_RING_CAP>,
    stopping: AtomicBool,
    played_frames: AtomicU64,
    buffer_frames: usize,
}

/// Real-time `CoreAudio` callback executed on macOS's high-priority `AudioQueue` thread.
/// Strictly wait-free: zero heap allocations, zero locks, zero syscalls besides `AudioQueueEnqueueBuffer`.
unsafe extern "C" fn coreaudio_output_callback(
    in_user_data: *mut c_void,
    in_aq: AudioQueueRef,
    in_buffer: AudioQueueBufferRef,
) {
    if in_user_data.is_null() || in_aq.is_null() || in_buffer.is_null() {
        return;
    }
    // SAFETY: `in_user_data` is a valid `Arc<CoreAudioShared>` raw pointer kept alive until after
    // `AudioQueueDispose(queue, 1)` finishes in `CoreAudioSink::drop`.
    let shared = unsafe { &*in_user_data.cast::<CoreAudioShared>() };
    if shared.stopping.load(Ordering::Acquire) {
        return;
    }
    // SAFETY: `in_buffer` is an AudioQueue-owned `AudioQueueBuffer` with `m_audio_data` capacity
    // equal to `shared.buffer_frames * 2 * size_of::<f32>()` bytes (4-byte aligned float32 PCM).
    let buf_ref = unsafe { &mut *in_buffer };
    let cap_frames =
        (buf_ref.m_audio_data_bytes_capacity as usize) / (2 * std::mem::size_of::<f32>());
    let frames = shared.buffer_frames.min(cap_frames);
    if frames == 0 || buf_ref.m_audio_data.is_null() {
        return;
    }
    #[allow(clippy::cast_ptr_alignment)]
    // SAFETY: `m_audio_data` is allocated by CoreAudio for 32-bit float stereo PCM.
    let out =
        unsafe { std::slice::from_raw_parts_mut(buf_ref.m_audio_data.cast::<f32>(), frames * 2) };

    let mut popped = 0_usize;
    for i in 0..frames {
        if let Some([l, r]) = shared.ring.try_pop() {
            out[i * 2] = l;
            out[i * 2 + 1] = r;
            popped += 1;
        } else {
            out[i * 2] = 0.0;
            out[i * 2 + 1] = 0.0;
        }
    }
    if popped > 0 {
        shared
            .played_frames
            .fetch_add(popped as u64, Ordering::Relaxed);
    }
    buf_ref.m_audio_data_byte_size = (frames * 2 * std::mem::size_of::<f32>()) as u32;
    // SAFETY: Re-enqueues the filled AudioQueue buffer back into `in_aq`.
    unsafe {
        let _ = AudioQueueEnqueueBuffer(in_aq, in_buffer, 0, std::ptr::null());
    }
}

/// Native macOS `CoreAudio` float32 stereo output session.
pub struct CoreAudioSink {
    queue: AudioQueueRef,
    shared: Arc<CoreAudioShared>,
    user_data_raw: *const CoreAudioShared,
    pub device_rate: u32,
    pub source_rate_bound: u32,
}

// SAFETY: `CoreAudioSink` owns its `AudioQueueRef` exclusively on the audio render thread and
// releases it synchronously in `Drop` via `AudioQueueStop` + `AudioQueueDispose`.
unsafe impl Send for CoreAudioSink {}

impl CoreAudioSink {
    /// Opens a live macOS `CoreAudio` `AudioQueue` output at `sample_rate` Hz stereo float32
    /// (or 48 kHz macOS system mix rate in shared mode so Saker's 32-Tap Kaiser Sinc NEON
    /// resampler handles 96/192 kHz cleanly across `AirPods`, built-in speakers, and virtual audio).
    /// Returns `None` gracefully on headless hosts without an active audio output device.
    #[must_use]
    pub fn open(sample_rate: u32, exclusive: bool) -> Option<Self> {
        let target_rate = if exclusive {
            sample_rate.clamp(8_000, 384_000)
        } else {
            48_000
        };
        Self::open_exact_rate(target_rate, sample_rate).or_else(|| {
            (target_rate != 48_000)
                .then(|| Self::open_exact_rate(48_000, sample_rate))
                .flatten()
        })
    }

    fn open_exact_rate(rate: u32, source_rate_bound: u32) -> Option<Self> {
        let rate = rate.clamp(8_000, 384_000);
        let buffer_frames = ((rate as usize) / 100).clamp(256, 2048); // ~10 ms per buffer
        let buffer_bytes = (buffer_frames * 2 * std::mem::size_of::<f32>()) as u32;

        let shared = Arc::new(CoreAudioShared {
            ring: SpscRing::new(),
            stopping: AtomicBool::new(false),
            played_frames: AtomicU64::new(0),
            buffer_frames,
        });
        let user_data_raw = Arc::into_raw(Arc::clone(&shared));

        let asbd = AudioStreamBasicDescription {
            m_sample_rate: f64::from(rate),
            m_format_id: K_AUDIO_FORMAT_LINEAR_PCM,
            m_format_flags: K_AUDIO_FORMAT_FLAG_IS_FLOAT | K_AUDIO_FORMAT_FLAG_IS_PACKED,
            m_bytes_per_packet: 8,
            m_frames_per_packet: 1,
            m_bytes_per_frame: 8,
            m_channels_per_frame: 2,
            m_bits_per_channel: 32,
            m_reserved: 0,
        };

        let mut queue: AudioQueueRef = std::ptr::null_mut();
        // SAFETY: `asbd` is a valid stack `AudioStreamBasicDescription`; `user_data_raw` is an
        // owned `Arc` reference reclaimed strictly after `AudioQueueDispose`.
        let status = unsafe {
            AudioQueueNewOutput(
                &raw const asbd,
                coreaudio_output_callback,
                user_data_raw.cast_mut().cast::<c_void>(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                &raw mut queue,
            )
        };
        if status != 0 || queue.is_null() {
            // SAFETY: Queue creation failed so callback can never fire; reclaim `Arc`.
            unsafe {
                drop(Arc::from_raw(user_data_raw));
            }
            return None;
        }

        // Prime 3 silent buffers so AudioQueueStart begins smoothly without initial click.
        for _ in 0..NUM_AQ_BUFFERS {
            let mut buf: AudioQueueBufferRef = std::ptr::null_mut();
            // SAFETY: `queue` is valid; allocates a `buffer_bytes`-sized AudioQueue buffer.
            let alloc_st = unsafe { AudioQueueAllocateBuffer(queue, buffer_bytes, &raw mut buf) };
            if alloc_st != 0 || buf.is_null() {
                // SAFETY: Disposes queue synchronously before reclaiming `user_data_raw`.
                unsafe {
                    let _ = AudioQueueDispose(queue, 1);
                    drop(Arc::from_raw(user_data_raw));
                }
                return None;
            }
            // SAFETY: Zero-fills newly allocated buffer before enqueueing.
            unsafe {
                let b = &mut *buf;
                if !b.m_audio_data.is_null() {
                    std::ptr::write_bytes(b.m_audio_data.cast::<u8>(), 0, buffer_bytes as usize);
                }
                b.m_audio_data_byte_size = buffer_bytes;
                let _ = AudioQueueEnqueueBuffer(queue, buf, 0, std::ptr::null());
            }
        }

        // SAFETY: Starts real-time AudioQueue playback on default macOS output device.
        let start_st = unsafe { AudioQueueStart(queue, std::ptr::null()) };
        if start_st != 0 {
            // SAFETY: Synchronous immediate dispose ensures no callback runs after reclaim.
            unsafe {
                let _ = AudioQueueDispose(queue, 1);
                drop(Arc::from_raw(user_data_raw));
            }
            return None;
        }

        Some(Self {
            queue,
            shared,
            user_data_raw,
            device_rate: rate,
            source_rate_bound,
        })
    }

    /// Number of stereo frames that can currently be pushed into the `CoreAudio` ring without blocking.
    #[inline]
    #[must_use]
    pub fn available_write_frames(&self) -> usize {
        // Keep ~30 ms target fill (3 * buffer_frames) for ultra-low seek latency (< 30 ms).
        let target = (self.shared.buffer_frames * 3).min(COREAUDIO_RING_CAP - 1);
        target.saturating_sub(self.shared.ring.len())
    }

    /// Pushes interleaved stereo `[f32; 2]` frames into the wait-free `CoreAudio` ring.
    #[inline]
    #[must_use]
    pub fn push_stereo_frames(&self, frames: &[[f32; 2]]) -> usize {
        self.shared.ring.push_slice(frames)
    }

    /// Approximate queued hardware latency in seconds (ring fill + 1.5 active `AudioQueue` buffers).
    #[inline]
    #[must_use]
    pub fn queued_latency_secs(&self) -> f64 {
        let queued = self.shared.ring.len() + (self.shared.buffer_frames * 3) / 2;
        queued as f64 / f64::from(self.device_rate.max(8_000))
    }
}

impl Drop for CoreAudioSink {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
        // SAFETY: `AudioQueueStop(queue, 1)` + `AudioQueueDispose(queue, 1)` synchronously halt
        // all real-time callbacks before reclaiming the `Arc<CoreAudioShared>` raw pointer.
        unsafe {
            let _ = AudioQueueStop(self.queue, 1);
            let _ = AudioQueueDispose(self.queue, 1);
            drop(Arc::from_raw(self.user_data_raw));
        }
    }
}
