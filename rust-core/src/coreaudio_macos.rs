//! Native macOS Apple Silicon `CoreAudio` (`AudioToolbox.framework` `AudioQueue` +
//! `CoreAudio.framework` HAL) wait-free stereo float32 output sink for Saker's Pure-Rust
//! Hi-Fi Music Engine (`v1.5`).
//!
//! Architecture:
//! - Zero external crate dependencies: links macOS system `AudioToolbox` + `CoreAudio` directly.
//! - Real-time callback thread is **100% wait-free & allocation-free**: reads stereo `f32` frames
//!   from a lock-free `SpscRing<[f32; 2], 8192>` and writes straight into `AudioQueueBuffer.mAudioData`.
//! - **USB DAC Exclusive / Auto Sample-Rate Mode**: queries hardware supported nominal sample rates
//!   (`44.1 / 48 / 88.2 / 96 / 176.4 / 192 / 384 kHz`), switches the DAC clock to match the track's
//!   exact sample rate (enabling Saker's **0-instruction Bit-Exact 1:1 Passthrough**), optionally
//!   acquires `kAudioDevicePropertyHogMode` exclusive ownership, and **restores** both Hog Mode and
//!   original system sample rate deterministically in `Drop`.

use crate::ring_buffer::SpscRing;
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

const K_AUDIO_FORMAT_LINEAR_PCM: u32 = 0x6C70_636D; // 'lpcm'
const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1 << 0;
const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;
const NUM_AQ_BUFFERS: usize = 3;
const COREAUDIO_RING_CAP: usize = 8192;

// CoreAudio HAL property selectors & scopes (`<CoreAudio/AudioHardware.h>`)
type AudioObjectID = u32;
const K_AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectID = 1;
const K_AUDIO_OBJECT_UNKNOWN: AudioObjectID = 0;
const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = 0x676C_6F62; // 'glob'
const K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT: u32 = 0x6F75_7470; // 'outp'
const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
const K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE: u32 = 0x644F_7574; // 'dOut'
const K_AUDIO_DEVICE_PROPERTY_HOG_MODE: u32 = 0x6F69_6E6B; // 'oink'
const K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE: u32 = 0x6E73_7274; // 'nsrt'
const K_AUDIO_DEVICE_PROPERTY_AVAILABLE_NOMINAL_SAMPLE_RATES: u32 = 0x6E73_7223; // 'nsr#'

#[repr(C)]
#[allow(clippy::struct_field_names)]
#[derive(Clone, Copy)]
struct AudioObjectPropertyAddress {
    m_selector: u32,
    m_scope: u32,
    m_element: u32,
}

#[repr(C)]
#[allow(clippy::struct_field_names)]
#[derive(Clone, Copy)]
pub struct AudioValueRange {
    pub m_minimum: f64,
    pub m_maximum: f64,
}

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

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        in_object_id: AudioObjectID,
        in_address: *const AudioObjectPropertyAddress,
        in_qualifier_data_size: u32,
        in_qualifier_data: *const c_void,
        out_data_size: *mut u32,
    ) -> OSStatus;

    fn AudioObjectGetPropertyData(
        in_object_id: AudioObjectID,
        in_address: *const AudioObjectPropertyAddress,
        in_qualifier_data_size: u32,
        in_qualifier_data: *const c_void,
        io_data_size: *mut u32,
        out_data: *mut c_void,
    ) -> OSStatus;

    fn AudioObjectSetPropertyData(
        in_object_id: AudioObjectID,
        in_address: *const AudioObjectPropertyAddress,
        in_qualifier_data_size: u32,
        in_qualifier_data: *const c_void,
        in_data_size: u32,
        in_data: *const c_void,
    ) -> OSStatus;

    fn AudioObjectIsPropertySettable(
        in_object_id: AudioObjectID,
        in_address: *const AudioObjectPropertyAddress,
        out_is_settable: *mut u8,
    ) -> OSStatus;
}

/// Selects the optimal DAC hardware sample rate from `CoreAudio` HAL `AudioValueRange` entries.
/// Prefers an exact `1:1` match (0-instruction Bit-Exact passthrough), then `2×` integer multiple,
/// then falls back to `fallback_rate`.
#[must_use]
pub fn pick_best_hardware_rate(
    source_rate: u32,
    ranges: &[AudioValueRange],
    fallback_rate: u32,
) -> u32 {
    let target = f64::from(source_rate.clamp(8_000, 384_000));
    let supports = |r: f64| -> bool {
        ranges
            .iter()
            .any(|rng| r + 1.0 >= rng.m_minimum && r - 1.0 <= rng.m_maximum)
    };
    if supports(target) {
        return target.round() as u32;
    }
    if target * 2.0 <= 384_000.0 && supports(target * 2.0) {
        return (target * 2.0).round() as u32;
    }
    // Prefer the lowest supported hardware rate >= source rate so ultrasonic bandwidth is preserved.
    for &std_rate in &[
        44_100.0_f64,
        48_000.0,
        88_200.0,
        96_000.0,
        176_400.0,
        192_000.0,
        352_800.0,
        384_000.0,
    ] {
        if std_rate >= target && supports(std_rate) {
            return std_rate as u32;
        }
    }
    if target * 0.5 >= 44_100.0 && supports(target * 0.5) {
        return (target * 0.5).round() as u32;
    }
    fallback_rate.clamp(8_000, 384_000)
}

/// RAII `CoreAudio` HAL session that switches the default output device's hardware sample rate
/// and optionally acquires exclusive Hog Mode (`kAudioDevicePropertyHogMode`), restoring both
/// automatically on `Drop`.
struct CoreAudioHalGuard {
    device_id: AudioObjectID,
    original_rate: f64,
    rate_changed: bool,
    hog_acquired: bool,
    active_rate: u32,
}

impl CoreAudioHalGuard {
    fn default_output_device() -> Option<AudioObjectID> {
        let addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut dev_id: AudioObjectID = K_AUDIO_OBJECT_UNKNOWN;
        let mut size = std::mem::size_of::<AudioObjectID>() as u32;
        // SAFETY: Queries system default output AudioDeviceID into stack local `dev_id`.
        let st = unsafe {
            AudioObjectGetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &raw const addr,
                0,
                std::ptr::null(),
                &raw mut size,
                (&raw mut dev_id).cast::<c_void>(),
            )
        };
        (st == 0 && dev_id != K_AUDIO_OBJECT_UNKNOWN).then_some(dev_id)
    }

    fn read_nominal_rate(device_id: AudioObjectID) -> Option<f64> {
        let addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut rate = 0.0_f64;
        let mut size = std::mem::size_of::<f64>() as u32;
        // SAFETY: Queries nominal hardware sample rate (`f64`) from valid `device_id`.
        let st = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                &raw const addr,
                0,
                std::ptr::null(),
                &raw mut size,
                (&raw mut rate).cast::<c_void>(),
            )
        };
        (st == 0 && (8_000.0..=768_000.0).contains(&rate)).then_some(rate)
    }

    fn read_supported_rates(device_id: AudioObjectID) -> Vec<AudioValueRange> {
        let addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_DEVICE_PROPERTY_AVAILABLE_NOMINAL_SAMPLE_RATES,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut byte_size = 0_u32;
        // SAFETY: Queries required byte size for `AudioValueRange` array.
        let st = unsafe {
            AudioObjectGetPropertyDataSize(
                device_id,
                &raw const addr,
                0,
                std::ptr::null(),
                &raw mut byte_size,
            )
        };
        if st != 0 || byte_size == 0 {
            return Vec::new();
        }
        let count = (byte_size as usize) / std::mem::size_of::<AudioValueRange>();
        if count == 0 || count > 256 {
            return Vec::new();
        }
        let mut ranges = vec![
            AudioValueRange {
                m_minimum: 0.0,
                m_maximum: 0.0,
            };
            count
        ];
        let mut io_size = (count * std::mem::size_of::<AudioValueRange>()) as u32;
        // SAFETY: `ranges` holds `count` `AudioValueRange` elements matching `io_size`.
        let st2 = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                &raw const addr,
                0,
                std::ptr::null(),
                &raw mut io_size,
                ranges.as_mut_ptr().cast::<c_void>(),
            )
        };
        if st2 != 0 {
            return Vec::new();
        }
        let actual = (io_size as usize) / std::mem::size_of::<AudioValueRange>();
        ranges.truncate(actual);
        ranges
    }

    fn acquire_exclusive_and_rate(source_rate: u32) -> Option<Self> {
        let device_id = Self::default_output_device()?;
        let original_rate = Self::read_nominal_rate(device_id).unwrap_or(48_000.0);
        let ranges = Self::read_supported_rates(device_id);
        let best_rate = pick_best_hardware_rate(source_rate, &ranges, original_rate.round() as u32);

        let mut rate_changed = false;
        let mut active_rate = original_rate.round() as u32;

        if (f64::from(best_rate) - original_rate).abs() > 1.0 {
            let addr = AudioObjectPropertyAddress {
                m_selector: K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE,
                m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
                m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
            };
            let mut settable = 0_u8;
            // SAFETY: Checks whether hardware sample rate can be switched programmatically.
            let q = unsafe {
                AudioObjectIsPropertySettable(device_id, &raw const addr, &raw mut settable)
            };
            if q == 0 && settable != 0 {
                let target_f64 = f64::from(best_rate);
                // SAFETY: Switches DAC hardware nominal sample rate to `target_f64`.
                let set_st = unsafe {
                    AudioObjectSetPropertyData(
                        device_id,
                        &raw const addr,
                        0,
                        std::ptr::null(),
                        std::mem::size_of::<f64>() as u32,
                        (&raw const target_f64).cast::<c_void>(),
                    )
                };
                if set_st == 0 {
                    // Wait briefly (up to 120ms) for USB DAC PLL clock lock
                    for _ in 0..12 {
                        if let Some(cur) = Self::read_nominal_rate(device_id)
                            && (cur - target_f64).abs() <= 1.0
                        {
                            active_rate = best_rate;
                            rate_changed = true;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    if !rate_changed && let Some(cur) = Self::read_nominal_rate(device_id) {
                        active_rate = cur.round() as u32;
                        rate_changed = (cur - original_rate).abs() > 1.0;
                    }
                }
            }
        }

        // Attempt CoreAudio HAL Hog Mode (exclusive hardware DAC ownership for our PID)
        let mut hog_acquired = false;
        let hog_addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_DEVICE_PROPERTY_HOG_MODE,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut hog_settable = 0_u8;
        // SAFETY: Queries whether output device supports exclusive Hog Mode.
        let hq = unsafe {
            AudioObjectIsPropertySettable(device_id, &raw const hog_addr, &raw mut hog_settable)
        };
        if hq == 0 && hog_settable != 0 {
            let pid: i32 = std::process::id() as i32;
            // SAFETY: Claims exclusive HAL Hog Mode for current process `pid`.
            let hs = unsafe {
                AudioObjectSetPropertyData(
                    device_id,
                    &raw const hog_addr,
                    0,
                    std::ptr::null(),
                    std::mem::size_of::<i32>() as u32,
                    (&raw const pid).cast::<c_void>(),
                )
            };
            if hs == 0 {
                hog_acquired = true;
            }
        }

        Some(Self {
            device_id,
            original_rate,
            rate_changed,
            hog_acquired,
            active_rate: active_rate.clamp(8_000, 384_000),
        })
    }

    fn release_hog_only(&mut self) {
        if self.hog_acquired {
            let hog_addr = AudioObjectPropertyAddress {
                m_selector: K_AUDIO_DEVICE_PROPERTY_HOG_MODE,
                m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT,
                m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
            };
            let release_pid: i32 = -1;
            // SAFETY: Releases exclusive HAL Hog Mode (`pid = -1`).
            unsafe {
                let _ = AudioObjectSetPropertyData(
                    self.device_id,
                    &raw const hog_addr,
                    0,
                    std::ptr::null(),
                    std::mem::size_of::<i32>() as u32,
                    (&raw const release_pid).cast::<c_void>(),
                );
            }
            self.hog_acquired = false;
        }
    }
}

impl Drop for CoreAudioHalGuard {
    fn drop(&mut self) {
        self.release_hog_only();
        if self.rate_changed {
            let addr = AudioObjectPropertyAddress {
                m_selector: K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE,
                m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
                m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
            };
            let orig = self.original_rate;
            // SAFETY: Restores original system nominal sample rate upon stop/exit.
            unsafe {
                let _ = AudioObjectSetPropertyData(
                    self.device_id,
                    &raw const addr,
                    0,
                    std::ptr::null(),
                    std::mem::size_of::<f64>() as u32,
                    (&raw const orig).cast::<c_void>(),
                );
            }
        }
    }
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
    hal_guard: Option<CoreAudioHalGuard>,
    pub device_rate: u32,
    pub source_rate_bound: u32,
    pub exclusive_active: bool,
}

// SAFETY: `CoreAudioSink` owns its `AudioQueueRef` exclusively on the audio render thread and
// releases it synchronously in `Drop` via `AudioQueueStop` + `AudioQueueDispose`.
unsafe impl Send for CoreAudioSink {}

impl CoreAudioSink {
    /// Opens a live macOS `CoreAudio` output session.
    /// - When `exclusive == true`: queries `CoreAudio` HAL supported hardware rates, switches the
    ///   USB DAC / audio interface clock to match `sample_rate` (enabling 0-instruction 1:1
    ///   Bit-Exact passthrough), and requests HAL Hog Mode with automatic fallback if unsupported.
    /// - When `exclusive == false`: opens at the current system output rate (typically 48 kHz)
    ///   so Saker's 32-Tap Kaiser Sinc NEON resampler handles 96/192 kHz cleanly across `AirPods`,
    ///   built-in speakers, and Bluetooth.
    /// - Returns `None` gracefully on headless hosts without an active audio output device.
    #[must_use]
    pub fn open(sample_rate: u32, exclusive: bool) -> Option<Self> {
        if exclusive
            && let Some(mut hal) = CoreAudioHalGuard::acquire_exclusive_and_rate(sample_rate)
        {
            let hw_rate = hal.active_rate;
            let hog_on = hal.hog_acquired;
            if let Some(mut sink) = Self::open_exact_rate(hw_rate, sample_rate) {
                sink.exclusive_active = hog_on || (hw_rate == sample_rate);
                sink.hal_guard = Some(hal);
                return Some(sink);
            }
            // Some USB/BT devices reject AudioQueue while Hog Mode is held; release Hog
            // while preserving the hardware sample-rate switch and retry cleanly.
            if hal.hog_acquired {
                hal.release_hog_only();
                if let Some(mut sink) = Self::open_exact_rate(hw_rate, sample_rate) {
                    sink.exclusive_active = hw_rate == sample_rate;
                    sink.hal_guard = Some(hal);
                    return Some(sink);
                }
            }
        }
        Self::open_exact_rate(48_000, sample_rate)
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
            hal_guard: None,
            device_rate: rate,
            source_rate_bound,
            exclusive_active: false,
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
        // `_hal_guard` drops immediately afterward to release Hog Mode & restore hardware sample rate.
        unsafe {
            let _ = AudioQueueStop(self.queue, 1);
            let _ = AudioQueueDispose(self.queue, 1);
            drop(Arc::from_raw(self.user_data_raw));
        }
        drop(self.hal_guard.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hal_hardware_rate_selector_prefers_bit_exact() -> Result<(), &'static str> {
        let dac_ranges = [
            AudioValueRange {
                m_minimum: 44_100.0,
                m_maximum: 44_100.0,
            },
            AudioValueRange {
                m_minimum: 48_000.0,
                m_maximum: 48_000.0,
            },
            AudioValueRange {
                m_minimum: 96_000.0,
                m_maximum: 96_000.0,
            },
            AudioValueRange {
                m_minimum: 192_000.0,
                m_maximum: 192_000.0,
            },
        ];
        if pick_best_hardware_rate(96_000, &dac_ranges, 48_000) != 96_000 {
            return Err("Expected exact 1:1 96kHz hardware lock");
        }
        if pick_best_hardware_rate(44_100, &dac_ranges, 48_000) != 44_100 {
            return Err("Expected exact 1:1 44.1kHz hardware lock");
        }
        // 88.2kHz not listed -> 2x multiple (176.4kHz) not listed -> nearest >= standard (96kHz)
        if pick_best_hardware_rate(88_200, &dac_ranges, 48_000) != 96_000 {
            return Err("Expected graceful fallback to 96kHz");
        }
        Ok(())
    }
}
