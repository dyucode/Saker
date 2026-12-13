#![allow(dead_code)]

//! Native macOS Apple Silicon `VideoToolbox` + `CoreMedia` + `CoreVideo` (`IOSurface` / Metal)
//! Zero-Copy Hardware Video Decoder (`v1.5`).
//!
//! Architecture:
//! - **Zero external crate dependencies**: links macOS system `VideoToolbox.framework`,
//!   `CoreMedia.framework`, `CoreVideo.framework`, and `CoreFoundation.framework` directly.
//! - **Zero-Copy Apple Unified Memory**: Requests `kCVPixelBufferMetalCompatibilityKey = true` +
//!   `kCVPixelBufferIOSurfacePropertiesKey = {}` with native `420v` (8-bit NV12) or `x420`
//!   (10-bit HDR10 P010), so decoded frames live directly in GPU-accessible `IOSurface` memory
//!   with **0 CPU readback copies**.
//! - Supports both **H.264 / AVC** (`CMVideoFormatDescriptionCreateFromH264ParameterSets`) and
//!   **HEVC / H.265 8-bit & 10-bit HDR10** (`CMVideoFormatDescriptionCreateFromHEVCParameterSets`).

use parking_lot::Mutex;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;

type OSStatus = i32;
type CFAllocatorRef = *const c_void;
type CFTypeRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFNumberRef = *const c_void;
type CFStringRef = *const c_void;
type CMFormatDescriptionRef = *const c_void;
type CMBlockBufferRef = *mut c_void;
type CMSampleBufferRef = *mut c_void;
type CVImageBufferRef = *mut c_void;
type VTDecompressionSessionRef = *mut c_void;

/// `'420v'` — 8-bit bi-planar YCbCr 4:2:0 video range (NV12)
pub const K_CV_PIXEL_FORMAT_NV12: u32 = 0x3432_3076;
/// `'x420'` — 10-bit bi-planar YCbCr 4:2:0 video range (HDR10 P010)
pub const K_CV_PIXEL_FORMAT_P010_HDR: u32 = 0x7834_3230;

const K_CF_NUMBER_SINT32_TYPE: isize = 3;
const K_CM_TIME_FLAGS_VALID: u32 = 1;
const K_VT_DECODE_FRAME_ENABLE_ASYNC: u32 = 1 << 0;

#[repr(C)]
#[derive(Clone, Copy)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

impl CMTime {
    fn from_secs(secs: f64) -> Self {
        let clamped = if secs.is_finite() { secs } else { 0.0 };
        Self {
            value: (clamped * 90_000.0).round() as i64,
            timescale: 90_000,
            flags: K_CM_TIME_FLAGS_VALID,
            epoch: 0,
        }
    }

    const fn invalid() -> Self {
        Self {
            value: 0,
            timescale: 0,
            flags: 0,
            epoch: 0,
        }
    }

    fn to_secs(self) -> f64 {
        if self.timescale <= 0 || (self.flags & K_CM_TIME_FLAGS_VALID) == 0 {
            return 0.0;
        }
        self.value as f64 / f64::from(self.timescale)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CMSampleTimingInfo {
    duration: CMTime,
    presentation_time_stamp: CMTime,
    decode_time_stamp: CMTime,
}

type VTDecompressionOutputCallback = unsafe extern "C" fn(
    decompression_output_ref_con: *mut c_void,
    source_frame_ref_con: *mut c_void,
    status: OSStatus,
    info_flags: u32,
    image_buffer: CVImageBufferRef,
    presentation_time_stamp: CMTime,
    presentation_duration: CMTime,
);

#[repr(C)]
struct VTDecompressionOutputCallbackRecord {
    decompression_output_callback: VTDecompressionOutputCallback,
    decompression_output_ref_con: *mut c_void,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFAllocatorDefault: CFAllocatorRef;
    static kCFBooleanTrue: CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;

    fn CFRelease(cf: CFTypeRef);
    fn CFNumberCreate(
        allocator: CFAllocatorRef,
        the_type: isize,
        value_ptr: *const c_void,
    ) -> CFNumberRef;
    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: CFStringRef;
    static kCVPixelBufferMetalCompatibilityKey: CFStringRef;
    static kCVPixelBufferIOSurfacePropertiesKey: CFStringRef;

    fn CVBufferRetain(buffer: CVImageBufferRef) -> CVImageBufferRef;
    fn CVBufferRelease(buffer: CVImageBufferRef);
    fn CVPixelBufferGetWidth(pixel_buffer: CVImageBufferRef) -> usize;
    fn CVPixelBufferGetHeight(pixel_buffer: CVImageBufferRef) -> usize;
    fn CVPixelBufferGetPixelFormatType(pixel_buffer: CVImageBufferRef) -> u32;
    fn CVPixelBufferGetIOSurface(pixel_buffer: CVImageBufferRef) -> *mut c_void;
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMVideoFormatDescriptionCreateFromH264ParameterSets(
        allocator: CFAllocatorRef,
        parameter_set_count: usize,
        parameter_set_pointers: *const *const u8,
        parameter_set_sizes: *const usize,
        nal_unit_header_length: i32,
        format_description_out: *mut CMFormatDescriptionRef,
    ) -> OSStatus;

    fn CMVideoFormatDescriptionCreateFromHEVCParameterSets(
        allocator: CFAllocatorRef,
        parameter_set_count: usize,
        parameter_set_pointers: *const *const u8,
        parameter_set_sizes: *const usize,
        nal_unit_header_length: i32,
        extensions: CFDictionaryRef,
        format_description_out: *mut CMFormatDescriptionRef,
    ) -> OSStatus;

    fn CMBlockBufferCreateWithMemoryBlock(
        structure_allocator: CFAllocatorRef,
        memory_block: *mut c_void,
        block_length: usize,
        block_allocator: CFAllocatorRef,
        custom_block_source: *const c_void,
        offset_to_data: usize,
        data_length: usize,
        flags: u32,
        block_buffer_out: *mut CMBlockBufferRef,
    ) -> OSStatus;

    fn CMBlockBufferReplaceDataBytes(
        source_bytes: *const c_void,
        destination_buffer: CMBlockBufferRef,
        offset_into_destination: usize,
        data_length: usize,
    ) -> OSStatus;

    fn CMSampleBufferCreateReady(
        allocator: CFAllocatorRef,
        data_buffer: CMBlockBufferRef,
        format_description: CMFormatDescriptionRef,
        num_samples: isize,
        num_sample_timing_entries: isize,
        sample_timing_array: *const CMSampleTimingInfo,
        num_sample_size_entries: isize,
        sample_size_array: *const usize,
        sample_buffer_out: *mut CMSampleBufferRef,
    ) -> OSStatus;
}

#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    static kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder: CFStringRef;

    fn VTDecompressionSessionCreate(
        allocator: CFAllocatorRef,
        video_format_description: CMFormatDescriptionRef,
        video_decoder_specification: CFDictionaryRef,
        destination_image_buffer_attributes: CFDictionaryRef,
        output_callback: *const VTDecompressionOutputCallbackRecord,
        decompression_session_out: *mut VTDecompressionSessionRef,
    ) -> OSStatus;

    fn VTDecompressionSessionDecodeFrame(
        session: VTDecompressionSessionRef,
        sample_buffer: CMSampleBufferRef,
        decode_flags: u32,
        source_frame_ref_con: *mut c_void,
        info_flags_out: *mut u32,
    ) -> OSStatus;

    fn VTDecompressionSessionWaitForAsynchronousFrames(
        session: VTDecompressionSessionRef,
    ) -> OSStatus;

    fn VTDecompressionSessionInvalidate(session: VTDecompressionSessionRef);
}

/// Codec parameter sets required to initialize Apple Silicon `VideoToolbox`.
#[derive(Clone, Copy)]
pub enum VtCodecConfig<'a> {
    H264 {
        sps: &'a [u8],
        pps: &'a [u8],
    },
    Hevc {
        vps: &'a [u8],
        sps: &'a [u8],
        pps: &'a [u8],
        is_10bit_hdr: bool,
    },
}

/// Zero-copy Apple Unified Memory decoded frame (`CVPixelBuffer` backed by `IOSurface` for Metal).
pub struct VtDecodedFrame {
    pixel_buffer: CVImageBufferRef,
    pub pts_secs: f64,
    pub width: usize,
    pub height: usize,
    pub pixel_format: u32,
    pub has_iosurface: bool,
}

// SAFETY: `CVImageBufferRef` is reference-counted and thread-safe for ownership transfer across threads.
unsafe impl Send for VtDecodedFrame {}

impl Drop for VtDecodedFrame {
    fn drop(&mut self) {
        if !self.pixel_buffer.is_null() {
            // SAFETY: Balanced `CVBufferRelease` for the `CVBufferRetain` acquired in the callback.
            unsafe {
                CVBufferRelease(self.pixel_buffer);
            }
            self.pixel_buffer = ptr::null_mut();
        }
    }
}

struct VtOutputQueue {
    frames: Mutex<VecDeque<VtDecodedFrame>>,
    max_queued: usize,
}

unsafe extern "C" fn vt_output_callback(
    decompression_output_ref_con: *mut c_void,
    _source_frame_ref_con: *mut c_void,
    status: OSStatus,
    _info_flags: u32,
    image_buffer: CVImageBufferRef,
    presentation_time_stamp: CMTime,
    _presentation_duration: CMTime,
) {
    if status != 0 || image_buffer.is_null() || decompression_output_ref_con.is_null() {
        return;
    }
    // SAFETY: `decompression_output_ref_con` points to the live `Arc<VtOutputQueue>` owned by `VtHardwareDecoder`
    // and remains valid until after `VTDecompressionSessionInvalidate` in `Drop`.
    let queue = unsafe { &*(decompression_output_ref_con.cast::<VtOutputQueue>()) };
    // SAFETY: `image_buffer` is a valid `CVPixelBufferRef` provided by VideoToolbox for the callback duration;
    // retaining it transfers an owned reference into `VtDecodedFrame`.
    let (retained, width, height, pixel_format, has_iosurface) = unsafe {
        let r = CVBufferRetain(image_buffer);
        let w = CVPixelBufferGetWidth(r);
        let h = CVPixelBufferGetHeight(r);
        let fmt = CVPixelBufferGetPixelFormatType(r);
        let iosurf = !CVPixelBufferGetIOSurface(r).is_null();
        (r, w, h, fmt, iosurf)
    };
    let mut guard = queue.frames.lock();
    while guard.len() >= queue.max_queued {
        let _ = guard.pop_front();
    }
    guard.push_back(VtDecodedFrame {
        pixel_buffer: retained,
        pts_secs: presentation_time_stamp.to_secs(),
        width,
        height,
        pixel_format,
        has_iosurface,
    });
}

/// Hardware-accelerated Apple Silicon `VideoToolbox` decoder emitting zero-copy `IOSurface` frames.
pub struct VtHardwareDecoder {
    session: VTDecompressionSessionRef,
    format_desc: CMFormatDescriptionRef,
    queue: Arc<VtOutputQueue>,
}

// SAFETY: `VtHardwareDecoder` synchronizes output via `Mutex` and is owned by a single decode worker.
unsafe impl Send for VtHardwareDecoder {}

impl VtHardwareDecoder {
    pub fn new(codec: VtCodecConfig<'_>) -> Result<Self, String> {
        let (format_desc, is_10bit) = match codec {
            VtCodecConfig::H264 { sps, pps } => {
                let ptrs = [sps.as_ptr(), pps.as_ptr()];
                let sizes = [sps.len(), pps.len()];
                let mut desc: CMFormatDescriptionRef = ptr::null();
                // SAFETY: Valid H.264 SPS/PPS slices and 4-byte AVCC NALU length prefix.
                let st = unsafe {
                    CMVideoFormatDescriptionCreateFromH264ParameterSets(
                        kCFAllocatorDefault,
                        2,
                        ptrs.as_ptr(),
                        sizes.as_ptr(),
                        4,
                        &raw mut desc,
                    )
                };
                if st != 0 || desc.is_null() {
                    return Err(format!(
                        "CMVideoFormatDescription(H264) failed: OSStatus={st}"
                    ));
                }
                (desc, false)
            }
            VtCodecConfig::Hevc {
                vps,
                sps,
                pps,
                is_10bit_hdr,
            } => {
                let ptrs = [vps.as_ptr(), sps.as_ptr(), pps.as_ptr()];
                let sizes = [vps.len(), sps.len(), pps.len()];
                let mut desc: CMFormatDescriptionRef = ptr::null();
                // SAFETY: Valid HEVC VPS/SPS/PPS slices and 4-byte HVCC NALU length prefix.
                let st = unsafe {
                    CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                        kCFAllocatorDefault,
                        3,
                        ptrs.as_ptr(),
                        sizes.as_ptr(),
                        4,
                        ptr::null(),
                        &raw mut desc,
                    )
                };
                if st != 0 || desc.is_null() {
                    return Err(format!(
                        "CMVideoFormatDescription(HEVC) failed: OSStatus={st}"
                    ));
                }
                (desc, is_10bit_hdr)
            }
        };

        let queue = Arc::new(VtOutputQueue {
            frames: Mutex::new(VecDeque::with_capacity(8)),
            max_queued: 8,
        });
        let queue_raw = Arc::as_ptr(&queue);

        let target_pix_fmt: i32 = if is_10bit {
            K_CV_PIXEL_FORMAT_P010_HDR as i32
        } else {
            K_CV_PIXEL_FORMAT_NV12 as i32
        };

        // SAFETY: Construct CoreFoundation specification + zero-copy Metal/IOSurface destination attributes
        // and release all temporary CF objects immediately after `VTDecompressionSessionCreate`.
        let session = unsafe {
            let dec_keys = [kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder];
            let dec_vals = [kCFBooleanTrue];
            let dec_spec = CFDictionaryCreate(
                kCFAllocatorDefault,
                dec_keys.as_ptr(),
                dec_vals.as_ptr(),
                1,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            );

            let empty_iosurf_dict = CFDictionaryCreate(
                kCFAllocatorDefault,
                ptr::null(),
                ptr::null(),
                0,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            );
            let fmt_num = CFNumberCreate(
                kCFAllocatorDefault,
                K_CF_NUMBER_SINT32_TYPE,
                (&raw const target_pix_fmt).cast::<c_void>(),
            );

            let dst_keys = [
                kCVPixelBufferPixelFormatTypeKey,
                kCVPixelBufferMetalCompatibilityKey,
                kCVPixelBufferIOSurfacePropertiesKey,
            ];
            let dst_vals = [fmt_num, kCFBooleanTrue, empty_iosurf_dict];
            let dst_attrs = CFDictionaryCreate(
                kCFAllocatorDefault,
                dst_keys.as_ptr(),
                dst_vals.as_ptr(),
                3,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            );

            let cb = VTDecompressionOutputCallbackRecord {
                decompression_output_callback: vt_output_callback,
                decompression_output_ref_con: queue_raw.cast_mut().cast::<c_void>(),
            };

            let mut sess: VTDecompressionSessionRef = ptr::null_mut();
            let st = VTDecompressionSessionCreate(
                kCFAllocatorDefault,
                format_desc,
                dec_spec,
                dst_attrs,
                &raw const cb,
                &raw mut sess,
            );

            if !dst_attrs.is_null() {
                CFRelease(dst_attrs);
            }
            if !fmt_num.is_null() {
                CFRelease(fmt_num);
            }
            if !empty_iosurf_dict.is_null() {
                CFRelease(empty_iosurf_dict);
            }
            if !dec_spec.is_null() {
                CFRelease(dec_spec);
            }

            if st != 0 || sess.is_null() {
                CFRelease(format_desc);
                return Err(format!(
                    "VTDecompressionSessionCreate failed: OSStatus={st}"
                ));
            }
            sess
        };

        Ok(Self {
            session,
            format_desc,
            queue,
        })
    }

    /// Submits a 4-byte length-prefixed AVCC/HVCC access unit to Apple Silicon `VideoToolbox`.
    pub fn decode_avcc_frame(&self, avcc_payload: &[u8], pts_secs: f64) -> Result<(), String> {
        if avcc_payload.is_empty() {
            return Ok(());
        }
        // SAFETY: Creates a CoreMedia-owned block buffer, copies the access unit into it, wraps it
        // in a `CMSampleBuffer`, submits it to `VTDecompressionSessionDecodeFrame`, and releases both
        // CoreMedia buffers before returning.
        unsafe {
            let mut block: CMBlockBufferRef = ptr::null_mut();
            let st_blk = CMBlockBufferCreateWithMemoryBlock(
                kCFAllocatorDefault,
                ptr::null_mut(),
                avcc_payload.len(),
                kCFAllocatorDefault,
                ptr::null(),
                0,
                avcc_payload.len(),
                0,
                &raw mut block,
            );
            if st_blk != 0 || block.is_null() {
                return Err(format!("CMBlockBufferCreate failed: OSStatus={st_blk}"));
            }
            let st_cpy = CMBlockBufferReplaceDataBytes(
                avcc_payload.as_ptr().cast::<c_void>(),
                block,
                0,
                avcc_payload.len(),
            );
            if st_cpy != 0 {
                CFRelease(block.cast_const());
                return Err(format!(
                    "CMBlockBufferReplaceDataBytes failed: OSStatus={st_cpy}"
                ));
            }

            let timing = CMSampleTimingInfo {
                duration: CMTime::invalid(),
                presentation_time_stamp: CMTime::from_secs(pts_secs),
                decode_time_stamp: CMTime::invalid(),
            };
            let sample_size = avcc_payload.len();
            let mut sample: CMSampleBufferRef = ptr::null_mut();
            let st_smp = CMSampleBufferCreateReady(
                kCFAllocatorDefault,
                block,
                self.format_desc,
                1,
                1,
                &raw const timing,
                1,
                &raw const sample_size,
                &raw mut sample,
            );
            CFRelease(block.cast_const());
            if st_smp != 0 || sample.is_null() {
                return Err(format!(
                    "CMSampleBufferCreateReady failed: OSStatus={st_smp}"
                ));
            }

            let mut info_flags: u32 = 0;
            let st_dec = VTDecompressionSessionDecodeFrame(
                self.session,
                sample,
                K_VT_DECODE_FRAME_ENABLE_ASYNC,
                ptr::null_mut(),
                &raw mut info_flags,
            );
            CFRelease(sample.cast_const());
            if st_dec != 0 {
                return Err(format!(
                    "VTDecompressionSessionDecodeFrame failed: OSStatus={st_dec}"
                ));
            }
        }
        Ok(())
    }

    pub fn flush(&self) {
        if !self.session.is_null() {
            // SAFETY: Valid live `VTDecompressionSessionRef`.
            unsafe {
                let _ = VTDecompressionSessionWaitForAsynchronousFrames(self.session);
            }
        }
    }

    #[must_use]
    pub fn pop_frame(&self) -> Option<VtDecodedFrame> {
        self.queue.frames.lock().pop_front()
    }
}

impl Drop for VtHardwareDecoder {
    fn drop(&mut self) {
        if !self.session.is_null() {
            // SAFETY: Wait for in-flight callbacks and invalidate before dropping `self.queue`.
            unsafe {
                let _ = VTDecompressionSessionWaitForAsynchronousFrames(self.session);
                VTDecompressionSessionInvalidate(self.session);
                CFRelease(self.session.cast_const());
            }
            self.session = ptr::null_mut();
        }
        if !self.format_desc.is_null() {
            // SAFETY: Balanced `CFRelease` for `CMVideoFormatDescriptionRef`.
            unsafe {
                CFRelease(self.format_desc);
            }
            self.format_desc = ptr::null();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real Apple Silicon hardware test (`macos-15`): creates a live `VTDecompressionSession`
    /// with Metal + `IOSurface` zero-copy attributes from a valid 128x128 H.264 Baseline SPS/PPS,
    /// decodes a real `libx264` IDR slice, and verifies that `VideoToolbox` outputs a zero-copy
    /// `IOSurface` `CVPixelBuffer` (`width == 128`, `height == 128`, `has_iosurface == true`).
    #[test]
    fn test_macos_videotoolbox_hw_h264_zero_copy_iosurface_decode() -> Result<(), String> {
        // Genuine 128x128 H.264 Baseline SPS + PPS + IDR slice encoded by libx264
        const SPS: &[u8] = &[
            0x67, 0x42, 0xC0, 0x0B, 0xDC, 0x20, 0x46, 0xC0, 0x44, 0x00, 0x00, 0x03, 0x00, 0x04,
            0x00, 0x00, 0x03, 0x00, 0xC8, 0x3C, 0x50, 0xAE,
        ];
        const PPS: &[u8] = &[0x68, 0xCE, 0x0F, 0x2C, 0x80];
        const IDR_NALU: &[u8] = &[
            0x65, 0x88, 0x84, 0x04, 0xA8, 0x98, 0xA0, 0x00, 0x38, 0xA3, 0x27, 0x27, 0x27, 0x27,
            0x27, 0x27, 0x27, 0x5D, 0x75, 0xD7, 0x5D, 0x75, 0xD7, 0x5D, 0x75, 0xD7, 0x5D, 0x75,
            0xD7, 0x5D, 0x75, 0xD7, 0x5D, 0x75, 0xD7, 0x5D, 0x75, 0xD7, 0x5D, 0x75, 0xD7, 0x5D,
            0x75, 0xD7, 0x5D, 0x75, 0xD7, 0x5D, 0x75, 0xD7, 0x5D, 0x75, 0xD7, 0x5D, 0x75, 0xD7,
            0x5D, 0x75, 0xD7, 0x80,
        ];

        let decoder = VtHardwareDecoder::new(VtCodecConfig::H264 { sps: SPS, pps: PPS })?;
        let mut avcc = Vec::with_capacity(4 + IDR_NALU.len());
        avcc.extend_from_slice(&(IDR_NALU.len() as u32).to_be_bytes());
        avcc.extend_from_slice(IDR_NALU);

        decoder.decode_avcc_frame(&avcc, 0.04)?;
        decoder.flush();

        let frame = decoder
            .pop_frame()
            .ok_or_else(|| "VideoToolbox produced no decoded CVPixelBuffer".to_string())?;
        if frame.width != 128 || frame.height != 128 {
            return Err(format!(
                "Unexpected VideoToolbox decoded dimensions: {}x{}",
                frame.width, frame.height
            ));
        }
        if !frame.has_iosurface {
            return Err("Expected zero-copy Metal IOSurface backing on CVPixelBuffer".to_string());
        }
        Ok(())
    }
}
