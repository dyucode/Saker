//! Native macOS Apple Silicon `CoreAudio` (`AudioToolbox.framework` `AudioUnit` AUHAL +
//! `AudioQueue` fallback + `CoreAudio.framework` HAL) wait-free stereo float32 output kernel
//! for Saker's Pure-Rust Hi-Fi Music Engine.
//!
//! Architecture:
//! - Zero external crate dependencies: links macOS system `AudioToolbox` + `CoreAudio` directly.
//! - Primary path uses Apple's low-level **`AudioUnit` (`kAudioUnitSubType_HALOutput` / `DefaultOutput`)**
//!   real-time pull render callback (`AURenderCallback`) fed directly from our cache-line-padded
//!   lock-free `SpscRing<[f32; 2], 8192>` with zero intermediate user-space buffer copies.
//! - Real-time callback thread is **100% wait-free & allocation-free**: handles variable frame
//!   counts (`inNumberFrames`), supports both interleaved and planar `CoreAudio` `AudioBufferList`
//!   layouts, zero-fills underruns, and tracks underrun frames atomically.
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
const K_AUDIO_FORMAT_FLAG_IS_SIGNED_INTEGER: u32 = 1 << 2;
const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;
const K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED: u32 = 1 << 5;
const NUM_AQ_BUFFERS: usize = 3;
const COREAUDIO_RING_CAP: usize = 32768;

// Apple AudioUnit (`<AudioToolbox/AUComponent.h>` & `<AudioToolbox/AudioUnitProperties.h>`)
const K_AUDIO_UNIT_TYPE_OUTPUT: u32 = 0x6175_6F75; // 'auou'
const K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT: u32 = 0x6168_616C; // 'ahal'
const K_AUDIO_UNIT_SUBTYPE_DEFAULT_OUTPUT: u32 = 0x6465_6620; // 'def '
const K_AUDIO_UNIT_MANUFACTURER_APPLE: u32 = 0x6170_706C; // 'appl'
const K_AUDIO_UNIT_SCOPE_GLOBAL: u32 = 0;
const K_AUDIO_UNIT_SCOPE_INPUT: u32 = 1;
const K_AUDIO_UNIT_SCOPE_OUTPUT: u32 = 2;
const K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT: u32 = 8;
const K_AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK: u32 = 23;
const K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE: u32 = 2000;
const K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO: u32 = 2003;

// CoreAudio HAL property selectors & scopes (`<CoreAudio/AudioHardware.h>`)
type AudioObjectID = u32;
const K_AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectID = 1;
const K_AUDIO_OBJECT_UNKNOWN: AudioObjectID = 0;
const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = 0x676C_6F62; // 'glob'
const K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT: u32 = 0x6F75_7470; // 'outp'
const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
const K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE: u32 = 0x644F_7574; // 'dOut'
const K_AUDIO_DEVICE_PROPERTY_DEVICE_IS_ALIVE: u32 = 0x6C69_766E; // 'livn'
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
type AudioComponent = *mut c_void;
type AudioUnit = *mut c_void;
type OSStatus = i32;
type AudioQueueOutputCallback =
    unsafe extern "C" fn(*mut c_void, AudioQueueRef, AudioQueueBufferRef);

#[repr(C)]
#[allow(clippy::struct_field_names)]
#[derive(Clone, Copy)]
struct AudioComponentDescription {
    component_type: u32,
    component_sub_type: u32,
    component_manufacturer: u32,
    component_flags: u32,
    component_flags_mask: u32,
}

#[repr(C)]
#[allow(clippy::struct_field_names)]
struct AudioBuffer {
    m_number_channels: u32,
    m_data_byte_size: u32,
    m_data: *mut c_void,
}

#[repr(C)]
struct AudioBufferList {
    m_number_buffers: u32,
    m_buffers: [AudioBuffer; 1],
}

type AURenderCallback = unsafe extern "C" fn(
    in_ref_con: *mut c_void,
    io_action_flags: *mut u32,
    in_time_stamp: *const c_void,
    in_bus_number: u32,
    in_number_frames: u32,
    io_data: *mut AudioBufferList,
) -> OSStatus;

#[repr(C)]
struct AURenderCallbackStruct {
    input_proc: AURenderCallback,
    input_proc_ref_con: *mut c_void,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentFindNext(
        in_component: AudioComponent,
        in_desc: *const AudioComponentDescription,
    ) -> AudioComponent;
    fn AudioComponentInstanceNew(
        in_component: AudioComponent,
        out_instance: *mut AudioUnit,
    ) -> OSStatus;
    fn AudioComponentInstanceDispose(in_instance: AudioUnit) -> OSStatus;
    fn AudioUnitSetProperty(
        in_unit: AudioUnit,
        in_id: u32,
        in_scope: u32,
        in_element: u32,
        in_data: *const c_void,
        in_data_size: u32,
    ) -> OSStatus;
    fn AudioUnitGetProperty(
        in_unit: AudioUnit,
        in_id: u32,
        in_scope: u32,
        in_element: u32,
        out_data: *mut c_void,
        io_data_size: *mut u32,
    ) -> OSStatus;
    fn AudioUnitInitialize(in_unit: AudioUnit) -> OSStatus;
    fn AudioUnitUninitialize(in_unit: AudioUnit) -> OSStatus;
    fn AudioOutputUnitStart(ci: AudioUnit) -> OSStatus;
    fn AudioOutputUnitStop(ci: AudioUnit) -> OSStatus;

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

/// Queries the current macOS system default audio output device ID (`AudioObjectID`).
#[must_use]
pub fn default_output_device_id() -> Option<u32> {
    CoreAudioHalGuard::default_output_device()
}

/// Checks whether `CoreAudio` output device `device_id` natively advertises `dop_rate` (176.4 / 352.8 kHz)
/// required for bit-exact `DoP` v1.1 (DSD over PCM) transport.
#[must_use]
pub fn device_supports_dop_rate(device_id: u32, dop_rate: u32) -> bool {
    let ranges = CoreAudioHalGuard::read_supported_rates(device_id);
    let target = f64::from(dop_rate);
    ranges
        .iter()
        .any(|r| target >= r.m_minimum - 1.0 && target <= r.m_maximum + 1.0)
}

/// Returns `true` if `device_id` is still connected and alive in `CoreAudio` HAL.
#[must_use]
pub fn is_output_device_alive(device_id: u32) -> bool {
    if device_id == K_AUDIO_OBJECT_UNKNOWN {
        return false;
    }
    let addr = AudioObjectPropertyAddress {
        m_selector: K_AUDIO_DEVICE_PROPERTY_DEVICE_IS_ALIVE,
        m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
        m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
    };
    let mut alive: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: Queries `kAudioDevicePropertyDeviceIsAlive` (`UInt32`) into stack local `alive`.
    let st = unsafe {
        AudioObjectGetPropertyData(
            device_id,
            &raw const addr,
            0,
            std::ptr::null(),
            &raw mut size,
            (&raw mut alive).cast::<c_void>(),
        )
    };
    st == 0 && alive != 0
}

/// Restores all recorded pre-session hardware nominal sample rates and waits briefly for PLL lock.
pub fn restore_baseline_rates(baselines: &mut Vec<(u32, f64)>) {
    let addr = AudioObjectPropertyAddress {
        m_selector: K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE,
        m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
        m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
    };
    for (dev_id, orig_rate) in baselines.drain(..) {
        if dev_id == K_AUDIO_OBJECT_UNKNOWN || !(8_000.0..=768_000.0).contains(&orig_rate) {
            continue;
        }
        if let Some(cur) = CoreAudioHalGuard::read_nominal_rate(dev_id)
            && (cur - orig_rate).abs() <= 1.0
        {
            continue;
        }
        // SAFETY: Restores original pre-session nominal sample rate on `dev_id`.
        let st = unsafe {
            AudioObjectSetPropertyData(
                dev_id,
                &raw const addr,
                0,
                std::ptr::null(),
                std::mem::size_of::<f64>() as u32,
                (&raw const orig_rate).cast::<c_void>(),
            )
        };
        if st == 0 {
            for _ in 0..50 {
                if let Some(cur) = CoreAudioHalGuard::read_nominal_rate(dev_id)
                    && (cur - orig_rate).abs() <= 1.0
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// RAII `CoreAudio` HAL session that switches the default output device's hardware sample rate
/// and optionally acquires exclusive Hog Mode (`kAudioDevicePropertyHogMode`), releasing Hog Mode
/// automatically on `Drop` (and restoring `original_rate` if standalone).
struct CoreAudioHalGuard {
    device_id: AudioObjectID,
    original_rate: f64,
    rate_changed: bool,
    restore_rate_on_drop: bool,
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

    fn acquire_exclusive_and_rate(
        source_rate: u32,
        baselines: Option<&mut Vec<(AudioObjectID, f64)>>,
    ) -> Option<Self> {
        let device_id = Self::default_output_device()?;
        let current_rate = Self::read_nominal_rate(device_id).unwrap_or(48_000.0);
        let restore_rate_on_drop = baselines.is_none();
        let original_rate = if let Some(table) = baselines {
            if let Some(&(_, saved)) = table.iter().find(|&&(id, _)| id == device_id) {
                saved
            } else {
                table.push((device_id, current_rate));
                current_rate
            }
        } else {
            current_rate
        };
        let ranges = Self::read_supported_rates(device_id);
        let best_rate = pick_best_hardware_rate(source_rate, &ranges, current_rate.round() as u32);

        let mut rate_changed = false;
        let mut active_rate = current_rate.round() as u32;

        if (f64::from(best_rate) - current_rate).abs() > 1.0 {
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
                    // Wait up to 500ms (early-exit on lock) for Apple Silicon / USB XMOS DAC PLL clock lock
                    for _ in 0..50 {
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
            restore_rate_on_drop,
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
        if self.restore_rate_on_drop && self.rate_changed {
            let mut single = vec![(self.device_id, self.original_rate)];
            restore_baseline_rates(&mut single);
        }
    }
}

struct CoreAudioShared {
    ring: SpscRing<[f32; 2], COREAUDIO_RING_CAP>,
    dop_ring: Option<Box<SpscRing<[i32; 2], COREAUDIO_RING_CAP>>>,
    dop_silence_toggle: AtomicBool,
    stopping: AtomicBool,
    paused: AtomicBool,
    played_frames: AtomicU64,
    underrun_frames: AtomicU64,
    buffer_frames: usize,
}

/// Real-time Apple `AudioUnit` (`AUHAL`) pull callback for **Bit-Exact 24-bit Integer `DoP` v1.1**
/// (DSD over PCM, left-aligned in 32-bit signed integer LPCM).
/// Strictly wait-free & allocation-free; outputs alternating DSD silence (`0x05_6969_00` /
/// `0xFA_6969_00`) on pause or underrun so the USB DAC never loses DSD clock lock or clicks.
unsafe extern "C" fn auhal_dop_render_callback(
    in_ref_con: *mut c_void,
    _io_action_flags: *mut u32,
    _in_time_stamp: *const c_void,
    _in_bus_number: u32,
    in_number_frames: u32,
    io_data: *mut AudioBufferList,
) -> OSStatus {
    if in_ref_con.is_null() || io_data.is_null() || in_number_frames == 0 {
        return 0;
    }
    // SAFETY: `in_ref_con` is kept alive until after `AudioOutputUnitStop` + `AudioComponentInstanceDispose`.
    let shared = unsafe { &*in_ref_con.cast::<CoreAudioShared>() };
    let Some(ref dop_ring) = shared.dop_ring else {
        return 0;
    };
    // SAFETY: `io_data` points to CoreAudio's valid `AudioBufferList` for this render cycle.
    let abl = unsafe { &mut *io_data };
    if abl.m_number_buffers == 0 {
        return 0;
    }
    let b0 = &mut abl.m_buffers[0];
    let ch = (b0.m_number_channels as usize).max(1);
    let max_f = (b0.m_data_byte_size as usize) / (ch * std::mem::size_of::<i32>());
    let n = (in_number_frames as usize).min(max_f);
    if n == 0 || b0.m_data.is_null() {
        return 0;
    }
    #[allow(clippy::cast_ptr_alignment)]
    // SAFETY: CoreAudio provides 4-byte aligned 32-bit signed integer LPCM buffer.
    let out = unsafe { std::slice::from_raw_parts_mut(b0.m_data.cast::<i32>(), n * ch) };
    let stopping = shared.stopping.load(Ordering::Acquire);
    let mut toggle = shared.dop_silence_toggle.load(Ordering::Relaxed);
    let mut popped = 0_usize;
    let mut underruns = 0_u64;

    for i in 0..n {
        let base = i * ch;
        // Unified single marker phase across ALL emitted frames (both payload and silence) so an
        // odd-frame underrun can NEVER break the 0x05 / 0xFA DoP v1.1 alternation on a USB DAC!
        let marker: u32 = if toggle { 0xFA } else { 0x05 };
        toggle = !toggle;
        if !stopping && let Some([l24, r24]) = dop_ring.try_pop() {
            let l_word = (((marker << 16) | ((l24 as u32) & 0xFFFF)) << 8) as i32;
            let r_word = (((marker << 16) | ((r24 as u32) & 0xFFFF)) << 8) as i32;
            out[base] = l_word;
            if ch >= 2 {
                out[base + 1] = r_word;
                for extra in 2..ch {
                    out[base + extra] = 0;
                }
            }
            popped += 1;
        } else {
            let silence_word = (((marker << 16) | 0x6969) << 8) as i32;
            out[base] = silence_word;
            if ch >= 2 {
                out[base + 1] = silence_word;
                for extra in 2..ch {
                    out[base + extra] = 0;
                }
            }
            if !stopping {
                underruns += 1;
            }
        }
    }
    shared.dop_silence_toggle.store(toggle, Ordering::Relaxed);
    let prev_played = shared
        .played_frames
        .fetch_add(popped as u64, Ordering::Relaxed);
    if underruns > 0 && !shared.paused.load(Ordering::Relaxed) && (popped > 0 || prev_played > 0) {
        shared
            .underrun_frames
            .fetch_add(underruns, Ordering::Relaxed);
    }
    0
}

/// Real-time Apple `AudioUnit` (`AUHAL`) pull callback executed on `CoreAudio`'s HAL IO thread.
/// Strictly wait-free & allocation-free: supports variable `in_number_frames` and both interleaved
/// (`1` buffer × `2` ch) and non-interleaved (`2` buffers × `1` ch) float32 `AudioBufferList`s.
unsafe extern "C" fn auhal_render_callback(
    in_ref_con: *mut c_void,
    _io_action_flags: *mut u32,
    _in_time_stamp: *const c_void,
    _in_bus_number: u32,
    in_number_frames: u32,
    io_data: *mut AudioBufferList,
) -> OSStatus {
    if in_ref_con.is_null() || io_data.is_null() || in_number_frames == 0 {
        return 0;
    }
    // SAFETY: `in_ref_con` is kept alive until after `AudioOutputUnitStop` + `AudioComponentInstanceDispose`.
    let shared = unsafe { &*in_ref_con.cast::<CoreAudioShared>() };
    // SAFETY: `io_data` points to CoreAudio's valid `AudioBufferList` for this render cycle.
    let abl = unsafe { &mut *io_data };
    let num_bufs = abl.m_number_buffers as usize;
    if num_bufs == 0 {
        return 0;
    }
    let frames = in_number_frames as usize;
    let stopping = shared.stopping.load(Ordering::Acquire);

    if num_bufs == 1 {
        let b0 = &mut abl.m_buffers[0];
        let ch = (b0.m_number_channels as usize).max(1);
        let max_f = (b0.m_data_byte_size as usize) / (ch * std::mem::size_of::<f32>());
        let n = frames.min(max_f);
        if n == 0 || b0.m_data.is_null() {
            return 0;
        }
        #[allow(clippy::cast_ptr_alignment)]
        // SAFETY: CoreAudio provides 4-byte aligned float32 PCM output buffer.
        let out = unsafe { std::slice::from_raw_parts_mut(b0.m_data.cast::<f32>(), n * ch) };
        if stopping {
            out.fill(0.0);
            return 0;
        }
        let mut popped = 0_usize;
        let mut underruns = 0_u64;
        for i in 0..n {
            let base = i * ch;
            if let Some([l, r]) = shared.ring.try_pop() {
                out[base] = l;
                if ch >= 2 {
                    out[base + 1] = r;
                    for extra in 2..ch {
                        out[base + extra] = 0.0;
                    }
                }
                popped += 1;
            } else {
                for c in 0..ch {
                    out[base + c] = 0.0;
                }
                underruns += 1;
            }
        }
        let prev_played = shared
            .played_frames
            .fetch_add(popped as u64, Ordering::Relaxed);
        if underruns > 0
            && !shared.paused.load(Ordering::Relaxed)
            && (popped > 0 || prev_played > 0)
        {
            shared
                .underrun_frames
                .fetch_add(underruns, Ordering::Relaxed);
        }
    } else {
        // Non-interleaved planar buffers (`m_buffers[0]` = Left, `m_buffers[1]` = Right)
        let buf_ptr = abl.m_buffers.as_mut_ptr();
        // SAFETY: `num_bufs >= 2` guarantees `buf_ptr.add(0)` and `buf_ptr.add(1)` are valid in `AudioBufferList`.
        let (b_l, b_r) = unsafe { (&mut *buf_ptr, &mut *buf_ptr.add(1)) };
        let max_l = (b_l.m_data_byte_size as usize) / std::mem::size_of::<f32>();
        let max_r = (b_r.m_data_byte_size as usize) / std::mem::size_of::<f32>();
        let n = frames.min(max_l).min(max_r);
        if n == 0 || b_l.m_data.is_null() || b_r.m_data.is_null() {
            return 0;
        }
        #[allow(clippy::cast_ptr_alignment)]
        // SAFETY: Planar float32 channel pointers supplied by CoreAudio for `n` samples.
        let (out_l, out_r) = unsafe {
            (
                std::slice::from_raw_parts_mut(b_l.m_data.cast::<f32>(), n),
                std::slice::from_raw_parts_mut(b_r.m_data.cast::<f32>(), n),
            )
        };
        if stopping {
            out_l.fill(0.0);
            out_r.fill(0.0);
            return 0;
        }
        let mut popped = 0_usize;
        let mut underruns = 0_u64;
        for i in 0..n {
            if let Some([l, r]) = shared.ring.try_pop() {
                out_l[i] = l;
                out_r[i] = r;
                popped += 1;
            } else {
                out_l[i] = 0.0;
                out_r[i] = 0.0;
                underruns += 1;
            }
        }
        // Zero any extra channels (e.g. multichannel DAC interface channels 3..N)
        for extra_idx in 2..num_bufs {
            // SAFETY: `extra_idx < num_bufs` in CoreAudio's variable-length `AudioBufferList`.
            let b_ex = unsafe { &mut *buf_ptr.add(extra_idx) };
            if !b_ex.m_data.is_null() && b_ex.m_data_byte_size > 0 {
                // SAFETY: Valid extra channel buffer of `m_data_byte_size` bytes.
                unsafe {
                    std::ptr::write_bytes(
                        b_ex.m_data.cast::<u8>(),
                        0,
                        b_ex.m_data_byte_size as usize,
                    );
                }
            }
        }
        let prev_played = shared
            .played_frames
            .fetch_add(popped as u64, Ordering::Relaxed);
        if underruns > 0
            && !shared.paused.load(Ordering::Relaxed)
            && (popped > 0 || prev_played > 0)
        {
            shared
                .underrun_frames
                .fetch_add(underruns, Ordering::Relaxed);
        }
    }
    0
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
    let mut underruns = 0_u64;
    for i in 0..frames {
        if let Some([l, r]) = shared.ring.try_pop() {
            out[i * 2] = l;
            out[i * 2 + 1] = r;
            popped += 1;
        } else {
            out[i * 2] = 0.0;
            out[i * 2 + 1] = 0.0;
            underruns += 1;
        }
    }
    let prev_played = shared
        .played_frames
        .fetch_add(popped as u64, Ordering::Relaxed);
    if underruns > 0 && !shared.paused.load(Ordering::Relaxed) && (popped > 0 || prev_played > 0) {
        shared
            .underrun_frames
            .fetch_add(underruns, Ordering::Relaxed);
    }
    buf_ref.m_audio_data_byte_size = (frames * 2 * std::mem::size_of::<f32>()) as u32;
    // SAFETY: Re-enqueues the filled AudioQueue buffer back into `in_aq`.
    unsafe {
        let _ = AudioQueueEnqueueBuffer(in_aq, in_buffer, 0, std::ptr::null());
    }
}

/// Native macOS `CoreAudio` float32 stereo output session.
enum CoreAudioBackend {
    AuHal(AudioUnit),
    AudioQueue(AudioQueueRef),
}

pub struct CoreAudioSink {
    backend: CoreAudioBackend,
    shared: Arc<CoreAudioShared>,
    user_data_raw: *const CoreAudioShared,
    hal_guard: Option<CoreAudioHalGuard>,
    pub device_id: u32,
    pub device_rate: u32,
    pub source_rate_bound: u32,
    pub exclusive_active: bool,
    pub rate_matched_hw: bool,
    pub is_auhal: bool,
    pub is_dop: bool,
}

// SAFETY: `CoreAudioSink` owns its `AudioUnit` / `AudioQueueRef` exclusively on the audio worker
// thread and stops + disposes it synchronously in `Drop` before reclaiming `user_data_raw`.
unsafe impl Send for CoreAudioSink {}

impl CoreAudioSink {
    /// Opens a live macOS `CoreAudio` output session without session-wide baseline tracking.
    #[must_use]
    pub fn open(sample_rate: u32, exclusive: bool) -> Option<Self> {
        Self::open_session(sample_rate, exclusive, None)
    }

    /// Opens a live macOS `CoreAudio` output session while preserving true pre-session hardware
    /// sample rates across consecutive track switches (`baselines`).
    #[must_use]
    pub fn open_session(
        sample_rate: u32,
        exclusive: bool,
        mut baselines: Option<&mut Vec<(u32, f64)>>,
    ) -> Option<Self> {
        if !exclusive && let Some(ref mut table) = baselines {
            restore_baseline_rates(table);
        }

        let default_dev = CoreAudioHalGuard::default_output_device()?;

        if exclusive
            && let Some(mut hal) =
                CoreAudioHalGuard::acquire_exclusive_and_rate(sample_rate, baselines)
        {
            let hw_rate = hal.active_rate;
            let hog_on = hal.hog_acquired;
            let dev_id = hal.device_id;
            if let Some(mut sink) = Self::open_exact_rate(hw_rate, sample_rate, dev_id) {
                sink.exclusive_active = hog_on;
                sink.rate_matched_hw = hw_rate == sample_rate;
                sink.hal_guard = Some(hal);
                return Some(sink);
            }
            // Some USB/BT/Built-in devices reject AudioQueue while Hog Mode is held; release Hog
            // while preserving the hardware sample-rate switch and retry cleanly.
            if hal.hog_acquired {
                hal.release_hog_only();
                if let Some(mut sink) = Self::open_exact_rate(hw_rate, sample_rate, dev_id) {
                    sink.exclusive_active = false;
                    sink.rate_matched_hw = hw_rate == sample_rate;
                    sink.hal_guard = Some(hal);
                    return Some(sink);
                }
            }
        }

        // Shared mode: query the actual current nominal sample rate of the active output device
        // instead of hardcoding 48 kHz, avoiding unnecessary double resampling!
        let shared_rate = CoreAudioHalGuard::read_nominal_rate(default_dev)
            .map_or(48_000, |r| (r.round() as u32).clamp(8_000, 384_000));
        Self::open_exact_rate(shared_rate, sample_rate, default_dev)
    }

    /// Opens a **Bit-Exact 24-bit Integer `DoP` v1.1** (`DSD over PCM`) `AudioUnit` (`AUHAL`)
    /// exclusive hardware session at `dop_pcm_rate` (`176.4 kHz` for DSD64, `352.8 kHz` for DSD128).
    /// Returns `None` if the active output DAC does not natively support `dop_pcm_rate` or rejects
    /// 32-bit signed integer LPCM `AUHAL` transport (caller falls back cleanly to Software DSD→PCM).
    #[must_use]
    pub fn open_dop_session(
        dop_pcm_rate: u32,
        baselines: Option<&mut Vec<(u32, f64)>>,
    ) -> Option<Self> {
        let default_dev = CoreAudioHalGuard::default_output_device()?;
        if !device_supports_dop_rate(default_dev, dop_pcm_rate) {
            return None;
        }
        let mut hal = CoreAudioHalGuard::acquire_exclusive_and_rate(dop_pcm_rate, baselines)?;
        if hal.active_rate != dop_pcm_rate {
            return None;
        }
        let dev_id = hal.device_id;
        let hog_on = hal.hog_acquired;

        let buffer_frames = ((dop_pcm_rate as usize) / 100).clamp(512, 4096);
        let shared = Arc::new(CoreAudioShared {
            ring: SpscRing::new(),
            dop_ring: Some(Box::new(SpscRing::new())),
            dop_silence_toggle: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            played_frames: AtomicU64::new(0),
            underrun_frames: AtomicU64::new(0),
            buffer_frames,
        });
        let user_data_raw = Arc::into_raw(Arc::clone(&shared));

        let unit_opt =
            Self::try_open_auhal_dop_unit(dop_pcm_rate, dev_id, user_data_raw).or_else(|| {
                if hal.hog_acquired {
                    hal.release_hog_only();
                    Self::try_open_auhal_dop_unit(dop_pcm_rate, dev_id, user_data_raw)
                } else {
                    None
                }
            });
        let Some(unit) = unit_opt else {
            // SAFETY: Unit creation failed; callback cannot run, so reclaim `user_data_raw`.
            unsafe {
                drop(Arc::from_raw(user_data_raw));
            }
            return None;
        };

        Some(Self {
            backend: CoreAudioBackend::AuHal(unit),
            shared,
            user_data_raw,
            hal_guard: Some(hal),
            device_id: dev_id,
            device_rate: dop_pcm_rate,
            source_rate_bound: dop_pcm_rate,
            exclusive_active: hog_on,
            rate_matched_hw: true,
            is_auhal: true,
            is_dop: true,
        })
    }

    fn try_open_auhal_dop_unit(
        rate: u32,
        device_id: u32,
        user_data_raw: *const CoreAudioShared,
    ) -> Option<AudioUnit> {
        let desc = AudioComponentDescription {
            component_type: K_AUDIO_UNIT_TYPE_OUTPUT,
            component_sub_type: K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT,
            component_manufacturer: K_AUDIO_UNIT_MANUFACTURER_APPLE,
            component_flags: 0,
            component_flags_mask: 0,
        };
        // SAFETY: Queries Apple's `HALOutput` AudioUnit component.
        let comp = unsafe { AudioComponentFindNext(std::ptr::null_mut(), &raw const desc) };
        if comp.is_null() {
            return None;
        }
        let mut unit: AudioUnit = std::ptr::null_mut();
        // SAFETY: Instantiates a new AUHAL instance.
        if unsafe { AudioComponentInstanceNew(comp, &raw mut unit) } != 0 || unit.is_null() {
            return None;
        }

        let enable_out: u32 = 1;
        let disable_in: u32 = 0;
        // SAFETY: Configures AUHAL for output-only on `device_id`.
        let io_ok = unsafe {
            AudioUnitSetProperty(
                unit,
                K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO,
                K_AUDIO_UNIT_SCOPE_OUTPUT,
                0,
                (&raw const enable_out).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            ) == 0
                && AudioUnitSetProperty(
                    unit,
                    K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO,
                    K_AUDIO_UNIT_SCOPE_INPUT,
                    1,
                    (&raw const disable_in).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                ) == 0
                && AudioUnitSetProperty(
                    unit,
                    K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    (&raw const device_id).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                ) == 0
        };
        if !io_ok {
            // SAFETY: Unstarted `unit` disposed cleanly.
            unsafe {
                let _ = AudioComponentInstanceDispose(unit);
            }
            return None;
        }

        // Interleaved 32-bit signed integer LPCM (24-bit DoP left-aligned in top 24 bits)
        let asbd = AudioStreamBasicDescription {
            m_sample_rate: f64::from(rate),
            m_format_id: K_AUDIO_FORMAT_LINEAR_PCM,
            m_format_flags: K_AUDIO_FORMAT_FLAG_IS_SIGNED_INTEGER | K_AUDIO_FORMAT_FLAG_IS_PACKED,
            m_bytes_per_packet: 8,
            m_frames_per_packet: 1,
            m_bytes_per_frame: 8,
            m_channels_per_frame: 2,
            m_bits_per_channel: 32,
            m_reserved: 0,
        };
        // SAFETY: Sets client-side Input scope stream format to signed integer LPCM.
        let fmt_ok = unsafe {
            AudioUnitSetProperty(
                unit,
                K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                K_AUDIO_UNIT_SCOPE_INPUT,
                0,
                (&raw const asbd).cast::<c_void>(),
                std::mem::size_of::<AudioStreamBasicDescription>() as u32,
            ) == 0
        };
        if !fmt_ok {
            // SAFETY: Unstarted `unit` disposed cleanly.
            unsafe {
                let _ = AudioComponentInstanceDispose(unit);
            }
            return None;
        }

        let cb = AURenderCallbackStruct {
            input_proc: auhal_dop_render_callback,
            input_proc_ref_con: user_data_raw.cast_mut().cast::<c_void>(),
        };
        // SAFETY: Installs DoP render callback, initializes, and starts `unit`.
        let started = unsafe {
            AudioUnitSetProperty(
                unit,
                K_AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK,
                K_AUDIO_UNIT_SCOPE_INPUT,
                0,
                (&raw const cb).cast::<c_void>(),
                std::mem::size_of::<AURenderCallbackStruct>() as u32,
            ) == 0
                && AudioUnitInitialize(unit) == 0
                && AudioOutputUnitStart(unit) == 0
        };
        if !started {
            // SAFETY: Stops, uninitializes, and disposes `unit` synchronously.
            unsafe {
                let _ = AudioOutputUnitStop(unit);
                let _ = AudioUnitUninitialize(unit);
                let _ = AudioComponentInstanceDispose(unit);
            }
            return None;
        }
        Some(unit)
    }

    fn try_open_auhal_unit(
        rate: u32,
        device_id: u32,
        sub_type: u32,
        user_data_raw: *const CoreAudioShared,
    ) -> Option<AudioUnit> {
        let desc = AudioComponentDescription {
            component_type: K_AUDIO_UNIT_TYPE_OUTPUT,
            component_sub_type: sub_type,
            component_manufacturer: K_AUDIO_UNIT_MANUFACTURER_APPLE,
            component_flags: 0,
            component_flags_mask: 0,
        };
        // SAFETY: Queries Apple's built-in Output AudioComponent (`HALOutput` or `DefaultOutput`).
        let comp = unsafe { AudioComponentFindNext(std::ptr::null_mut(), &raw const desc) };
        if comp.is_null() {
            return None;
        }
        let mut unit: AudioUnit = std::ptr::null_mut();
        // SAFETY: Instantiates a new `AudioComponentInstance` from valid `comp`.
        if unsafe { AudioComponentInstanceNew(comp, &raw mut unit) } != 0 || unit.is_null() {
            return None;
        }

        if sub_type == K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT {
            let enable_out: u32 = 1;
            let disable_in: u32 = 0;
            // SAFETY: Enables Output bus (element 0) and disables Input bus (element 1) on AUHAL,
            // then binds directly to `device_id`.
            let ok = unsafe {
                AudioUnitSetProperty(
                    unit,
                    K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO,
                    K_AUDIO_UNIT_SCOPE_OUTPUT,
                    0,
                    (&raw const enable_out).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                ) == 0
                    && AudioUnitSetProperty(
                        unit,
                        K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO,
                        K_AUDIO_UNIT_SCOPE_INPUT,
                        1,
                        (&raw const disable_in).cast::<c_void>(),
                        std::mem::size_of::<u32>() as u32,
                    ) == 0
                    && AudioUnitSetProperty(
                        unit,
                        K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE,
                        K_AUDIO_UNIT_SCOPE_GLOBAL,
                        0,
                        (&raw const device_id).cast::<c_void>(),
                        std::mem::size_of::<u32>() as u32,
                    ) == 0
            };
            if !ok {
                // SAFETY: Unstarted `unit` can be disposed immediately.
                unsafe {
                    let _ = AudioComponentInstanceDispose(unit);
                }
                return None;
            }
        }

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
        // SAFETY: Sets client-side Input scope stream format on Element 0 (Output bus).
        let fmt_ok = unsafe {
            AudioUnitSetProperty(
                unit,
                K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                K_AUDIO_UNIT_SCOPE_INPUT,
                0,
                (&raw const asbd).cast::<c_void>(),
                std::mem::size_of::<AudioStreamBasicDescription>() as u32,
            ) == 0
        };
        if !fmt_ok {
            // Try non-interleaved stereo float32 (supported natively by all CoreAudio units)
            let planar_asbd = AudioStreamBasicDescription {
                m_sample_rate: f64::from(rate),
                m_format_id: K_AUDIO_FORMAT_LINEAR_PCM,
                m_format_flags: K_AUDIO_FORMAT_FLAG_IS_FLOAT
                    | K_AUDIO_FORMAT_FLAG_IS_PACKED
                    | K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED,
                m_bytes_per_packet: 4,
                m_frames_per_packet: 1,
                m_bytes_per_frame: 4,
                m_channels_per_frame: 2,
                m_bits_per_channel: 32,
                m_reserved: 0,
            };
            // SAFETY: Fallback to standard CoreAudio canonical non-interleaved float32 ASBD.
            let planar_ok = unsafe {
                AudioUnitSetProperty(
                    unit,
                    K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                    K_AUDIO_UNIT_SCOPE_INPUT,
                    0,
                    (&raw const planar_asbd).cast::<c_void>(),
                    std::mem::size_of::<AudioStreamBasicDescription>() as u32,
                ) == 0
            };
            if !planar_ok {
                // SAFETY: Unstarted `unit` disposed cleanly.
                unsafe {
                    let _ = AudioComponentInstanceDispose(unit);
                }
                return None;
            }
        }

        // Verify accepted ASBD matches requested sample rate & 32-bit float stereo
        let mut accepted = asbd;
        let mut asbd_sz = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
        // SAFETY: Reads back accepted client stream format on Input scope Element 0.
        let read_ok = unsafe {
            AudioUnitGetProperty(
                unit,
                K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                K_AUDIO_UNIT_SCOPE_INPUT,
                0,
                (&raw mut accepted).cast::<c_void>(),
                &raw mut asbd_sz,
            ) == 0
        };
        if !read_ok
            || accepted.m_channels_per_frame != 2
            || accepted.m_bits_per_channel != 32
            || (accepted.m_sample_rate - f64::from(rate)).abs() > 1.0
        {
            // SAFETY: Unstarted `unit` disposed cleanly.
            unsafe {
                let _ = AudioComponentInstanceDispose(unit);
            }
            return None;
        }

        let cb = AURenderCallbackStruct {
            input_proc: auhal_render_callback,
            input_proc_ref_con: user_data_raw.cast_mut().cast::<c_void>(),
        };
        // SAFETY: Installs wait-free pull render callback and initializes + starts `unit`.
        let started = unsafe {
            AudioUnitSetProperty(
                unit,
                K_AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK,
                K_AUDIO_UNIT_SCOPE_INPUT,
                0,
                (&raw const cb).cast::<c_void>(),
                std::mem::size_of::<AURenderCallbackStruct>() as u32,
            ) == 0
                && AudioUnitInitialize(unit) == 0
                && AudioOutputUnitStart(unit) == 0
        };
        if !started {
            // SAFETY: Uninitialize + dispose synchronously guarantees callback cannot run.
            unsafe {
                let _ = AudioOutputUnitStop(unit);
                let _ = AudioUnitUninitialize(unit);
                let _ = AudioComponentInstanceDispose(unit);
            }
            return None;
        }
        Some(unit)
    }

    fn open_exact_rate(rate: u32, source_rate_bound: u32, device_id: u32) -> Option<Self> {
        let rate = rate.clamp(8_000, 384_000);
        let buffer_frames = ((rate as usize) / 100).clamp(256, 2048); // ~10 ms target quantum
        let buffer_bytes = (buffer_frames * 2 * std::mem::size_of::<f32>()) as u32;

        let shared = Arc::new(CoreAudioShared {
            ring: SpscRing::new(),
            dop_ring: None,
            dop_silence_toggle: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            played_frames: AtomicU64::new(0),
            underrun_frames: AtomicU64::new(0),
            buffer_frames,
        });
        let user_data_raw = Arc::into_raw(Arc::clone(&shared));

        // 1. Primary Apple-Native Low-Latency Path: Direct CoreAudio `AudioUnit` (`AUHAL` / `DefaultOutput`)
        if let Some(unit) = Self::try_open_auhal_unit(
            rate,
            device_id,
            K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT,
            user_data_raw,
        )
        .or_else(|| {
            Self::try_open_auhal_unit(
                rate,
                device_id,
                K_AUDIO_UNIT_SUBTYPE_DEFAULT_OUTPUT,
                user_data_raw,
            )
        }) {
            return Some(Self {
                backend: CoreAudioBackend::AuHal(unit),
                shared,
                user_data_raw,
                hal_guard: None,
                device_id,
                device_rate: rate,
                source_rate_bound,
                exclusive_active: false,
                rate_matched_hw: rate == source_rate_bound,
                is_auhal: true,
                is_dop: false,
            });
        }

        // 2. Fallback Path: `AudioQueue`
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
            backend: CoreAudioBackend::AudioQueue(queue),
            shared,
            user_data_raw,
            hal_guard: None,
            device_id,
            device_rate: rate,
            source_rate_bound,
            exclusive_active: false,
            rate_matched_hw: rate == source_rate_bound,
            is_auhal: false,
            is_dop: false,
        })
    }

    /// Marks whether the upstream player is intentionally paused so silent callbacks are not
    /// counted as stream starvation underruns.
    #[inline]
    pub fn set_paused_flag(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Relaxed);
    }

    /// Cumulative real-time callback underrun frame count since stream open.
    #[inline]
    #[must_use]
    pub fn underrun_frames(&self) -> u64 {
        self.shared.underrun_frames.load(Ordering::Relaxed)
    }

    /// Number of stereo frames that can currently be pushed into the `CoreAudio` ring without blocking.
    #[inline]
    #[must_use]
    pub fn available_write_frames(&self) -> usize {
        // Target 250 ms of jitter-proof PCM headroom at any sample rate (e.g. 11,025 frames @ 44.1 kHz,
        // 12,000 @ 48 kHz, 24,000 @ 96 kHz, 32,767 @ 192 kHz) so SMB NAS bursts never underrun!
        let target = ((self.device_rate as usize) / 4).clamp(4096, COREAUDIO_RING_CAP - 1);
        let cur_len = if self.is_dop {
            self.shared.dop_ring.as_ref().map_or(0, |r| r.len())
        } else {
            self.shared.ring.len()
        };
        target.saturating_sub(cur_len)
    }

    /// Pushes interleaved stereo `[f32; 2]` frames into the wait-free `CoreAudio` ring.
    #[inline]
    #[must_use]
    pub fn push_stereo_frames(&self, frames: &[[f32; 2]]) -> usize {
        self.shared.ring.push_slice(frames)
    }

    /// Pushes interleaved stereo 24-bit signed integer `DoP` v1.1 frames into the wait-free `AUHAL` ring.
    #[inline]
    #[must_use]
    pub fn push_dop_frames(&self, frames: &[[i32; 2]]) -> usize {
        self.shared
            .dop_ring
            .as_ref()
            .map_or(0, |r| r.push_slice(frames))
    }

    /// Approximate queued hardware latency in seconds.
    #[inline]
    #[must_use]
    pub fn queued_latency_secs(&self) -> f64 {
        let ring_len = if self.is_dop {
            self.shared.dop_ring.as_ref().map_or(0, |r| r.len())
        } else {
            self.shared.ring.len()
        };
        let extra = if self.is_auhal {
            self.shared.buffer_frames / 2
        } else {
            (self.shared.buffer_frames * 3) / 2
        };
        (ring_len + extra) as f64 / f64::from(self.device_rate.max(8_000))
    }
}

impl Drop for CoreAudioSink {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
        match self.backend {
            CoreAudioBackend::AuHal(unit) => {
                // SAFETY: `AudioOutputUnitStop` + `AudioUnitUninitialize` + `AudioComponentInstanceDispose`
                // synchronously halt and join CoreAudio's real-time HAL IO render callback before
                // reclaiming `user_data_raw`.
                unsafe {
                    let _ = AudioOutputUnitStop(unit);
                    let _ = AudioUnitUninitialize(unit);
                    let _ = AudioComponentInstanceDispose(unit);
                    drop(Arc::from_raw(self.user_data_raw));
                }
            }
            CoreAudioBackend::AudioQueue(queue) => {
                // SAFETY: `AudioQueueStop(queue, 1)` + `AudioQueueDispose(queue, 1)` synchronously halt
                // all real-time callbacks before reclaiming `user_data_raw`.
                unsafe {
                    let _ = AudioQueueStop(queue, 1);
                    let _ = AudioQueueDispose(queue, 1);
                    drop(Arc::from_raw(self.user_data_raw));
                }
            }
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

    #[test]
    fn test_dop_callback_preserves_marker_alternation_across_odd_underrun()
    -> Result<(), &'static str> {
        let shared = Arc::new(CoreAudioShared {
            ring: SpscRing::new(),
            dop_ring: Some(Box::new(SpscRing::new())),
            dop_silence_toggle: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            played_frames: AtomicU64::new(0),
            underrun_frames: AtomicU64::new(0),
            buffer_frames: 512,
        });
        // Push 1 real frame, let 1 odd underrun silence frame happen, then push 1 more real frame.
        if let Some(ref dr) = shared.dop_ring {
            let _ = dr.push_slice(&[[0x0005_1234, 0x0005_ABCD]]);
        }
        let mut pcm = [0_i32; 4]; // 2 stereo frames: frame 0 = payload, frame 1 = odd underrun silence
        let mut abl = AudioBufferList {
            m_number_buffers: 1,
            m_buffers: [AudioBuffer {
                m_number_channels: 2,
                m_data_byte_size: (pcm.len() * std::mem::size_of::<i32>()) as u32,
                m_data: pcm.as_mut_ptr().cast::<c_void>(),
            }],
        };
        let ref_con = Arc::as_ptr(&shared).cast_mut().cast::<c_void>();
        // SAFETY: Valid stack `AudioBufferList` and `CoreAudioShared` pointer for unit test.
        unsafe {
            let _ = auhal_dop_render_callback(
                ref_con,
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
                2,
                &raw mut abl,
            );
        }
        // Frame 0 must carry marker 0x05 + payload; Frame 1 (underrun) must carry marker 0xFA + 0x6969
        if ((pcm[0] as u32) >> 24) != 0x05 || (((pcm[0] as u32) >> 8) & 0xFFFF) != 0x1234 {
            return Err("Frame 0 DoP marker/payload mismatch");
        }
        if ((pcm[2] as u32) >> 24) != 0xFA || (((pcm[2] as u32) >> 8) & 0xFFFF) != 0x6969 {
            return Err("Frame 1 odd underrun DoP silence marker mismatch");
        }
        // Push next payload frame (even if producer tagged 0xFA, callback enforces unified 0x05!)
        if let Some(ref dr) = shared.dop_ring {
            let _ = dr.push_slice(&[[0x00FA_5678, 0x00FA_9999]]);
        }
        let mut pcm2 = [0_i32; 2];
        let mut abl2 = AudioBufferList {
            m_number_buffers: 1,
            m_buffers: [AudioBuffer {
                m_number_channels: 2,
                m_data_byte_size: (pcm2.len() * std::mem::size_of::<i32>()) as u32,
                m_data: pcm2.as_mut_ptr().cast::<c_void>(),
            }],
        };
        // SAFETY: Valid stack `AudioBufferList` and `CoreAudioShared` pointer for unit test.
        unsafe {
            let _ = auhal_dop_render_callback(
                ref_con,
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
                1,
                &raw mut abl2,
            );
        }
        if ((pcm2[0] as u32) >> 24) != 0x05 || (((pcm2[0] as u32) >> 8) & 0xFFFF) != 0x5678 {
            return Err("Post-underrun DoP marker alternation broke!");
        }
        Ok(())
    }
}
