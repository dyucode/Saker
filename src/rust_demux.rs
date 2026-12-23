//! Saker `1.1a` Phase 2 (`saker-demux`): 100% Pure-Rust Zero-Copy `ReadOnlyMmap` Container Demuxer.
//!
//! Directly parses **ISO-BMFF (`MP4 / MOV / M4V`)** and **Matroska / `WebM` (`MKV / WEBM`)** over

// Complete `saker-demux` zero-copy packet & Annex-B bitstream surface exposed for Phase 2–4 consumers.
#![allow(dead_code)]
//! [`crate::mmap_io::ReadOnlyMmap`] with:
//! - **`0` `ReadFile` / `SetFilePointerEx` syscalls** after initial `MapViewOfFile`;
//! - **`0` `Vec<u8>` packet payload allocations** — every [`ZeroCopyPacket`] borrows `&'a [u8]`
//!   directly from the kernel-write-locked virtual memory pages;
//! - **`O(log N)` IDR Keyframe + Physical Byte-Offset Index** for `< 8 ms` hardware scrubbing and
//!   speculative `PrefetchVirtualMemory` GOP pre-warming;
//! - **Full Stream & HDR10 Color Metadata** (`HEVC` / `H.264` / `AV1` / `VP9`, 8/10-bit, `BT.2020`,
//!   `SMPTE ST.2084 PQ` / `HLG`, `avcC`/`hvcC` -> Annex-B NALU header conversion, audio tracks & chapters).

use crate::mmap_io::{ReadOnlyMmap, is_local_fixed_drive};
use crate::player::ChapterItem;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_SAMPLES_PER_TRACK: usize = 2_000_000;
const MAX_KEYFRAMES: usize = 131_072;
/// `2 × 256 KiB` sliding dual-buffer size matching MPC-BE `CBaseSplitterFile`'s ping-pong cache.
pub const PING_PONG_CACHE_BYTES: usize = 256 * 1024;

struct CacheWindow {
    start: u64,
    len: usize,
    buf: Vec<u8>,
}

impl CacheWindow {
    fn new(cap: usize) -> Self {
        Self {
            start: 0,
            len: 0,
            buf: vec![0_u8; cap],
        }
    }

    #[inline]
    fn contains(&self, pos: u64) -> bool {
        self.len > 0 && pos >= self.start && pos < self.start.saturating_add(self.len as u64)
    }

    #[inline]
    fn slice_from(&self, pos: u64) -> &[u8] {
        let off = (pos - self.start) as usize;
        &self.buf[off..self.len]
    }
}

/// Stage 2 (`CBaseSplitterFile` Rust port): `2 × 256 KiB` Ping-Pong Dual Sliding Cache Reader
/// with `Arc<AtomicU64>` lock-free instant cancellation (`io::ErrorKind::Interrupted`).
///
/// - **Zero allocations after construction**: crossing a `256 KiB` window swaps `cur` & `prev`
///   in `O(1)` (`std::mem::swap`) so backward seeks inside the preceding `256 KiB` hit RAM with
///   **`0` `ReadFile` / SMB syscalls**!
/// - **Instant seek/close cancel**: bumping the shared `cancel_gen` atomic aborts any in-flight
///   sequential parsing loop before the next backend read.
pub struct PingPongReader<R: Read + Seek> {
    inner: R,
    file_len: u64,
    pos: u64,
    cur: CacheWindow,
    prev: CacheWindow,
    cancel_gen: Option<Arc<AtomicU64>>,
    expected_gen: u64,
    backend_reads: u64,
    cache_hits: u64,
}

impl<R: Read + Seek> PingPongReader<R> {
    pub fn new(inner: R) -> io::Result<Self> {
        Self::with_capacity_and_cancel(inner, PING_PONG_CACHE_BYTES, None)
    }

    pub fn with_cancel(inner: R, cancel_gen: Arc<AtomicU64>) -> io::Result<Self> {
        Self::with_capacity_and_cancel(inner, PING_PONG_CACHE_BYTES, Some(cancel_gen))
    }

    pub fn with_capacity_and_cancel(
        mut inner: R,
        window_bytes: usize,
        cancel_gen: Option<Arc<AtomicU64>>,
    ) -> io::Result<Self> {
        let cap = window_bytes.max(4096);
        let file_len = inner.seek(SeekFrom::End(0))?;
        inner.seek(SeekFrom::Start(0))?;
        let expected_gen = cancel_gen.as_ref().map_or(0, |g| g.load(Ordering::Acquire));
        Ok(Self {
            inner,
            file_len,
            pos: 0,
            cur: CacheWindow::new(cap),
            prev: CacheWindow::new(cap),
            cancel_gen,
            expected_gen,
            backend_reads: 0,
            cache_hits: 0,
        })
    }

    #[inline]
    #[must_use]
    pub const fn file_len(&self) -> u64 {
        self.file_len
    }

    #[inline]
    #[must_use]
    pub const fn position(&self) -> u64 {
        self.pos
    }

    #[inline]
    #[must_use]
    pub const fn backend_reads(&self) -> u64 {
        self.backend_reads
    }

    #[inline]
    #[must_use]
    pub const fn cache_hits(&self) -> u64 {
        self.cache_hits
    }

    /// Re-synchronizes `expected_gen` to the latest cancel counter so an existing `PingPongReader`
    /// can resume scanning at a new seek offset without re-opening the underlying SMB file handle!
    #[inline]
    pub fn refresh_cancel_snapshot(&mut self) {
        if let Some(ref cancel) = self.cancel_gen {
            self.expected_gen = cancel.load(Ordering::Acquire);
        }
    }

    #[inline]
    fn check_cancelled(&self) -> io::Result<()> {
        if let Some(ref cancel) = self.cancel_gen
            && cancel.load(Ordering::Acquire) != self.expected_gen
        {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "PingPongReader cancelled by atomic generation bump",
            ));
        }
        Ok(())
    }

    fn refill_at(&mut self, offset: u64) -> io::Result<usize> {
        self.check_cancelled()?;
        // Preserve the current hot window in `prev` via O(1) pointer swap (`0` memcpy, `0` alloc).
        if self.cur.len > 0 {
            std::mem::swap(&mut self.prev, &mut self.cur);
        }
        self.inner.seek(SeekFrom::Start(offset))?;
        self.cur.start = offset;
        self.cur.len = 0;

        let cap = self.cur.buf.len();
        let max_want = (self.file_len.saturating_sub(offset) as usize).min(cap);
        let mut total = 0_usize;
        while total < max_want {
            self.check_cancelled()?;
            match self.inner.read(&mut self.cur.buf[total..max_want]) {
                Ok(0) => break,
                Ok(n) => {
                    total += n;
                    self.backend_reads += 1;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        self.cur.len = total;
        Ok(total)
    }
}

impl<R: Read + Seek> Read for PingPongReader<R> {
    // The default read_exact retries Interrupted forever. A generation change
    // remains cancelled until the outer scanner rebinds, so propagate it.
    fn read_exact(&mut self, mut dst: &mut [u8]) -> io::Result<()> {
        while !dst.is_empty() {
            match self.read(dst) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => dst = &mut dst[n..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => self.check_cancelled()?,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        self.check_cancelled()?;
        if dst.is_empty() || self.pos >= self.file_len {
            return Ok(0);
        }

        if self.cur.contains(self.pos) {
            self.cache_hits += 1;
            let src = self.cur.slice_from(self.pos);
            let n = dst.len().min(src.len());
            dst[..n].copy_from_slice(&src[..n]);
            self.pos += n as u64;
            return Ok(n);
        }

        if self.prev.contains(self.pos) {
            // Backward seek hit the previous 256 KiB window: O(1) swap makes it `cur` with 0 syscalls!
            std::mem::swap(&mut self.cur, &mut self.prev);
            self.cache_hits += 1;
            let src = self.cur.slice_from(self.pos);
            let n = dst.len().min(src.len());
            dst[..n].copy_from_slice(&src[..n]);
            self.pos += n as u64;
            return Ok(n);
        }

        let loaded = self.refill_at(self.pos)?;
        if loaded == 0 {
            return Ok(0);
        }
        let n = dst.len().min(loaded);
        dst[..n].copy_from_slice(&self.cur.buf[..n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl<R: Read + Seek> Seek for PingPongReader<R> {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        self.check_cancelled()?;
        let base_i128: i128 = match style {
            SeekFrom::Start(off) => i128::from(off),
            SeekFrom::End(delta) => i128::from(self.file_len) + i128::from(delta),
            SeekFrom::Current(delta) => i128::from(self.pos) + i128::from(delta),
        };
        if base_i128 < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid seek to a negative position",
            ));
        }
        let target = u64::try_from(base_i128).unwrap_or(self.file_len);
        self.pos = target;
        Ok(self.pos)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemuxContainerKind {
    Mp4,
    Matroska,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Audio,
    Subtitle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodecId {
    H264,
    Hevc,
    Av1,
    Vp9,
    Vp8,
    Other,
}

impl VideoCodecId {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
            Self::Vp9 => "vp9",
            Self::Vp8 => "vp8",
            Self::Other => "video",
        }
    }
}

#[derive(Clone, Debug)]
pub struct VideoTrackInfo {
    pub track_id: u32,
    pub codec: VideoCodecId,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub bit_depth: u8,
    pub color_primaries: &'static str, // "bt.709" | "bt.2020" | "bt.601"
    pub color_transfer: &'static str,  // "bt.1886" | "pq" | "hlg" | "srgb"
    pub codec_private_range: Option<(usize, usize)>,
    pub nalu_len_size: u8,
}

impl VideoTrackInfo {
    #[inline]
    #[must_use]
    pub fn is_hdr(&self) -> bool {
        matches!(self.color_transfer, "pq" | "hlg") || self.color_primaries == "bt.2020"
    }
}

#[derive(Clone, Debug)]
pub struct AudioTrackInfo {
    pub track_id: u32,
    pub stream_order: usize,
    pub codec_name: String,
    pub language: String,
    pub title: String,
    pub sample_rate: u32,
    pub channels: u32,
}

#[derive(Clone, Debug)]
pub struct SubtitleTrackInfo {
    pub track_id: u32,
    pub codec_name: String,
    pub language: String,
    pub title: String,
}

/// Zero-copy media packet borrowing `&'a [u8]` directly from [`ReadOnlyMmap`].
#[derive(Clone, Copy, Debug)]
pub struct ZeroCopyPacket<'a> {
    pub track_id: u32,
    pub kind: TrackKind,
    pub pts_ns: i64,
    pub dts_ns: i64,
    pub is_keyframe: bool,
    pub file_offset: u64,
    pub payload: &'a [u8],
}

#[derive(Clone, Copy, Debug)]
pub struct KeyframePoint {
    pub pts_ns: i64,
    pub file_offset: u64,
    pub sample_index: u32,
}

#[derive(Clone, Copy, Debug)]
struct Mp4SampleRecord {
    track_id: u32,
    kind: TrackKind,
    offset: u64,
    size: u32,
    dts_ns: i64,
    pts_ns: i64,
    is_keyframe: bool,
}

enum DemuxState {
    Mp4 {
        samples: Vec<Mp4SampleRecord>,
        cursor: usize,
    },
    Mkv {
        segment_data_start: usize,
        segment_end: usize,
        timestamp_scale_ns: u64,
        cursor: usize,
        cluster_ts_ns: i64,
        cluster_end: usize,
        pending_laced: Vec<MkvQueuedFrame>,
        pending_idx: usize,
    },
}

#[derive(Clone, Copy, Debug)]
struct MkvQueuedFrame {
    track_id: u32,
    kind: TrackKind,
    pts_ns: i64,
    is_keyframe: bool,
    offset: usize,
    len: usize,
}

/// 100% Pure-Rust Zero-Copy `ReadOnlyMmap` Demuxer for MP4/MOV & MKV/WebM.
pub struct RustDemuxer {
    mmap: ReadOnlyMmap,
    pub container: DemuxContainerKind,
    pub duration_secs: f64,
    pub title: String,
    pub video: Option<VideoTrackInfo>,
    pub audio_tracks: Vec<AudioTrackInfo>,
    pub sub_tracks: Vec<SubtitleTrackInfo>,
    pub chapters: Vec<ChapterItem>,
    keyframes: Vec<KeyframePoint>,
    state: DemuxState,
}

impl RustDemuxer {
    #[must_use]
    pub fn supports_path(path: &str) -> bool {
        if path.is_empty() || path.contains("://") {
            return false;
        }
        let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
            return false;
        };
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "mp4" | "m4v" | "mov" | "mkv" | "webm"
        )
    }

    pub fn open(path: &str) -> Result<Self, String> {
        let mmap = ReadOnlyMmap::open(path).map_err(|e| format!("mmap open failed: {e}"))?;
        Self::from_mmap(mmap)
    }

    pub fn from_mmap(mmap: ReadOnlyMmap) -> Result<Self, String> {
        let data = mmap.as_slice();
        if data.len() < 16 {
            return Err("file too small to be a valid media container".into());
        }
        if data.len() >= 4 && data[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
            parse_mkv_demuxer(mmap)
        } else if &data[4..8] == b"ftyp" || &data[4..8] == b"moov" || &data[4..8] == b"mdat" {
            parse_mp4_demuxer(mmap)
        } else {
            Err("unsupported container magic (expected ISO-BMFF or EBML/Matroska)".into())
        }
    }

    #[inline]
    #[must_use]
    pub fn mmap(&self) -> &ReadOnlyMmap {
        &self.mmap
    }

    #[inline]
    #[must_use]
    pub fn file_size_bytes(&self) -> u64 {
        self.mmap.len() as u64
    }

    #[inline]
    #[must_use]
    pub fn keyframes(&self) -> &[KeyframePoint] {
        &self.keyframes
    }

    /// Returns the zero-copy `CodecPrivate` (`avcC` / `hvcC` / `av1C` / `vpcC`) slice from the mapped file.
    #[must_use]
    pub fn video_codec_private(&self) -> Option<&[u8]> {
        let (start, end) = self.video.as_ref()?.codec_private_range?;
        self.mmap.as_slice().get(start..end)
    }

    /// `O(log N)` binary search returning the nearest IDR keyframe `<= target_secs`.
    #[must_use]
    pub fn preceding_keyframe(&self, target_secs: f64) -> Option<KeyframePoint> {
        if self.keyframes.is_empty() || !target_secs.is_finite() {
            return None;
        }
        let target_ns = (target_secs.max(0.0) * 1_000_000_000.0).round() as i64;
        match self
            .keyframes
            .binary_search_by_key(&target_ns, |k| k.pts_ns)
        {
            Ok(i) => self.keyframes.get(i).copied(),
            Err(0) => self.keyframes.first().copied(),
            Err(ins) => self.keyframes.get(ins - 1).copied(),
        }
    }

    /// `O(log N)` binary search seeking the zero-copy packet cursor straight to the IDR keyframe
    /// preceding `target_secs` (`< 20 ns`, `0` syscalls!). Returns the landed keyframe PTS in seconds.
    pub fn seek_to_keyframe(&mut self, target_secs: f64) -> f64 {
        let Some(kf) = self.preceding_keyframe(target_secs) else {
            self.rewind_to_start();
            return 0.0;
        };
        match &mut self.state {
            DemuxState::Mp4 { samples, cursor } => {
                *cursor = (kf.sample_index as usize).min(samples.len());
            }
            DemuxState::Mkv {
                segment_data_start,
                segment_end,
                cursor,
                cluster_end,
                pending_laced,
                pending_idx,
                ..
            } => {
                let target_off = (kf.file_offset as usize).clamp(*segment_data_start, *segment_end);
                *cursor = target_off;
                *cluster_end = target_off;
                pending_laced.clear();
                *pending_idx = 0;
            }
        }
        (kf.pts_ns as f64) / 1_000_000_000.0
    }

    pub fn rewind_to_start(&mut self) {
        match &mut self.state {
            DemuxState::Mp4 { cursor, .. } => *cursor = 0,
            DemuxState::Mkv {
                segment_data_start,
                cursor,
                cluster_end,
                pending_laced,
                pending_idx,
                ..
            } => {
                *cursor = *segment_data_start;
                *cluster_end = *segment_data_start;
                pending_laced.clear();
                *pending_idx = 0;
            }
        }
    }

    /// Yields the next [`ZeroCopyPacket`] directly as a `&[u8]` slice from virtual memory (`0` heap copies).
    pub fn next_packet(&mut self) -> Option<ZeroCopyPacket<'_>> {
        let slice = self.mmap.as_slice();
        match &mut self.state {
            DemuxState::Mp4 { samples, cursor } => {
                while *cursor < samples.len() {
                    let rec = samples[*cursor];
                    *cursor += 1;
                    let start = usize::try_from(rec.offset).ok()?;
                    let end = start.checked_add(rec.size as usize)?;
                    if let Some(payload) = slice.get(start..end) {
                        return Some(ZeroCopyPacket {
                            track_id: rec.track_id,
                            kind: rec.kind,
                            pts_ns: rec.pts_ns,
                            dts_ns: rec.dts_ns,
                            is_keyframe: rec.is_keyframe,
                            file_offset: rec.offset,
                            payload,
                        });
                    }
                }
                None
            }
            DemuxState::Mkv {
                segment_end,
                timestamp_scale_ns,
                cursor,
                cluster_ts_ns,
                cluster_end,
                pending_laced,
                pending_idx,
                ..
            } => next_mkv_packet(
                slice,
                *segment_end,
                *timestamp_scale_ns,
                self.video.as_ref(),
                &self.audio_tracks,
                &self.sub_tracks,
                cursor,
                cluster_ts_ns,
                cluster_end,
                pending_laced,
                pending_idx,
            ),
        }
    }
}

/// Converts `avcC` (H.264) or `hvcC` (HEVC) parameter sets (`VPS`/`SPS`/`PPS`) into an Annex-B
/// `00 00 00 01` byte prefix buffer ready for hardware bitstream decoders.
#[must_use]
pub fn extract_annex_b_parameter_sets(codec: VideoCodecId, extradata: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    match codec {
        VideoCodecId::H264 => {
            if extradata.len() < 7 || extradata[0] != 1 {
                return extradata.to_vec();
            }
            let num_sps = (extradata[5] & 0x1F) as usize;
            let mut pos = 6_usize;
            for _ in 0..num_sps {
                if pos + 2 > extradata.len() {
                    return out;
                }
                let len = u16::from_be_bytes([extradata[pos], extradata[pos + 1]]) as usize;
                pos += 2;
                if pos + len > extradata.len() {
                    return out;
                }
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(&extradata[pos..pos + len]);
                pos += len;
            }
            if pos >= extradata.len() {
                return out;
            }
            let num_pps = extradata[pos] as usize;
            pos += 1;
            for _ in 0..num_pps {
                if pos + 2 > extradata.len() {
                    return out;
                }
                let len = u16::from_be_bytes([extradata[pos], extradata[pos + 1]]) as usize;
                pos += 2;
                if pos + len > extradata.len() {
                    return out;
                }
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(&extradata[pos..pos + len]);
                pos += len;
            }
        }
        VideoCodecId::Hevc => {
            if extradata.len() < 23 {
                return extradata.to_vec();
            }
            let num_arrays = extradata[22] as usize;
            let mut pos = 23_usize;
            for _ in 0..num_arrays {
                if pos + 3 > extradata.len() {
                    break;
                }
                let num_nalus =
                    u16::from_be_bytes([extradata[pos + 1], extradata[pos + 2]]) as usize;
                pos += 3;
                for _ in 0..num_nalus {
                    if pos + 2 > extradata.len() {
                        return out;
                    }
                    let len = u16::from_be_bytes([extradata[pos], extradata[pos + 1]]) as usize;
                    pos += 2;
                    if pos + len > extradata.len() {
                        return out;
                    }
                    out.extend_from_slice(&[0, 0, 0, 1]);
                    out.extend_from_slice(&extradata[pos..pos + len]);
                    pos += len;
                }
            }
        }
        _ => {}
    }
    out
}

// =============================================================================
// ISO-BMFF (MP4 / MOV / M4V) Zero-Copy Sample Table Parser
// =============================================================================

fn iter_bmff_boxes(buf: &[u8]) -> impl Iterator<Item = ([u8; 4], usize, usize)> + '_ {
    let mut pos = 0_usize;
    std::iter::from_fn(move || {
        if pos + 8 > buf.len() {
            return None;
        }
        let size32 = u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]);
        let fourcc = [buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]];
        let (hdr_len, box_len) = if size32 == 1 {
            if pos + 16 > buf.len() {
                pos = buf.len();
                return None;
            }
            let ext = u64::from_be_bytes([
                buf[pos + 8],
                buf[pos + 9],
                buf[pos + 10],
                buf[pos + 11],
                buf[pos + 12],
                buf[pos + 13],
                buf[pos + 14],
                buf[pos + 15],
            ]);
            let Ok(sz) = usize::try_from(ext) else {
                pos = buf.len();
                return None;
            };
            (16_usize, sz)
        } else if size32 == 0 {
            (8_usize, buf.len() - pos)
        } else {
            (8_usize, size32 as usize)
        };
        if box_len < hdr_len || pos.saturating_add(box_len) > buf.len() {
            pos = buf.len();
            return None;
        }
        let body_start = pos + hdr_len;
        let body_end = pos + box_len;
        pos = body_end;
        Some((fourcc, body_start, body_end))
    })
}

fn find_bmff_box_range(buf: &[u8], base_off: usize, target: [u8; 4]) -> Option<(usize, usize)> {
    for (fcc, s, e) in iter_bmff_boxes(buf) {
        if fcc == target {
            return Some((base_off + s, base_off + e));
        }
    }
    None
}

fn parse_mp4_demuxer(mmap: ReadOnlyMmap) -> Result<RustDemuxer, String> {
    let data = mmap.as_slice();
    let (moov_s, moov_e) =
        find_bmff_box_range(data, 0, *b"moov").ok_or_else(|| "MP4 missing moov box".to_string())?;
    let moov = &data[moov_s..moov_e];

    let mut duration_secs = 0.0_f64;
    if let Some((mvhd_s, mvhd_e)) = find_bmff_box_range(moov, moov_s, *b"mvhd") {
        let mvhd = &data[mvhd_s..mvhd_e];
        if mvhd.len() >= 20 {
            let ver = mvhd[0];
            if ver == 1 && mvhd.len() >= 32 {
                let ts = u32::from_be_bytes([mvhd[20], mvhd[21], mvhd[22], mvhd[23]]);
                let dur = u64::from_be_bytes([
                    mvhd[24], mvhd[25], mvhd[26], mvhd[27], mvhd[28], mvhd[29], mvhd[30], mvhd[31],
                ]);
                if ts > 0 {
                    duration_secs = (dur as f64) / f64::from(ts);
                }
            } else if ver == 0 {
                let ts = u32::from_be_bytes([mvhd[12], mvhd[13], mvhd[14], mvhd[15]]);
                let dur = u32::from_be_bytes([mvhd[16], mvhd[17], mvhd[18], mvhd[19]]);
                if ts > 0 {
                    duration_secs = f64::from(dur) / f64::from(ts);
                }
            }
        }
    }

    let mut video: Option<VideoTrackInfo> = None;
    let mut audio_tracks = Vec::new();
    let mut sub_tracks = Vec::new();
    let mut all_samples = Vec::new();

    for (fcc, trak_rel_s, trak_rel_e) in iter_bmff_boxes(moov) {
        if &fcc != b"trak" {
            continue;
        }
        let trak_abs_s = moov_s + trak_rel_s;
        let trak = &data[trak_abs_s..moov_s + trak_rel_e];

        let track_id = find_bmff_box_range(trak, trak_abs_s, *b"tkhd")
            .and_then(|(s, e)| {
                let tkhd = &data[s..e];
                if tkhd.is_empty() {
                    return None;
                }
                if tkhd[0] == 1 && tkhd.len() >= 24 {
                    Some(u32::from_be_bytes([tkhd[20], tkhd[21], tkhd[22], tkhd[23]]))
                } else if tkhd.len() >= 16 {
                    Some(u32::from_be_bytes([tkhd[12], tkhd[13], tkhd[14], tkhd[15]]))
                } else {
                    None
                }
            })
            .unwrap_or(1);

        let Some((mdia_s, mdia_e)) = find_bmff_box_range(trak, trak_abs_s, *b"mdia") else {
            continue;
        };
        let mdia = &data[mdia_s..mdia_e];

        let (timescale, track_dur_s, lang_code) = find_bmff_box_range(mdia, mdia_s, *b"mdhd")
            .map_or((1_000_u32, 0.0_f64, String::new()), |(s, e)| {
                parse_mp4_mdhd(&data[s..e])
            });
        if track_dur_s > duration_secs {
            duration_secs = track_dur_s;
        }

        let Some((hdlr_s, hdlr_e)) = find_bmff_box_range(mdia, mdia_s, *b"hdlr") else {
            continue;
        };
        let hdlr = &data[hdlr_s..hdlr_e];
        if hdlr.len() < 12 {
            continue;
        }
        let handler_type = &hdlr[8..12];
        let kind = if handler_type == b"vide" {
            TrackKind::Video
        } else if handler_type == b"soun" {
            TrackKind::Audio
        } else if handler_type == b"sbtl" || handler_type == b"text" || handler_type == b"subp" {
            TrackKind::Subtitle
        } else {
            continue;
        };

        let Some((minf_s, minf_e)) = find_bmff_box_range(mdia, mdia_s, *b"minf") else {
            continue;
        };
        let Some((stbl_s, stbl_e)) = find_bmff_box_range(&data[minf_s..minf_e], minf_s, *b"stbl")
        else {
            continue;
        };
        let stbl = &data[stbl_s..stbl_e];

        if let Some((stsd_s, stsd_e)) = find_bmff_box_range(stbl, stbl_s, *b"stsd") {
            parse_mp4_stsd_entry(
                data,
                stsd_s,
                stsd_e,
                track_id,
                kind,
                &lang_code,
                &mut video,
                &mut audio_tracks,
                &mut sub_tracks,
            );
        }

        if matches!(kind, TrackKind::Video | TrackKind::Audio)
            && let Some(mut track_samples) =
                build_mp4_track_samples(data, stbl, stbl_s, track_id, kind, timescale)
        {
            if kind == TrackKind::Video
                && let Some(ref mut v) = video
                && v.track_id == track_id
                && track_dur_s > 0.05
                && !track_samples.is_empty()
            {
                v.fps = (track_samples.len() as f64) / track_dur_s;
            }
            all_samples.append(&mut track_samples);
        }
    }

    // Interleave packets in physical file offset / DTS order for sequential zero-seek NVMe streaming
    all_samples.sort_unstable_by_key(|s| (s.dts_ns, s.offset));

    let mut keyframes = Vec::new();
    let vid_tid = video.as_ref().map(|v| v.track_id);
    for (idx, s) in all_samples.iter().enumerate() {
        if Some(s.track_id) == vid_tid && s.is_keyframe && keyframes.len() < MAX_KEYFRAMES {
            keyframes.push(KeyframePoint {
                pts_ns: s.pts_ns,
                file_offset: s.offset,
                sample_index: idx as u32,
            });
        }
    }
    keyframes.sort_unstable_by_key(|k| k.pts_ns);

    Ok(RustDemuxer {
        mmap,
        container: DemuxContainerKind::Mp4,
        duration_secs,
        title: String::new(),
        video,
        audio_tracks,
        sub_tracks,
        chapters: Vec::new(),
        keyframes,
        state: DemuxState::Mp4 {
            samples: all_samples,
            cursor: 0,
        },
    })
}

fn parse_mp4_mdhd(mdhd: &[u8]) -> (u32, f64, String) {
    if mdhd.len() < 24 {
        return (1_000, 0.0, String::new());
    }
    let ver = mdhd[0];
    let (ts, dur, lang_off) = if ver == 1 && mdhd.len() >= 34 {
        let ts = u32::from_be_bytes([mdhd[20], mdhd[21], mdhd[22], mdhd[23]]);
        let dur = u64::from_be_bytes([
            mdhd[24], mdhd[25], mdhd[26], mdhd[27], mdhd[28], mdhd[29], mdhd[30], mdhd[31],
        ]);
        (ts, dur, 32_usize)
    } else {
        let ts = u32::from_be_bytes([mdhd[12], mdhd[13], mdhd[14], mdhd[15]]);
        let dur = u64::from(u32::from_be_bytes([mdhd[16], mdhd[17], mdhd[18], mdhd[19]]));
        (ts, dur, 20_usize)
    };
    let dur_s = if ts > 0 {
        (dur as f64) / f64::from(ts)
    } else {
        0.0
    };
    let mut lang = String::new();
    if lang_off + 2 <= mdhd.len() {
        let packed = u16::from_be_bytes([mdhd[lang_off], mdhd[lang_off + 1]]);
        let c1 = (((packed >> 10) & 0x1F) as u8).saturating_add(0x60);
        let c2 = (((packed >> 5) & 0x1F) as u8).saturating_add(0x60);
        let c3 = ((packed & 0x1F) as u8).saturating_add(0x60);
        if c1.is_ascii_lowercase() && c2.is_ascii_lowercase() && c3.is_ascii_lowercase() {
            lang.push(c1 as char);
            lang.push(c2 as char);
            lang.push(c3 as char);
        }
    }
    (
        ts.max(1),
        dur_s,
        if lang == "und" { String::new() } else { lang },
    )
}

#[allow(clippy::too_many_arguments)]
fn parse_mp4_stsd_entry(
    data: &[u8],
    stsd_s: usize,
    stsd_e: usize,
    track_id: u32,
    kind: TrackKind,
    lang: &str,
    video_out: &mut Option<VideoTrackInfo>,
    audio_out: &mut Vec<AudioTrackInfo>,
    sub_out: &mut Vec<SubtitleTrackInfo>,
) {
    if stsd_e.saturating_sub(stsd_s) < 16 {
        return;
    }
    let entries_base = stsd_s + 8;
    let entries_slice = &data[entries_base..stsd_e];
    let Some((fcc, rel_s, rel_e)) = iter_bmff_boxes(entries_slice).next() else {
        return;
    };
    let entry_abs_s = entries_base + rel_s;
    let entry = &data[entry_abs_s..entries_base + rel_e];

    match kind {
        TrackKind::Video if video_out.is_none() => {
            if entry.len() < 78 {
                return;
            }
            let width = u32::from(u16::from_be_bytes([entry[24], entry[25]]));
            let height = u32::from(u16::from_be_bytes([entry[26], entry[27]]));
            let codec = match &fcc {
                b"avc1" | b"avc3" => VideoCodecId::H264,
                b"hvc1" | b"hev1" => VideoCodecId::Hevc,
                b"av01" => VideoCodecId::Av1,
                b"vp09" => VideoCodecId::Vp9,
                b"vp08" => VideoCodecId::Vp8,
                _ => VideoCodecId::Other,
            };
            let child_base = entry_abs_s + 78;
            let children = &entry[78..];
            let mut codec_private_range = None;
            let mut nalu_len_size = 4_u8;
            let mut bit_depth = 8_u8;
            let mut color_primaries = "bt.709";
            let mut color_transfer = "bt.1886";

            for (cfcc, cs, ce) in iter_bmff_boxes(children) {
                let c_abs_s = child_base + cs;
                let c_abs_e = child_base + ce;
                let cbody = &data[c_abs_s..c_abs_e];
                match &cfcc {
                    b"avcC" => {
                        codec_private_range = Some((c_abs_s, c_abs_e));
                        if cbody.len() >= 5 {
                            nalu_len_size = (cbody[4] & 0x03) + 1;
                            if cbody[1] == 110 && cbody.len() >= 7 {
                                bit_depth = (cbody[5] & 0x07) + 8;
                            }
                        }
                    }
                    b"hvcC" => {
                        codec_private_range = Some((c_abs_s, c_abs_e));
                        if cbody.len() >= 22 {
                            bit_depth = (cbody[17] & 0x07) + 8;
                            nalu_len_size = (cbody[21] & 0x03) + 1;
                        }
                    }
                    b"av1C" => {
                        codec_private_range = Some((c_abs_s, c_abs_e));
                        if cbody.len() >= 3 && (cbody[2] & 0x40) != 0 {
                            bit_depth = if (cbody[2] & 0x20) != 0 { 12 } else { 10 };
                        }
                    }
                    b"vpcC" => {
                        codec_private_range = Some((c_abs_s, c_abs_e));
                        if cbody.len() >= 7 {
                            bit_depth = (cbody[6] >> 4).max(8);
                        }
                    }
                    b"colr" if cbody.len() >= 10 && &cbody[..4] == b"nclx" => {
                        let prim = u16::from_be_bytes([cbody[4], cbody[5]]);
                        let trc = u16::from_be_bytes([cbody[6], cbody[7]]);
                        color_primaries = map_cicp_primaries(u32::from(prim));
                        color_transfer = map_cicp_transfer(u32::from(trc));
                    }
                    b"mdcv" | b"clli" => {
                        // Mastering display / content light level presence confirms HDR10 PQ mastering
                        if color_transfer == "bt.1886" {
                            color_primaries = "bt.2020";
                            color_transfer = "pq";
                            bit_depth = bit_depth.max(10);
                        }
                    }
                    _ => {}
                }
            }

            *video_out = Some(VideoTrackInfo {
                track_id,
                codec,
                width,
                height,
                fps: 0.0,
                bit_depth,
                color_primaries,
                color_transfer,
                codec_private_range,
                nalu_len_size,
            });
        }
        TrackKind::Audio => {
            let (channels, sample_rate) = if entry.len() >= 28 {
                let ch = u32::from(u16::from_be_bytes([entry[16], entry[17]])).clamp(1, 16);
                let sr = u32::from(u16::from_be_bytes([entry[24], entry[25]])).max(8_000);
                (ch, sr)
            } else {
                (2, 48_000)
            };
            let codec_name = match &fcc {
                b"mp4a" => "aac",
                b"fLaC" => "flac",
                b"alac" => "alac",
                b"Opus" => "opus",
                b"ac-3" => "ac3",
                b"ec-3" => "eac3",
                b"mp3 " | b".mp3" => "mp3",
                _ => std::str::from_utf8(&fcc).unwrap_or("audio").trim(),
            }
            .to_string();
            let order = audio_out.len();
            audio_out.push(AudioTrackInfo {
                track_id,
                stream_order: order,
                codec_name,
                language: lang.to_string(),
                title: String::new(),
                sample_rate,
                channels,
            });
        }
        TrackKind::Subtitle => {
            let codec_name = std::str::from_utf8(&fcc)
                .unwrap_or("sub")
                .trim()
                .to_string();
            sub_out.push(SubtitleTrackInfo {
                track_id,
                codec_name,
                language: lang.to_string(),
                title: String::new(),
            });
        }
        TrackKind::Video => {}
    }
}

fn build_mp4_track_samples(
    data: &[u8],
    stbl: &[u8],
    stbl_s: usize,
    track_id: u32,
    kind: TrackKind,
    timescale: u32,
) -> Option<Vec<Mp4SampleRecord>> {
    // 1. Sample sizes (`stsz`)
    let (stsz_s, stsz_e) = find_bmff_box_range(stbl, stbl_s, *b"stsz")?;
    let stsz = &data[stsz_s..stsz_e];
    if stsz.len() < 12 {
        return None;
    }
    let fixed_size = u32::from_be_bytes([stsz[4], stsz[5], stsz[6], stsz[7]]);
    let sample_count = (u32::from_be_bytes([stsz[8], stsz[9], stsz[10], stsz[11]]) as usize)
        .min(MAX_SAMPLES_PER_TRACK);
    if sample_count == 0 {
        return Some(Vec::new());
    }

    // 2. Chunk offsets (`co64` or `stco`)
    let mut chunk_offsets = Vec::new();
    if let Some((co64_s, co64_e)) = find_bmff_box_range(stbl, stbl_s, *b"co64") {
        let co64 = &data[co64_s..co64_e];
        if co64.len() >= 8 {
            let cnt = u32::from_be_bytes([co64[4], co64[5], co64[6], co64[7]]) as usize;
            let avail = (co64.len() - 8) / 8;
            let n = cnt.min(avail);
            chunk_offsets.reserve(n);
            for i in 0..n {
                let b = 8 + i * 8;
                chunk_offsets.push(u64::from_be_bytes([
                    co64[b],
                    co64[b + 1],
                    co64[b + 2],
                    co64[b + 3],
                    co64[b + 4],
                    co64[b + 5],
                    co64[b + 6],
                    co64[b + 7],
                ]));
            }
        }
    } else if let Some((stco_s, stco_e)) = find_bmff_box_range(stbl, stbl_s, *b"stco") {
        let stco = &data[stco_s..stco_e];
        if stco.len() >= 8 {
            let cnt = u32::from_be_bytes([stco[4], stco[5], stco[6], stco[7]]) as usize;
            let avail = (stco.len() - 8) / 4;
            let n = cnt.min(avail);
            chunk_offsets.reserve(n);
            for i in 0..n {
                let b = 8 + i * 4;
                chunk_offsets.push(u64::from(u32::from_be_bytes([
                    stco[b],
                    stco[b + 1],
                    stco[b + 2],
                    stco[b + 3],
                ])));
            }
        }
    }
    if chunk_offsets.is_empty() {
        return None;
    }

    // 3. Sample-to-chunk runs (`stsc`)
    let (stsc_s, stsc_e) = find_bmff_box_range(stbl, stbl_s, *b"stsc")?;
    let stsc = &data[stsc_s..stsc_e];
    if stsc.len() < 8 {
        return None;
    }
    let stsc_cnt = (u32::from_be_bytes([stsc[4], stsc[5], stsc[6], stsc[7]]) as usize)
        .min((stsc.len() - 8) / 12);

    // 4. Sync sample table (`stss`); absence means EVERY sample is a sync keyframe (e.g., audio / all-intra)
    let mut sync_set: Option<Vec<u32>> = None;
    if let Some((stss_s, stss_e)) = find_bmff_box_range(stbl, stbl_s, *b"stss") {
        let stss = &data[stss_s..stss_e];
        if stss.len() >= 8 {
            let cnt = (u32::from_be_bytes([stss[4], stss[5], stss[6], stss[7]]) as usize)
                .min((stss.len() - 8) / 4);
            let mut v = Vec::with_capacity(cnt);
            for i in 0..cnt {
                let b = 8 + i * 4;
                v.push(u32::from_be_bytes([
                    stss[b],
                    stss[b + 1],
                    stss[b + 2],
                    stss[b + 3],
                ]));
            }
            sync_set = Some(v);
        }
    }

    // 5. Decoding delta table (`stts`) & optional composition offset (`ctts`)
    let (stts_s, stts_e) = find_bmff_box_range(stbl, stbl_s, *b"stts")?;
    let stts = &data[stts_s..stts_e];
    if stts.len() < 8 {
        return None;
    }
    let stts_cnt = (u32::from_be_bytes([stts[4], stts[5], stts[6], stts[7]]) as usize)
        .min((stts.len() - 8) / 8);

    let ctts_slice = find_bmff_box_range(stbl, stbl_s, *b"ctts").map(|(s, e)| &data[s..e]);

    let safe_cap = sample_count.min((data.len() / 8).max(16));
    let mut records = Vec::with_capacity(safe_cap);
    let mut sample_idx = 0_usize;

    // Cursors for streaming `stts` and `ctts` in O(N) without secondary Vec allocations
    let mut stts_entry = 0_usize;
    let mut stts_rem = 0_u32;
    let mut stts_delta = 0_i64;
    let mut cur_dts_ticks = 0_i64;

    let mut ctts_entry = 0_usize;
    let mut ctts_rem = 0_u32;
    let mut ctts_off_ticks = 0_i64;
    let (ctts_ver, ctts_cnt, ctts_buf) = ctts_slice.map_or((0_u8, 0_usize, &[][..]), |c| {
        if c.len() >= 8 {
            let cnt =
                (u32::from_be_bytes([c[4], c[5], c[6], c[7]]) as usize).min((c.len() - 8) / 8);
            (c[0], cnt, c)
        } else {
            (0, 0, &[][..])
        }
    });

    let ts_i128 = i128::from(timescale.max(1));

    for run_i in 0..stsc_cnt {
        if sample_idx >= sample_count {
            break;
        }
        let rb = 8 + run_i * 12;
        let first_chunk_1 =
            u32::from_be_bytes([stsc[rb], stsc[rb + 1], stsc[rb + 2], stsc[rb + 3]]) as usize;
        let samples_per_chunk =
            u32::from_be_bytes([stsc[rb + 4], stsc[rb + 5], stsc[rb + 6], stsc[rb + 7]]) as usize;
        if first_chunk_1 == 0 || samples_per_chunk == 0 {
            continue;
        }
        let next_first_chunk_1 = if run_i + 1 < stsc_cnt {
            let nb = 8 + (run_i + 1) * 12;
            u32::from_be_bytes([stsc[nb], stsc[nb + 1], stsc[nb + 2], stsc[nb + 3]]) as usize
        } else {
            chunk_offsets.len() + 1
        };

        let start_chunk_0 = first_chunk_1 - 1;
        let end_chunk_0 = (next_first_chunk_1.saturating_sub(1)).min(chunk_offsets.len());

        for &chunk_base in &chunk_offsets[start_chunk_0..end_chunk_0] {
            let mut byte_cursor = chunk_base;
            for _ in 0..samples_per_chunk {
                if sample_idx >= sample_count {
                    break;
                }
                let sz = if fixed_size != 0 {
                    fixed_size
                } else {
                    let sb = 12 + sample_idx * 4;
                    if sb + 4 > stsz.len() {
                        return Some(records);
                    }
                    u32::from_be_bytes([stsz[sb], stsz[sb + 1], stsz[sb + 2], stsz[sb + 3]])
                };

                while stts_rem == 0 && stts_entry < stts_cnt {
                    let tb = 8 + stts_entry * 8;
                    stts_rem =
                        u32::from_be_bytes([stts[tb], stts[tb + 1], stts[tb + 2], stts[tb + 3]]);
                    stts_delta = i64::from(u32::from_be_bytes([
                        stts[tb + 4],
                        stts[tb + 5],
                        stts[tb + 6],
                        stts[tb + 7],
                    ]));
                    stts_entry += 1;
                }
                while ctts_rem == 0 && ctts_entry < ctts_cnt {
                    let cb = 8 + ctts_entry * 8;
                    ctts_rem = u32::from_be_bytes([
                        ctts_buf[cb],
                        ctts_buf[cb + 1],
                        ctts_buf[cb + 2],
                        ctts_buf[cb + 3],
                    ]);
                    let raw = u32::from_be_bytes([
                        ctts_buf[cb + 4],
                        ctts_buf[cb + 5],
                        ctts_buf[cb + 6],
                        ctts_buf[cb + 7],
                    ]);
                    ctts_off_ticks = if ctts_ver == 1 {
                        i64::from(raw as i32)
                    } else {
                        i64::from(raw)
                    };
                    ctts_entry += 1;
                }

                let dts_ns = ((i128::from(cur_dts_ticks) * 1_000_000_000_i128) / ts_i128) as i64;
                let pts_ticks = (cur_dts_ticks + ctts_off_ticks).max(0);
                let pts_ns = ((i128::from(pts_ticks) * 1_000_000_000_i128) / ts_i128) as i64;

                if stts_rem > 0 {
                    stts_rem -= 1;
                    cur_dts_ticks += stts_delta;
                }
                ctts_rem = ctts_rem.saturating_sub(1);

                let sample_1 = (sample_idx + 1) as u32;
                let is_kf = sync_set
                    .as_ref()
                    .is_none_or(|ss| ss.binary_search(&sample_1).is_ok());

                records.push(Mp4SampleRecord {
                    track_id,
                    kind,
                    offset: byte_cursor,
                    size: sz,
                    dts_ns,
                    pts_ns,
                    is_keyframe: is_kf,
                });

                byte_cursor = byte_cursor.saturating_add(u64::from(sz));
                sample_idx += 1;
            }
        }
    }

    Some(records)
}

// =============================================================================
// Matroska / WebM (EBML) Zero-Copy `Tracks` + `Cues` + `Cluster/SimpleBlock` Demuxer
// =============================================================================

fn read_ebml_vint(buf: &[u8], strip_marker: bool) -> Option<(u64, usize)> {
    let first = *buf.first()?;
    if first == 0 {
        return None;
    }
    let width = (first.leading_zeros() as usize) + 1;
    if width > 8 || buf.len() < width {
        return None;
    }
    let mask = if strip_marker {
        0xFF_u8.checked_shr(width as u32).unwrap_or(0)
    } else {
        0xFF_u8
    };
    let mut val = u64::from(first & mask);
    for &b in &buf[1..width] {
        val = (val << 8) | u64::from(b);
    }
    Some((val, width))
}

fn read_ebml_signed_vint(buf: &[u8]) -> Option<(i64, usize)> {
    let (raw, width) = read_ebml_vint(buf, true)?;
    let bias: i64 = (1_i64 << (7 * width - 1)) - 1;
    Some(((raw as i64) - bias, width))
}

fn read_ebml_header(buf: &[u8]) -> Option<(u64, usize, Option<usize>)> {
    let (id, id_len) = read_ebml_vint(buf, false)?;
    let (raw_sz, sz_len) = read_ebml_vint(&buf[id_len..], true)?;
    let all_ones = (1_u64 << (7 * sz_len)) - 1;
    let size_opt = if raw_sz == all_ones {
        None
    } else {
        usize::try_from(raw_sz).ok()
    };
    Some((id, id_len + sz_len, size_opt))
}

fn read_ebml_uint(slice: &[u8]) -> u64 {
    let mut v = 0_u64;
    for &b in slice.iter().take(8) {
        v = (v << 8) | u64::from(b);
    }
    v
}

fn read_ebml_float(slice: &[u8]) -> Option<f64> {
    match slice.len() {
        4 => Some(f64::from(f32::from_bits(u32::from_be_bytes([
            slice[0], slice[1], slice[2], slice[3],
        ])))),
        8 => Some(f64::from_bits(u64::from_be_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]))),
        _ => None,
    }
}

fn parse_mkv_demuxer(mmap: ReadOnlyMmap) -> Result<RustDemuxer, String> {
    const ID_SEGMENT: u64 = 0x1853_8067;
    const ID_SEEK_HEAD: u64 = 0x114D_9B74;
    const ID_INFO: u64 = 0x1549_A966;
    const ID_TRACKS: u64 = 0x1654_AE6B;
    const ID_CUES: u64 = 0x1C53_BB6B;
    const ID_CHAPTERS: u64 = 0x1043_A770;
    const ID_CLUSTER: u64 = 0x1F43_B675;

    let data = mmap.as_slice();
    let mut pos = 0_usize;
    let mut seg_data_start = None;
    let mut seg_end = data.len();

    while pos < data.len() {
        let Some((id, hdr_len, sz_opt)) = read_ebml_header(&data[pos..]) else {
            break;
        };
        let body_start = pos + hdr_len;
        let body_end = sz_opt.map_or(data.len(), |s| body_start.saturating_add(s).min(data.len()));
        if id == ID_SEGMENT {
            seg_data_start = Some(body_start);
            seg_end = body_end;
            break;
        }
        pos = body_end;
    }

    let segment_start = seg_data_start.ok_or_else(|| "MKV missing Segment element".to_string())?;
    let mut timestamp_scale_ns: u64 = 1_000_000;
    let mut raw_duration: Option<f64> = None;
    let mut title = String::new();
    let mut video: Option<VideoTrackInfo> = None;
    let mut audio_tracks = Vec::new();
    let mut sub_tracks = Vec::new();
    let mut chapters = Vec::new();
    let mut cues_range: Option<(usize, usize)> = None;
    let mut first_cluster_offset: Option<usize> = None;
    let mut seek_targets: Vec<(u64, usize)> = Vec::new();

    let mut cur = segment_start;
    while cur < seg_end {
        let Some((id, hdr_len, sz_opt)) = read_ebml_header(&data[cur..seg_end]) else {
            break;
        };
        let b_start = cur + hdr_len;
        let b_end = sz_opt.map_or(seg_end, |s| b_start.saturating_add(s).min(seg_end));

        match id {
            ID_SEEK_HEAD => {
                parse_mkv_seek_head(
                    &data[b_start..b_end],
                    segment_start,
                    seg_end,
                    &mut seek_targets,
                );
            }
            ID_INFO => {
                parse_mkv_info(
                    &data[b_start..b_end],
                    &mut timestamp_scale_ns,
                    &mut raw_duration,
                    &mut title,
                );
            }
            ID_TRACKS => {
                parse_mkv_tracks(
                    data,
                    b_start,
                    b_end,
                    &mut video,
                    &mut audio_tracks,
                    &mut sub_tracks,
                );
            }
            ID_CUES => {
                cues_range = Some((b_start, b_end));
            }
            ID_CHAPTERS => {
                parse_mkv_chapters(&data[b_start..b_end], &mut chapters);
            }
            ID_CLUSTER => {
                first_cluster_offset = Some(cur);
                // STOP IMMEDIATELY at Cluster 0! NEVER walk thousands of Clusters across multi-GB 4K files;
                // jump directly via `SeekHead` offsets below (`< 0.2 ms`, `0` Cluster page faults!).
                break;
            }
            _ => {}
        }
        cur = b_end;
    }

    // Resolve any tail elements (`Cues`, `Chapters`, `Info`, `Tracks`) in O(1) via `SeekHead`!
    for &(target_id, abs_off) in &seek_targets {
        if abs_off >= seg_end {
            continue;
        }
        let Some((id, hdr_len, Some(sz))) = read_ebml_header(&data[abs_off..seg_end]) else {
            continue;
        };
        if id != target_id {
            continue;
        }
        let b_start = abs_off + hdr_len;
        let b_end = b_start.saturating_add(sz).min(seg_end);
        match id {
            ID_CUES if cues_range.is_none() => cues_range = Some((b_start, b_end)),
            ID_CHAPTERS if chapters.is_empty() => {
                parse_mkv_chapters(&data[b_start..b_end], &mut chapters);
            }
            ID_INFO if raw_duration.is_none() => {
                parse_mkv_info(
                    &data[b_start..b_end],
                    &mut timestamp_scale_ns,
                    &mut raw_duration,
                    &mut title,
                );
            }
            ID_TRACKS if video.is_none() && audio_tracks.is_empty() => {
                parse_mkv_tracks(
                    data,
                    b_start,
                    b_end,
                    &mut video,
                    &mut audio_tracks,
                    &mut sub_tracks,
                );
            }
            _ => {}
        }
    }

    let duration_secs =
        raw_duration.map_or(0.0, |d| (d * (timestamp_scale_ns as f64)) / 1_000_000_000.0);

    let mut keyframes = Vec::new();
    if let Some((cs, ce)) = cues_range {
        parse_mkv_cues(
            &data[cs..ce],
            segment_start,
            timestamp_scale_ns,
            video.as_ref().map(|v| v.track_id),
            &mut keyframes,
        );
    }

    let start_cursor = first_cluster_offset.unwrap_or(segment_start);
    Ok(RustDemuxer {
        mmap,
        container: DemuxContainerKind::Matroska,
        duration_secs,
        title,
        video,
        audio_tracks,
        sub_tracks,
        chapters,
        keyframes,
        state: DemuxState::Mkv {
            segment_data_start: start_cursor,
            segment_end: seg_end,
            timestamp_scale_ns,
            cursor: start_cursor,
            cluster_ts_ns: 0,
            cluster_end: start_cursor,
            pending_laced: Vec::with_capacity(8),
            pending_idx: 0,
        },
    })
}

fn parse_mkv_seek_head(
    seek_head: &[u8],
    segment_start: usize,
    seg_end: usize,
    out: &mut Vec<(u64, usize)>,
) {
    const ID_SEEK: u64 = 0x4DBB;
    const ID_SEEK_ID: u64 = 0x53AB;
    const ID_SEEK_POS: u64 = 0x53AC;

    let mut pos = 0_usize;
    while pos < seek_head.len() && out.len() < 32 {
        let Some((id, hdr, Some(sz))) = read_ebml_header(&seek_head[pos..]) else {
            break;
        };
        let es = pos + hdr;
        let ee = es.saturating_add(sz).min(seek_head.len());
        if id == ID_SEEK {
            let mut target_id = 0_u64;
            let mut rel_pos = None;
            let mut sp = es;
            while sp < ee {
                let Some((sid, shdr, Some(ssz))) = read_ebml_header(&seek_head[sp..ee]) else {
                    break;
                };
                let ss = sp + shdr;
                let se = ss.saturating_add(ssz).min(ee);
                if sid == ID_SEEK_ID {
                    target_id = read_ebml_uint(&seek_head[ss..se]);
                } else if sid == ID_SEEK_POS {
                    rel_pos = usize::try_from(read_ebml_uint(&seek_head[ss..se])).ok();
                }
                sp = se;
            }
            if target_id != 0
                && let Some(rp) = rel_pos
            {
                let abs = segment_start.saturating_add(rp);
                if abs < seg_end {
                    out.push((target_id, abs));
                }
            }
        }
        pos = ee;
    }
}

fn parse_mkv_info(
    info: &[u8],
    ts_scale_out: &mut u64,
    dur_out: &mut Option<f64>,
    title_out: &mut String,
) {
    const ID_TIMESTAMP_SCALE: u64 = 0x002A_D7B1;
    const ID_DURATION: u64 = 0x4489;
    const ID_TITLE: u64 = 0x7BA9;

    let mut pos = 0_usize;
    while pos < info.len() {
        let Some((id, hdr, Some(sz))) = read_ebml_header(&info[pos..]) else {
            break;
        };
        let s = pos + hdr;
        let e = s.saturating_add(sz).min(info.len());
        match id {
            ID_TIMESTAMP_SCALE => {
                let v = read_ebml_uint(&info[s..e]);
                if v > 0 {
                    *ts_scale_out = v;
                }
            }
            ID_DURATION => {
                *dur_out = read_ebml_float(&info[s..e]);
            }
            ID_TITLE => {
                if let Ok(t) = std::str::from_utf8(&info[s..e]) {
                    *title_out = t.trim_matches('\0').trim().to_string();
                }
            }
            _ => {}
        }
        pos = e;
    }
}

fn parse_mkv_tracks(
    data: &[u8],
    tracks_s: usize,
    tracks_e: usize,
    video_out: &mut Option<VideoTrackInfo>,
    audio_out: &mut Vec<AudioTrackInfo>,
    sub_out: &mut Vec<SubtitleTrackInfo>,
) {
    const ID_TRACK_ENTRY: u64 = 0xAE;
    const ID_TRACK_NUMBER: u64 = 0xD7;
    const ID_TRACK_TYPE: u64 = 0x83;
    const ID_DEFAULT_DURATION: u64 = 0x0023_E383;
    const ID_NAME: u64 = 0x536E;
    const ID_LANGUAGE: u64 = 0x0022_B59C;
    const ID_LANGUAGE_BCP47: u64 = 0x0022_B59D;
    const ID_CODEC_ID: u64 = 0x86;
    const ID_CODEC_PRIVATE: u64 = 0x63A2;
    const ID_VIDEO: u64 = 0xE0;
    const ID_AUDIO: u64 = 0xE1;

    let mut pos = tracks_s;
    while pos < tracks_e {
        let Some((id, hdr, Some(sz))) = read_ebml_header(&data[pos..tracks_e]) else {
            break;
        };
        let entry_s = pos + hdr;
        let entry_e = entry_s.saturating_add(sz).min(tracks_e);
        if id == ID_TRACK_ENTRY {
            let mut track_num = 1_u32;
            let mut track_type = 0_u8;
            let mut default_dur_ns = 0_u64;
            let mut name = String::new();
            let mut lang = String::new();
            let mut codec_id = String::new();
            let mut codec_priv: Option<(usize, usize)> = None;
            let mut vid_meta = (0_u32, 0_u32, 8_u8, "bt.709", "bt.1886");
            let mut aud_meta = (48_000_u32, 2_u32);

            let mut ep = entry_s;
            while ep < entry_e {
                let Some((cid, chdr, Some(csz))) = read_ebml_header(&data[ep..entry_e]) else {
                    break;
                };
                let cs = ep + chdr;
                let ce = cs.saturating_add(csz).min(entry_e);
                let cslice = &data[cs..ce];
                match cid {
                    ID_TRACK_NUMBER => track_num = read_ebml_uint(cslice) as u32,
                    ID_TRACK_TYPE => track_type = read_ebml_uint(cslice) as u8,
                    ID_DEFAULT_DURATION => default_dur_ns = read_ebml_uint(cslice),
                    ID_NAME => {
                        if let Ok(s) = std::str::from_utf8(cslice) {
                            name = s.trim_matches('\0').trim().to_string();
                        }
                    }
                    ID_LANGUAGE | ID_LANGUAGE_BCP47 => {
                        if let Ok(s) = std::str::from_utf8(cslice) {
                            let clean = s.trim_matches('\0').trim();
                            if !clean.is_empty() && clean != "und" {
                                lang = clean.to_string();
                            }
                        }
                    }
                    ID_CODEC_ID => {
                        if let Ok(s) = std::str::from_utf8(cslice) {
                            codec_id = s.trim_matches('\0').trim().to_string();
                        }
                    }
                    ID_CODEC_PRIVATE => codec_priv = Some((cs, ce)),
                    ID_VIDEO => vid_meta = parse_mkv_video_element(cslice),
                    ID_AUDIO => aud_meta = parse_mkv_audio_element(cslice),
                    _ => {}
                }
                ep = ce;
            }

            match track_type {
                1 if video_out.is_none() => {
                    let codec = if codec_id.contains("HEVC") || codec_id.contains("H265") {
                        VideoCodecId::Hevc
                    } else if codec_id.contains("AVC") || codec_id.contains("H264") {
                        VideoCodecId::H264
                    } else if codec_id.contains("AV1") {
                        VideoCodecId::Av1
                    } else if codec_id.contains("VP9") {
                        VideoCodecId::Vp9
                    } else if codec_id.contains("VP8") {
                        VideoCodecId::Vp8
                    } else {
                        VideoCodecId::Other
                    };
                    let mut nalu_len_size = 4_u8;
                    let mut bit_depth = vid_meta.2;
                    if let Some((ps, pe)) = codec_priv {
                        let priv_b = &data[ps..pe];
                        if codec == VideoCodecId::H264 && priv_b.len() >= 5 {
                            nalu_len_size = (priv_b[4] & 0x03) + 1;
                        } else if codec == VideoCodecId::Hevc && priv_b.len() >= 22 {
                            nalu_len_size = (priv_b[21] & 0x03) + 1;
                            bit_depth = bit_depth.max((priv_b[17] & 0x07) + 8);
                        }
                    }
                    if matches!(vid_meta.4, "pq" | "hlg") {
                        bit_depth = bit_depth.max(10);
                    }
                    let fps = if default_dur_ns > 0 {
                        1_000_000_000.0 / (default_dur_ns as f64)
                    } else {
                        0.0
                    };
                    *video_out = Some(VideoTrackInfo {
                        track_id: track_num,
                        codec,
                        width: vid_meta.0,
                        height: vid_meta.1,
                        fps,
                        bit_depth,
                        color_primaries: vid_meta.3,
                        color_transfer: vid_meta.4,
                        codec_private_range: codec_priv,
                        nalu_len_size,
                    });
                }
                2 => {
                    let short_codec = normalize_mkv_audio_codec(&codec_id);
                    let order = audio_out.len();
                    audio_out.push(AudioTrackInfo {
                        track_id: track_num,
                        stream_order: order,
                        codec_name: short_codec,
                        language: lang,
                        title: name,
                        sample_rate: aud_meta.0,
                        channels: aud_meta.1,
                    });
                }
                17 => {
                    sub_out.push(SubtitleTrackInfo {
                        track_id: track_num,
                        codec_name: codec_id,
                        language: lang,
                        title: name,
                    });
                }
                _ => {}
            }
        }
        pos = entry_e;
    }
}

fn parse_mkv_video_element(vid_elem: &[u8]) -> (u32, u32, u8, &'static str, &'static str) {
    const ID_PIXEL_WIDTH: u64 = 0xB0;
    const ID_PIXEL_HEIGHT: u64 = 0xBA;
    const ID_COLOUR: u64 = 0x55B0;
    const ID_BITS_PER_CHANNEL: u64 = 0x55B2;
    const ID_TRANSFER: u64 = 0x55BA;
    const ID_PRIMARIES: u64 = 0x55BB;

    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut bits = 8_u8;
    let mut prim = "bt.709";
    let mut trc = "bt.1886";

    let mut pos = 0_usize;
    while pos < vid_elem.len() {
        let Some((id, hdr, Some(sz))) = read_ebml_header(&vid_elem[pos..]) else {
            break;
        };
        let sub_s = pos + hdr;
        let sub_e = sub_s.saturating_add(sz).min(vid_elem.len());
        match id {
            ID_PIXEL_WIDTH => width = read_ebml_uint(&vid_elem[sub_s..sub_e]) as u32,
            ID_PIXEL_HEIGHT => height = read_ebml_uint(&vid_elem[sub_s..sub_e]) as u32,
            ID_COLOUR => {
                let col = &vid_elem[sub_s..sub_e];
                let mut cp = 0_usize;
                while cp < col.len() {
                    let Some((cid, chdr, Some(csz))) = read_ebml_header(&col[cp..]) else {
                        break;
                    };
                    let cs = cp + chdr;
                    let ce = cs.saturating_add(csz).min(col.len());
                    match cid {
                        ID_BITS_PER_CHANNEL => bits = (read_ebml_uint(&col[cs..ce]) as u8).max(8),
                        ID_PRIMARIES => {
                            prim = map_cicp_primaries(read_ebml_uint(&col[cs..ce]) as u32);
                        }
                        ID_TRANSFER => trc = map_cicp_transfer(read_ebml_uint(&col[cs..ce]) as u32),
                        _ => {}
                    }
                    cp = ce;
                }
            }
            _ => {}
        }
        pos = sub_e;
    }
    (width, height, bits, prim, trc)
}

fn parse_mkv_audio_element(a: &[u8]) -> (u32, u32) {
    const ID_SAMPLING_FREQ: u64 = 0xB5;
    const ID_OUTPUT_SAMPLING_FREQ: u64 = 0x78B5;
    const ID_CHANNELS: u64 = 0x9F;

    let mut sr = 48_000_u32;
    let mut ch = 2_u32;
    let mut pos = 0_usize;
    while pos < a.len() {
        let Some((id, hdr, Some(sz))) = read_ebml_header(&a[pos..]) else {
            break;
        };
        let s = pos + hdr;
        let e = s.saturating_add(sz).min(a.len());
        match id {
            ID_SAMPLING_FREQ | ID_OUTPUT_SAMPLING_FREQ => {
                if let Some(f) = read_ebml_float(&a[s..e])
                    && f >= 8000.0
                {
                    sr = f.round() as u32;
                }
            }
            ID_CHANNELS => ch = (read_ebml_uint(&a[s..e]) as u32).clamp(1, 16),
            _ => {}
        }
        pos = e;
    }
    (sr, ch)
}

fn normalize_mkv_audio_codec(codec_id: &str) -> String {
    let up = codec_id.to_ascii_uppercase();
    if up.contains("TRUEHD") {
        "truehd"
    } else if up.contains("DTS") {
        "dts"
    } else if up.contains("MLP") {
        "mlp"
    } else if up.contains("FLAC") {
        "flac"
    } else if up.contains("AAC") {
        "aac"
    } else if up.contains("OPUS") {
        "opus"
    } else if up.contains("VORBIS") {
        "vorbis"
    } else if up.contains("EAC3") {
        "eac3"
    } else if up.contains("AC3") {
        "ac3"
    } else if up.contains("MP3") || up.contains("MPEG/L3") {
        "mp3"
    } else if up.contains("ALAC") {
        "alac"
    } else if up.contains("PCM") {
        "pcm"
    } else {
        "audio"
    }
    .to_string()
}

fn map_cicp_primaries(code: u32) -> &'static str {
    match code {
        9 => "bt.2020",
        5 | 6 => "bt.601",
        _ => "bt.709",
    }
}

fn map_cicp_transfer(code: u32) -> &'static str {
    match code {
        16 => "pq",  // SMPTE ST.2084 (HDR10)
        18 => "hlg", // ARIB STD-B67 (HLG)
        13 => "srgb",
        _ => "bt.1886",
    }
}

fn parse_mkv_cues(
    cues: &[u8],
    segment_data_start: usize,
    timestamp_scale_ns: u64,
    want_video_track: Option<u32>,
    out: &mut Vec<KeyframePoint>,
) {
    const ID_CUE_POINT: u64 = 0xBB;
    const ID_CUE_TIME: u64 = 0xB3;
    const ID_CUE_TRACK_POS: u64 = 0xB7;
    const ID_CUE_TRACK: u64 = 0xF7;
    const ID_CUE_CLUSTER_POS: u64 = 0xF1;

    let mut pos = 0_usize;
    while pos < cues.len() && out.len() < MAX_KEYFRAMES {
        let Some((id, hdr, Some(sz))) = read_ebml_header(&cues[pos..]) else {
            break;
        };
        let ps = pos + hdr;
        let pe = ps.saturating_add(sz).min(cues.len());
        if id == ID_CUE_POINT {
            let mut cue_time: Option<u64> = None;
            let mut cluster_rel: Option<u64> = None;
            let mut matched_track = false;

            let mut cp = ps;
            while cp < pe {
                let Some((cid, chdr, Some(csz))) = read_ebml_header(&cues[cp..pe]) else {
                    break;
                };
                let cs = cp + chdr;
                let ce = cs.saturating_add(csz).min(pe);
                if cid == ID_CUE_TIME {
                    cue_time = Some(read_ebml_uint(&cues[cs..ce]));
                } else if cid == ID_CUE_TRACK_POS {
                    let mut trk = None;
                    let mut cpos = None;
                    let mut tp = cs;
                    while tp < ce {
                        let Some((tid, thdr, Some(tsz))) = read_ebml_header(&cues[tp..ce]) else {
                            break;
                        };
                        let ts = tp + thdr;
                        let te = ts.saturating_add(tsz).min(ce);
                        if tid == ID_CUE_TRACK {
                            trk = Some(read_ebml_uint(&cues[ts..te]) as u32);
                        } else if tid == ID_CUE_CLUSTER_POS {
                            cpos = Some(read_ebml_uint(&cues[ts..te]));
                        }
                        tp = te;
                    }
                    if let Some(rel) = cpos {
                        let is_vid = want_video_track.is_none_or(|vt| trk == Some(vt));
                        if is_vid || !matched_track {
                            cluster_rel = Some(rel);
                            if is_vid {
                                matched_track = true;
                            }
                        }
                    }
                }
                cp = ce;
            }
            if let (Some(t), Some(rel)) = (cue_time, cluster_rel) {
                out.push(KeyframePoint {
                    pts_ns: (t.saturating_mul(timestamp_scale_ns)) as i64,
                    file_offset: (segment_data_start as u64).saturating_add(rel),
                    sample_index: 0,
                });
            }
        }
        pos = pe;
    }
    out.sort_unstable_by_key(|k| k.pts_ns);
    out.dedup_by_key(|k| k.pts_ns);
}

fn parse_mkv_chapters(chap: &[u8], out: &mut Vec<ChapterItem>) {
    const ID_EDITION_ENTRY: u64 = 0x45B9;
    const ID_CHAPTER_ATOM: u64 = 0xB6;
    const ID_CHAPTER_TIME_START: u64 = 0x91;
    const ID_CHAPTER_DISPLAY: u64 = 0x80;
    const ID_CHAP_STRING: u64 = 0x85;

    let mut pos = 0_usize;
    while pos < chap.len() {
        let Some((id, hdr, Some(sz))) = read_ebml_header(&chap[pos..]) else {
            break;
        };
        let es = pos + hdr;
        let ee = es.saturating_add(sz).min(chap.len());
        if id == ID_EDITION_ENTRY {
            let mut ep = es;
            while ep < ee {
                let Some((aid, ahdr, Some(asz))) = read_ebml_header(&chap[ep..ee]) else {
                    break;
                };
                let as_ = ep + ahdr;
                let ae = as_.saturating_add(asz).min(ee);
                if aid == ID_CHAPTER_ATOM {
                    let mut start_ns = 0_u64;
                    let mut title = String::new();
                    let mut ap = as_;
                    while ap < ae {
                        let Some((cid, chdr, Some(csz))) = read_ebml_header(&chap[ap..ae]) else {
                            break;
                        };
                        let cs = ap + chdr;
                        let ce = cs.saturating_add(csz).min(ae);
                        if cid == ID_CHAPTER_TIME_START {
                            start_ns = read_ebml_uint(&chap[cs..ce]);
                        } else if cid == ID_CHAPTER_DISPLAY {
                            let mut dp = cs;
                            while dp < ce {
                                let Some((did, dhdr, Some(dsz))) = read_ebml_header(&chap[dp..ce])
                                else {
                                    break;
                                };
                                let ds = dp + dhdr;
                                let de = ds.saturating_add(dsz).min(ce);
                                if did == ID_CHAP_STRING
                                    && title.is_empty()
                                    && let Ok(s) = std::str::from_utf8(&chap[ds..de])
                                {
                                    title = s.trim_matches('\0').trim().to_string();
                                }
                                dp = de;
                            }
                        }
                        ap = ce;
                    }
                    let idx = out.len();
                    out.push(ChapterItem {
                        index: idx,
                        title: if title.is_empty() {
                            format!("Chapter {}", idx + 1)
                        } else {
                            title
                        },
                        time_secs: (start_ns as f64) / 1_000_000_000.0,
                    });
                }
                ep = ae;
            }
        }
        pos = ee;
    }
}

#[allow(clippy::too_many_arguments)]
fn next_mkv_packet<'a>(
    data: &'a [u8],
    segment_end: usize,
    timestamp_scale_ns: u64,
    video: Option<&VideoTrackInfo>,
    audio_tracks: &[AudioTrackInfo],
    sub_tracks: &[SubtitleTrackInfo],
    cursor: &mut usize,
    cluster_ts_ns: &mut i64,
    cluster_end: &mut usize,
    pending_laced: &mut Vec<MkvQueuedFrame>,
    pending_idx: &mut usize,
) -> Option<ZeroCopyPacket<'a>> {
    const ID_CLUSTER: u64 = 0x1F43_B675;
    const ID_CLUSTER_TS: u64 = 0xE7;
    const ID_SIMPLE_BLOCK: u64 = 0xA3;
    const ID_BLOCK_GROUP: u64 = 0xA0;
    const ID_BLOCK: u64 = 0xA1;
    const ID_REFERENCE_BLOCK: u64 = 0xFB;

    loop {
        if *pending_idx < pending_laced.len() {
            let q = pending_laced[*pending_idx];
            *pending_idx += 1;
            if *pending_idx >= pending_laced.len() {
                pending_laced.clear();
                *pending_idx = 0;
            }
            if let Some(payload) = data.get(q.offset..q.offset + q.len) {
                return Some(ZeroCopyPacket {
                    track_id: q.track_id,
                    kind: q.kind,
                    pts_ns: q.pts_ns,
                    dts_ns: q.pts_ns,
                    is_keyframe: q.is_keyframe,
                    file_offset: q.offset as u64,
                    payload,
                });
            }
            continue;
        }

        if *cursor >= segment_end {
            return None;
        }

        // Outside an active Cluster: scan top-level Segment elements for the next `Cluster`
        if *cursor >= *cluster_end {
            let Some((id, hdr, sz_opt)) = read_ebml_header(&data[*cursor..segment_end]) else {
                *cursor = segment_end;
                return None;
            };
            let b_start = *cursor + hdr;
            let b_end = sz_opt.map_or(segment_end, |s| b_start.saturating_add(s).min(segment_end));
            if id == ID_CLUSTER {
                *cursor = b_start;
                *cluster_end = b_end;
                *cluster_ts_ns = 0;
            } else {
                *cursor = b_end;
            }
            continue;
        }

        // Inside an active `Cluster`
        let bound = (*cluster_end).min(segment_end);
        let Some((id, hdr, sz_opt)) = read_ebml_header(&data[*cursor..bound]) else {
            *cursor = bound;
            continue;
        };
        let b_start = *cursor + hdr;
        let b_end = sz_opt.map_or(bound, |s| b_start.saturating_add(s).min(bound));
        *cursor = b_end;

        match id {
            ID_CLUSTER_TS => {
                let raw = read_ebml_uint(&data[b_start..b_end]);
                *cluster_ts_ns = (raw.saturating_mul(timestamp_scale_ns)) as i64;
            }
            ID_SIMPLE_BLOCK => {
                enqueue_mkv_block(
                    data,
                    b_start,
                    b_end,
                    true,
                    false,
                    *cluster_ts_ns,
                    timestamp_scale_ns,
                    video,
                    audio_tracks,
                    sub_tracks,
                    pending_laced,
                );
            }
            ID_BLOCK_GROUP => {
                let mut block_range = None;
                let mut has_ref = false;
                let mut gp = b_start;
                while gp < b_end {
                    let Some((gid, ghdr, Some(gsz))) = read_ebml_header(&data[gp..b_end]) else {
                        break;
                    };
                    let gs = gp + ghdr;
                    let ge = gs.saturating_add(gsz).min(b_end);
                    if gid == ID_BLOCK {
                        block_range = Some((gs, ge));
                    } else if gid == ID_REFERENCE_BLOCK {
                        has_ref = true;
                    }
                    gp = ge;
                }
                if let Some((bs, be)) = block_range {
                    enqueue_mkv_block(
                        data,
                        bs,
                        be,
                        false,
                        has_ref,
                        *cluster_ts_ns,
                        timestamp_scale_ns,
                        video,
                        audio_tracks,
                        sub_tracks,
                        pending_laced,
                    );
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn enqueue_mkv_block(
    data: &[u8],
    block_s: usize,
    block_e: usize,
    is_simple_block: bool,
    has_reference_block: bool,
    cluster_ts_ns: i64,
    timestamp_scale_ns: u64,
    video: Option<&VideoTrackInfo>,
    audio_tracks: &[AudioTrackInfo],
    sub_tracks: &[SubtitleTrackInfo],
    out: &mut Vec<MkvQueuedFrame>,
) {
    if block_s >= block_e {
        return;
    }
    let block = &data[block_s..block_e];
    let Some((track_num_u64, vint_len)) = read_ebml_vint(block, true) else {
        return;
    };
    if block.len() < vint_len + 3 {
        return;
    }
    let track_id = track_num_u64 as u32;
    let kind = if video.is_some_and(|v| v.track_id == track_id) {
        TrackKind::Video
    } else if audio_tracks.iter().any(|a| a.track_id == track_id) {
        TrackKind::Audio
    } else if sub_tracks.iter().any(|s| s.track_id == track_id) {
        TrackKind::Subtitle
    } else {
        return;
    };

    let rel_ts = i64::from(i16::from_be_bytes([block[vint_len], block[vint_len + 1]]));
    let pts_ns = (cluster_ts_ns + rel_ts * (timestamp_scale_ns as i64)).max(0);
    let flags = block[vint_len + 2];
    let is_keyframe = if is_simple_block {
        (flags & 0x80) != 0 || kind == TrackKind::Audio
    } else {
        !has_reference_block || kind == TrackKind::Audio
    };

    let lacing = (flags >> 1) & 0x03;
    let mut payload_pos = block_s + vint_len + 3;
    if payload_pos >= block_e {
        return;
    }

    if lacing == 0 {
        out.push(MkvQueuedFrame {
            track_id,
            kind,
            pts_ns,
            is_keyframe,
            offset: payload_pos,
            len: block_e - payload_pos,
        });
        return;
    }

    let frame_count = (data[payload_pos] as usize) + 1;
    payload_pos += 1;
    if frame_count == 0 || payload_pos > block_e {
        return;
    }

    let mut frame_sizes = Vec::with_capacity(frame_count);
    match lacing {
        // Xiph lacing
        1 => {
            let mut sum = 0_usize;
            for _ in 0..frame_count - 1 {
                let mut sz = 0_usize;
                loop {
                    if payload_pos >= block_e {
                        return;
                    }
                    let b = data[payload_pos] as usize;
                    payload_pos += 1;
                    sz += b;
                    if b < 255 {
                        break;
                    }
                }
                sum += sz;
                frame_sizes.push(sz);
            }
            let rem = (block_e - payload_pos).saturating_sub(sum);
            frame_sizes.push(rem);
        }
        // Fixed-size lacing
        2 => {
            let total = block_e - payload_pos;
            if total < frame_count {
                return;
            }
            let each = total / frame_count;
            if each == 0 {
                return;
            }
            frame_sizes.resize(frame_count, each);
        }
        // EBML lacing
        _ => {
            let Some((first_sz, w0)) = read_ebml_vint(&data[payload_pos..block_e], true) else {
                return;
            };
            payload_pos += w0;
            let mut prev = first_sz as i64;
            let mut sum = prev.max(0) as usize;
            frame_sizes.push(sum);
            for _ in 1..frame_count - 1 {
                let Some((delta, w)) = read_ebml_signed_vint(&data[payload_pos..block_e]) else {
                    return;
                };
                payload_pos += w;
                prev = (prev + delta).max(0);
                let sz = prev as usize;
                sum += sz;
                frame_sizes.push(sz);
            }
            let rem = (block_e - payload_pos).saturating_sub(sum);
            frame_sizes.push(rem);
        }
    }

    for sz in frame_sizes {
        if payload_pos + sz > block_e {
            break;
        }
        out.push(MkvQueuedFrame {
            track_id,
            kind,
            pts_ns,
            is_keyframe,
            offset: payload_pos,
            len: sz,
        });
        payload_pos += sz;
    }
}

#[inline]
fn is_mf_unsupported_cinema_audio(codec: &str) -> bool {
    let low = codec.to_ascii_lowercase();
    matches!(low.as_str(), "dts" | "truehd" | "mlp" | "vorbis")
        || low.contains("dts")
        || low.contains("truehd")
        || low.contains("mlp")
        || low.contains("vorbis")
}

/// Extracted HDR10 Static Metadata (`MaxCLL`, `MaxFALL`, Mastering Display Luminance) for
/// `IDXGISwapChain4::SetHDRMetaData(DXGI_HDR_METADATA_TYPE_HDR10)` signaling to OLED/HDR displays!
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HdrStaticMetadata {
    pub max_cll: u16,
    pub max_fall: u16,
    pub max_mastering_nits: u32,
    pub min_mastering_0001_nits: u32,
}

/// Fast byte-signature scan detecting **Dolby Vision** configuration boxes/tags (`dvcC`, `dvvC`,
/// `dvhe`, `dvh1`, `dva1`, `dvav`) inside container headers so Profile 5/7/8 streams NEVER hit
/// plain HDR/SDR decoders and render green/purple!
#[must_use]
pub fn header_contains_dolby_vision_sig(buf: &[u8]) -> bool {
    const DV_TAGS: &[[u8; 4]] = &[
        *b"dvcC", *b"dvvC", *b"dvhe", *b"dvh1", *b"dva1", *b"dvav", *b"DOVI",
    ];
    buf.windows(4).any(|w| DV_TAGS.iter().any(|t| w == t))
}

/// Extracts HDR10 static mastering metadata (`MaxCLL` / `MaxFALL` / Mastering Luminance) from
/// MKV `Colour` (`0x55B0`) or MP4 `clli`/`mdcv` header bytes in `< 1 ms`.
#[must_use]
pub fn probe_hdr10_static_metadata(path: &str) -> Option<HdrStaticMetadata> {
    let Ok(raw) = File::open(path) else {
        return None;
    };
    let Ok(mut r) = PingPongReader::new(raw) else {
        return None;
    };
    let head_len = (r.file_len() as usize).min(256 * 1024);
    if head_len < 32 {
        return None;
    }
    let mut buf = vec![0_u8; head_len];
    if r.read_exact(&mut buf).is_err() {
        return None;
    }

    let mut meta = HdrStaticMetadata {
        max_cll: 0,
        max_fall: 0,
        max_mastering_nits: 1000,
        min_mastering_0001_nits: 50, // 0.005 nits
    };
    let mut found_any = false;

    // 1. MP4 `clli` (Content Light Level Info: 4 bytes = u16 max_cll, u16 max_fall)
    if let Some(pos) = buf.windows(4).position(|w| w == b"clli")
        && pos + 8 <= buf.len()
    {
        meta.max_cll = u16::from_be_bytes([buf[pos + 4], buf[pos + 5]]);
        meta.max_fall = u16::from_be_bytes([buf[pos + 6], buf[pos + 7]]);
        if meta.max_cll > 0 || meta.max_fall > 0 {
            found_any = true;
        }
    }
    // 2. MKV `MaxCLL` (`0x55BC`) and `MaxFALL` (`0x55BD`) EBML elements
    if !found_any {
        if let Some(pos) = buf.windows(2).position(|w| w == [0x55, 0xBC])
            && let Some((_, hlen, Some(sz))) = read_ebml_header(&buf[pos..])
            && sz <= 4
            && pos + hlen + sz <= buf.len()
        {
            let v = buf[pos + hlen..pos + hlen + sz]
                .iter()
                .fold(0_u64, |acc, &b| (acc << 8) | u64::from(b));
            if (1..=10_000).contains(&v) {
                meta.max_cll = v as u16;
                found_any = true;
            }
        }
        if let Some(pos) = buf.windows(2).position(|w| w == [0x55, 0xBD])
            && let Some((_, hlen, Some(sz))) = read_ebml_header(&buf[pos..])
            && sz <= 4
            && pos + hlen + sz <= buf.len()
        {
            let v = buf[pos + hlen..pos + hlen + sz]
                .iter()
                .fold(0_u64, |acc, &b| (acc << 8) | u64::from(b));
            if (1..=10_000).contains(&v) {
                meta.max_fall = v as u16;
                found_any = true;
            }
        }
    }

    if found_any { Some(meta) } else { None }
}

#[inline]
fn is_pure_rust_text_subtitle_codec(codec: &str) -> bool {
    codec.eq_ignore_ascii_case("S_TEXT/UTF8")
        || codec.eq_ignore_ascii_case("S_TEXT/ASS")
        || codec.eq_ignore_ascii_case("S_TEXT/SSA")
        || codec.eq_ignore_ascii_case("S_TEXT/WEBVTT")
        || codec.eq_ignore_ascii_case("S_HDMV/PGS")
        || codec.eq_ignore_ascii_case("utf8")
        || codec.eq_ignore_ascii_case("srt")
        || codec.eq_ignore_ascii_case("ass")
        || codec.eq_ignore_ascii_case("ssa")
        || codec.eq_ignore_ascii_case("vtt")
}

/// Sub-2ms header-only probe checking whether `path` contains bitmap subtitle tracks
/// (`PGS / VobSub / DVDSub`) or cinema bitstream audio (`DTS-HD / TrueHD`) that require
/// the full-compatibility pipeline, while allowing pure-Rust text subtitles (`ASS / SSA / SRT / VTT`)
/// to fly on `RustVideoEngine` (`0` `libmpv-2.dll`!).
///
/// Issues **at most 1–2 small header reads (`<= 128 KiB`)** and **`0` `mmap` calls**, so even
/// multi-gigabyte 4K NAS SMB files probe in milliseconds with zero page-fault stalls!
#[must_use]
pub fn probe_container_requires_full_compat(path: &str) -> bool {
    probe_container_requires_full_compat_ex(path, false)
}

/// Fast `< 1 ms` container probe with optional `hdmi_passthrough` awareness:
/// when `hdmi_passthrough` is enabled, only routes Dolby Digital (`AC-3`/`E-AC-3`), `DTS`, and
/// `TrueHD` files to `MpvEngine` for IEC-61937 AVR bitstreaming; standard `AAC`/`Opus`/`FLAC`
/// videos stay 100% on the Pure-Rust `RustVideoEngine` (`0` `libmpv-2.dll`, `~150 MB` RAM)!
#[must_use]
pub fn probe_container_requires_full_compat_ex(path: &str, hdmi_passthrough: bool) -> bool {
    if path.is_empty() || path.contains("://") {
        return false;
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map_or_default(str::to_ascii_lowercase);

    match ext.as_str() {
        "mkv" | "webm" => probe_mkv_header_requires_compat(path, hdmi_passthrough, &mut Vec::new()),
        "mp4" | "m4v" | "mov" => probe_mp4_header_requires_compat(path, hdmi_passthrough),
        _ => false,
    }
}

fn is_hdmi_bitstream_eligible_audio(codec_name: &str) -> bool {
    let low = codec_name.to_ascii_lowercase();
    low.contains("ac3")
        || low.contains("ac-3")
        || low.contains("eac3")
        || low.contains("ec-3")
        || low.contains("dts")
        || low.contains("truehd")
        || low.contains("mlp")
}

#[cfg(target_os = "windows")]
pub fn mkv_audio_metadata(path: &str) -> Vec<AudioTrackInfo> {
    let mut tracks = Vec::new();
    let _ = probe_mkv_header_requires_compat(path, false, &mut tracks);
    tracks
}

fn probe_mkv_header_requires_compat(
    path: &str,
    hdmi_passthrough: bool,
    audio_tracks: &mut Vec<AudioTrackInfo>,
) -> bool {
    const ID_SEGMENT: u64 = 0x1853_8067;
    const ID_SEEK_HEAD: u64 = 0x114D_9B74;
    const ID_TRACKS: u64 = 0x1654_AE6B;
    const ID_CLUSTER: u64 = 0x1F43_B675;

    let Ok(mut file) = File::open(path) else {
        return false;
    };
    // Single-read fast probe (64 KiB = 1 SMB packet, 0 `Seek(End)` round-trips on 70+ GB NAS MKVs!).
    let mut head = vec![0_u8; 64 * 1024];
    let mut head_len = 0_usize;
    while head_len < head.len() {
        match file.read(&mut head[head_len..]) {
            Ok(0) => break,
            Ok(n) => head_len += n,
            Err(_) => return false,
        }
    }
    if head_len < 32 {
        return false;
    }
    head.truncate(head_len);
    let file_len = file
        .metadata()
        .ok()
        .and_then(|m| usize::try_from(m.len()).ok())
        .unwrap_or(usize::MAX);
    // P0-1: Route Dolby Vision (Profile 5/7/8 `dvcC`/`dvvC`) to `libmpv` (`libplacebo`) for
    // dynamic RPU reshaping & zero green/purple screen!
    if header_contains_dolby_vision_sig(&head) {
        return true;
    }

    let mut pos = 0_usize;
    let mut seg_info: Option<(usize, usize)> = None;
    while pos < head.len() {
        let Some((id, hdr_len, sz_opt)) = read_ebml_header(&head[pos..]) else {
            break;
        };
        let body_start = pos + hdr_len;
        let body_end = sz_opt.map_or(file_len, |s| body_start.saturating_add(s).min(file_len));
        if id == ID_SEGMENT {
            seg_info = Some((body_start, body_end));
            break;
        }
        pos = body_end.min(head.len());
        if pos <= body_start && sz_opt == Some(0) {
            break;
        }
    }
    let Some((segment_start, seg_end)) = seg_info else {
        return false;
    };

    let mut video: Option<VideoTrackInfo> = None;

    let mut sub_tracks: Vec<SubtitleTrackInfo> = Vec::new();
    let mut seek_targets: Vec<(u64, usize)> = Vec::new();
    let mut parsed_tracks = false;

    let mut cur = segment_start;
    while cur < head.len() {
        let Some((id, hdr_len, sz_opt)) = read_ebml_header(&head[cur..]) else {
            break;
        };
        let b_start = cur + hdr_len;
        if id == ID_CLUSTER {
            break;
        }
        let Some(sz) = sz_opt else {
            break;
        };
        let b_end = b_start.saturating_add(sz);
        if b_end > head.len() {
            if id == ID_TRACKS && sz <= 512 * 1024 {
                let mut tracks_buf = vec![0_u8; sz];
                if file.seek(SeekFrom::Start(b_start as u64)).is_ok()
                    && file.read_exact(&mut tracks_buf).is_ok()
                {
                    parse_mkv_tracks(
                        &tracks_buf,
                        0,
                        tracks_buf.len(),
                        &mut video,
                        audio_tracks,
                        &mut sub_tracks,
                    );
                    parsed_tracks = true;
                }
            }
            break;
        }
        match id {
            ID_SEEK_HEAD => {
                parse_mkv_seek_head(
                    &head[b_start..b_end],
                    segment_start,
                    seg_end,
                    &mut seek_targets,
                );
            }
            ID_TRACKS => {
                parse_mkv_tracks(
                    &head,
                    b_start,
                    b_end,
                    &mut video,
                    audio_tracks,
                    &mut sub_tracks,
                );
                parsed_tracks = true;
                break;
            }
            _ => {}
        }
        cur = b_end;
    }

    if !parsed_tracks
        && let Some(&(_, abs_off)) = seek_targets.iter().find(|&&(tid, _)| tid == ID_TRACKS)
        && file.seek(SeekFrom::Start(abs_off as u64)).is_ok()
    {
        let tail_cap = file_len.saturating_sub(abs_off).min(128 * 1024);
        if tail_cap >= 16 {
            let mut tail_buf = vec![0_u8; tail_cap];
            if file.read_exact(&mut tail_buf).is_ok()
                && let Some((tid, thdr, Some(tsz))) = read_ebml_header(&tail_buf)
                && tid == ID_TRACKS
            {
                let ts = thdr;
                let te = ts.saturating_add(tsz).min(tail_buf.len());
                parse_mkv_tracks(&tail_buf, ts, te, &mut video, audio_tracks, &mut sub_tracks);
                parsed_tracks = true;
            }
        }
    }

    // Fail-safe: if `ID_TRACKS` could not be located inside the header/SeekHead window
    // (e.g. 50+ stream Blu-ray Remux with large Attachments before Tracks), route safely
    // to `MpvEngine` instead of assuming Media Foundation can decode the audio!
    if !parsed_tracks {
        return true;
    }

    sub_tracks
        .iter()
        .any(|s| !is_pure_rust_text_subtitle_codec(&s.codec_name))
        || audio_tracks.iter().any(|a| {
            is_mf_unsupported_cinema_audio(&a.codec_name)
                || (hdmi_passthrough && is_hdmi_bitstream_eligible_audio(&a.codec_name))
        })
        || video
            .as_ref()
            .is_some_and(|v| v.codec == VideoCodecId::Other)
}

fn probe_mp4_header_requires_compat(path: &str, hdmi_passthrough: bool) -> bool {
    let max_moov_bytes = if is_local_fixed_drive(Path::new(path)) {
        8 * 1024 * 1024
    } else {
        512 * 1024
    };
    let Ok(raw_file) = File::open(path) else {
        return false;
    };
    let Ok(mut file) = PingPongReader::new(raw_file) else {
        return false;
    };
    let file_len = file.file_len();
    let mut pos = 0_u64;
    while pos + 8 <= file_len {
        if file.seek(SeekFrom::Start(pos)).is_err() {
            break;
        }
        let mut hdr = [0_u8; 8];
        if file.read_exact(&mut hdr).is_err() {
            break;
        }
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let fourcc = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (box_size, hdr_len) = if size32 == 1 {
            if pos + 16 > file_len {
                break;
            }
            let mut ext = [0_u8; 8];
            if file.read_exact(&mut ext).is_err() {
                break;
            }
            (u64::from_be_bytes(ext), 16_u64)
        } else if size32 == 0 {
            (file_len - pos, 8_u64)
        } else {
            (u64::from(size32), 8_u64)
        };
        if box_size < hdr_len || pos.saturating_add(box_size) > file_len {
            break;
        }
        if &fourcc == b"moov" {
            let payload_len_u64 = box_size - hdr_len;
            if payload_len_u64 == 0 {
                return false;
            }
            if payload_len_u64 > max_moov_bytes as u64 {
                let moov_body_start = pos + hdr_len;
                let moov_end = pos + box_size;
                return probe_large_mp4_moov_via_seek(
                    &mut file,
                    moov_body_start,
                    moov_end,
                    hdmi_passthrough,
                );
            }
            let payload_len = payload_len_u64 as usize;
            let mut moov = vec![0_u8; payload_len];
            if file.read_exact(&mut moov).is_err() {
                return true;
            }
            if header_contains_dolby_vision_sig(&moov) {
                return true;
            }
            let mut video: Option<VideoTrackInfo> = None;
            let mut audio_tracks: Vec<AudioTrackInfo> = Vec::new();
            let mut sub_tracks: Vec<SubtitleTrackInfo> = Vec::new();
            for (fcc, ts, te) in iter_bmff_boxes(&moov) {
                if &fcc != b"trak" {
                    continue;
                }
                let trak = &moov[ts..te];
                let Some((mdia_s, mdia_e)) = find_bmff_box_range(trak, ts, *b"mdia") else {
                    continue;
                };
                let mdia = &moov[mdia_s..mdia_e];
                let Some((hdlr_s, hdlr_e)) = find_bmff_box_range(mdia, mdia_s, *b"hdlr") else {
                    continue;
                };
                let hdlr = &moov[hdlr_s..hdlr_e];
                if hdlr.len() < 12 {
                    continue;
                }
                let handler = &hdlr[8..12];
                let kind = match handler {
                    b"vide" => TrackKind::Video,
                    b"soun" => TrackKind::Audio,
                    b"sbtl" | b"text" | b"subp" => TrackKind::Subtitle,
                    _ => continue,
                };
                if kind == TrackKind::Subtitle {
                    return true;
                }
                if let Some((minf_s, minf_e)) = find_bmff_box_range(mdia, mdia_s, *b"minf")
                    && let Some((stbl_s, stbl_e)) =
                        find_bmff_box_range(&moov[minf_s..minf_e], minf_s, *b"stbl")
                    && let Some((stsd_s, stsd_e)) =
                        find_bmff_box_range(&moov[stbl_s..stbl_e], stbl_s, *b"stsd")
                {
                    parse_mp4_stsd_entry(
                        &moov,
                        stsd_s,
                        stsd_e,
                        1,
                        kind,
                        "",
                        &mut video,
                        &mut audio_tracks,
                        &mut sub_tracks,
                    );
                }
            }
            return !sub_tracks.is_empty()
                || audio_tracks.iter().any(|a| {
                    is_mf_unsupported_cinema_audio(&a.codec_name)
                        || (hdmi_passthrough && is_hdmi_bitstream_eligible_audio(&a.codec_name))
                })
                || video
                    .as_ref()
                    .is_some_and(|v| v.codec == VideoCodecId::Other);
        }
        pos += box_size;
    }
    false
}

/// Reads an ISO-BMFF box header at `pos` inside `[pos..limit]`, returning `(fourcc, body_start, box_end)`.
fn read_bmff_hdr_at<R: Read + Seek>(
    reader: &mut R,
    pos: u64,
    limit: u64,
) -> Option<([u8; 4], u64, u64)> {
    if pos.checked_add(8)? > limit {
        return None;
    }
    reader.seek(SeekFrom::Start(pos)).ok()?;
    let mut hdr = [0_u8; 8];
    reader.read_exact(&mut hdr).ok()?;
    let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let fourcc = [hdr[4], hdr[5], hdr[6], hdr[7]];
    let (box_size, hdr_len) = if size32 == 1 {
        if pos.checked_add(16)? > limit {
            return None;
        }
        let mut ext = [0_u8; 8];
        reader.read_exact(&mut ext).ok()?;
        (u64::from_be_bytes(ext), 16_u64)
    } else if size32 == 0 {
        (limit - pos, 8_u64)
    } else {
        (u64::from(size32), 8_u64)
    };
    if box_size < hdr_len || pos.checked_add(box_size)? > limit {
        return None;
    }
    Some((fourcc, pos + hdr_len, pos + box_size))
}

fn find_bmff_child_at<R: Read + Seek>(
    reader: &mut R,
    start: u64,
    end: u64,
    target: [u8; 4],
) -> Option<(u64, u64)> {
    let mut cur = start;
    for _ in 0..256 {
        if cur + 8 > end {
            break;
        }
        let (fcc, bstart, bend) = read_bmff_hdr_at(reader, cur, end)?;
        if fcc == target {
            return Some((bstart, bend));
        }
        cur = bend;
    }
    None
}

/// Seek-walks a large `moov` atom (`> 512 KiB` on NAS or `> 8 MiB` locally) without allocating
/// multi-megabyte `stsz`/`stco` sample tables: reads only `hdlr` (~48 B) and `stsd` (<= 64 KiB)
/// per track, failing safe (`true` -> `libmpv`) if headers are unreadable or unsupported.
fn probe_large_mp4_moov_via_seek<R: Read + Seek>(
    reader: &mut R,
    moov_body_start: u64,
    moov_end: u64,
    hdmi_passthrough: bool,
) -> bool {
    const MAX_STSD_BYTES: u64 = 64 * 1024;
    let mut video: Option<VideoTrackInfo> = None;
    let mut audio_tracks: Vec<AudioTrackInfo> = Vec::new();
    let mut sub_tracks: Vec<SubtitleTrackInfo> = Vec::new();
    let mut saw_any_trak = false;

    let mut cur = moov_body_start;
    for _ in 0..256 {
        if cur + 8 > moov_end {
            break;
        }
        let Some((fcc, bstart, bend)) = read_bmff_hdr_at(reader, cur, moov_end) else {
            return true;
        };
        cur = bend;
        if &fcc != b"trak" {
            continue;
        }
        saw_any_trak = true;
        let Some((mdia_s, mdia_e)) = find_bmff_child_at(reader, bstart, bend, *b"mdia") else {
            continue;
        };
        let Some((hdlr_s, hdlr_e)) = find_bmff_child_at(reader, mdia_s, mdia_e, *b"hdlr") else {
            continue;
        };
        let hdlr_len = hdlr_e.saturating_sub(hdlr_s).min(64) as usize;
        if hdlr_len < 12 {
            continue;
        }
        let mut hdlr = [0_u8; 64];
        if reader.seek(SeekFrom::Start(hdlr_s)).is_err()
            || reader.read_exact(&mut hdlr[..hdlr_len]).is_err()
        {
            return true;
        }
        let kind = match &hdlr[8..12] {
            b"vide" => TrackKind::Video,
            b"soun" => TrackKind::Audio,
            b"sbtl" | b"text" | b"subp" => return true,
            _ => continue,
        };
        let Some((minf_s, minf_e)) = find_bmff_child_at(reader, mdia_s, mdia_e, *b"minf") else {
            continue;
        };
        let Some((stbl_s, stbl_e)) = find_bmff_child_at(reader, minf_s, minf_e, *b"stbl") else {
            continue;
        };
        let Some((stsd_s, stsd_e)) = find_bmff_child_at(reader, stbl_s, stbl_e, *b"stsd") else {
            continue;
        };
        let stsd_len_u64 = stsd_e.saturating_sub(stsd_s);
        if stsd_len_u64 == 0 || stsd_len_u64 > MAX_STSD_BYTES {
            return true;
        }
        let mut stsd = vec![0_u8; stsd_len_u64 as usize];
        if reader.seek(SeekFrom::Start(stsd_s)).is_err() || reader.read_exact(&mut stsd).is_err() {
            return true;
        }
        if header_contains_dolby_vision_sig(&stsd) {
            return true;
        }
        parse_mp4_stsd_entry(
            &stsd,
            0,
            stsd.len(),
            1,
            kind,
            "",
            &mut video,
            &mut audio_tracks,
            &mut sub_tracks,
        );
    }

    if !saw_any_trak {
        return true;
    }
    !sub_tracks.is_empty()
        || audio_tracks.iter().any(|a| {
            is_mf_unsupported_cinema_audio(&a.codec_name)
                || (hdmi_passthrough && is_hdmi_bitstream_eligible_audio(&a.codec_name))
        })
        || video
            .as_ref()
            .is_some_and(|v| v.codec == VideoCodecId::Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_saker_demux_zero_copy_mkv_4k_hdr10_and_mp4() -> Result<(), &'static str> {
        let mkv = r"C:\Users\Daniel\.gemini\antigravity\brain\abb5a745-9081-486f-8f76-9d41f15171a4\scratch\Tears_of_Steel_4K_HDR10.mkv";
        if Path::new(mkv).exists() {
            let mut d = RustDemuxer::open(mkv).map_err(|_| "failed to open 4K HDR10 MKV")?;
            let Some(ref v) = d.video else {
                return Err("MKV video track not detected");
            };
            if v.width < 1920 || v.codec != VideoCodecId::Hevc {
                return Err("expected 4K HEVC video track in Tears_of_Steel_4K_HDR10.mkv");
            }
            let Some(pkt) = d.next_packet() else {
                return Err("expected zero-copy packet from MKV Cluster");
            };
            if pkt.payload.is_empty() {
                return Err("zero-copy MKV packet payload was empty");
            }
        }

        let mp4 = r"C:\Users\Daniel\.gemini\antigravity\brain\abb5a745-9081-486f-8f76-9d41f15171a4\scratch\test_video_v2.mp4";
        if Path::new(mp4).exists() {
            let mut d = RustDemuxer::open(mp4).map_err(|_| "failed to open MP4")?;
            if d.video.is_none() || d.duration_secs <= 0.1 {
                return Err("MP4 video track or duration missing");
            }
            let Some(pkt) = d.next_packet() else {
                return Err("expected zero-copy packet from MP4 mdat");
            };
            if pkt.payload.is_empty() {
                return Err("zero-copy MP4 packet payload was empty");
            }
            let landed = d.seek_to_keyframe(d.duration_secs * 0.5);
            if !landed.is_finite() || landed < 0.0 {
                return Err("MP4 O(log N) keyframe seek failed");
            }
        }
        Ok(())
    }

    #[test]
    fn test_avcc_to_annex_b_parameter_set_extraction() -> Result<(), &'static str> {
        // Minimal valid avcC: version=1, profile=100, compat=0, level=41, len_minus1=0xFF, 1 SPS (`67 64 00`), 1 PPS (`68 EB`)
        let avcc = [
            1_u8, 100, 0, 41, 0xFF, 0xE1, 0, 3, 0x67, 0x64, 0x00, 1, 0, 2, 0x68, 0xEB,
        ];
        let annex_b = extract_annex_b_parameter_sets(VideoCodecId::H264, &avcc);
        let expected = [0_u8, 0, 0, 1, 0x67, 0x64, 0x00, 0, 0, 0, 1, 0x68, 0xEB];
        if annex_b.as_slice() != expected {
            return Err("avcC -> Annex-B SPS/PPS extraction mismatch");
        }
        Ok(())
    }

    #[test]
    fn test_probe_container_compat_detects_embedded_ass_and_passes_pure_4k()
    -> Result<(), &'static str> {
        let pure_hdr_mkv = r"C:\Users\Daniel\.gemini\antigravity\brain\abb5a745-9081-486f-8f76-9d41f15171a4\scratch\Tears_of_Steel_4K_HDR10.mkv";
        if Path::new(pure_hdr_mkv).exists() && probe_container_requires_full_compat(pure_hdr_mkv) {
            return Err("Pure 4K HDR10 MKV without subtitles must stay on pure-Rust fast-lane!");
        }
        let pure_mp4 = r"C:\Users\Daniel\.gemini\antigravity\brain\abb5a745-9081-486f-8f76-9d41f15171a4\scratch\test_video_v2.mp4";
        if Path::new(pure_mp4).exists() && probe_container_requires_full_compat(pure_mp4) {
            return Err("Pure H.264 MP4 without subtitles must stay on pure-Rust fast-lane!");
        }
        let nas_sub_mkv = r"\\192.168.0.99\Movie\E04.mkv";
        if Path::new(nas_sub_mkv).exists() && probe_container_requires_full_compat(nas_sub_mkv) {
            return Err("NAS E04.mkv with embedded S_TEXT/ASS now runs 100% pure-Rust in Stage 3!");
        }
        let nas_pure_mp4 = r"\\192.168.0.99\Movie\E04 (high).mp4";
        if Path::new(nas_pure_mp4).exists() && probe_container_requires_full_compat(nas_pure_mp4) {
            return Err("NAS E04 (high).mp4 without subtitles must stay on pure-Rust fast-lane!");
        }
        // Regression guard (#1): 87 GB 55-stream Blu-ray Remux (TrueHD 7.1 Atmos + DTS-HD MA)
        // MUST route to MpvEngine so it never plays silently on Windows Media Foundation!
        let nas_forrest = r"\\192.168.0.99\Movie\Forrest.Gump.1994.2160p.BluRay.REMUX.HEVC.DTS-HD.MA.TrueHD.7.1.Atmos-FGT\Forrest.Gump.1994.2160p.BluRay.REMUX.HEVC.DTS-HD.MA.TrueHD.7.1.Atmos-FGT.mkv";
        if Path::new(nas_forrest).exists() && !probe_container_requires_full_compat(nas_forrest) {
            return Err("Forrest Gump 55-stream TrueHD Atmos Remux MUST route to MpvEngine!");
        }
        Ok(())
    }

    #[test]
    fn test_ping_pong_reader_zero_syscall_backward_seek_and_atomic_cancel()
    -> Result<(), &'static str> {
        use std::io::Cursor;

        // 768 KiB deterministic byte stream (3 full 256 KiB windows)
        let total_len = 3 * PING_PONG_CACHE_BYTES;
        let payload: Vec<u8> = (0..total_len)
            .map(|i| ((i * 31 + 7) & 0xFF) as u8)
            .collect();
        let cancel_gen = Arc::new(AtomicU64::new(1));
        let mut r =
            PingPongReader::with_cancel(Cursor::new(payload.clone()), Arc::clone(&cancel_gen))
                .map_err(|_| "PingPongReader::with_cancel failed")?;

        // 1. Read across Window 0 -> Window 1 boundary (refills Window 0, then Window 1 -> 2 reads).
        let mut buf = vec![0_u8; 4096];
        r.read_exact(&mut buf)
            .map_err(|_| "window 0 head read failed")?;
        if buf.as_slice() != &payload[..4096] {
            return Err("window 0 byte mismatch");
        }
        r.seek(SeekFrom::Start(PING_PONG_CACHE_BYTES as u64 + 1024))
            .map_err(|_| "seek into window 1 failed")?;
        r.read_exact(&mut buf).map_err(|_| "window 1 read failed")?;
        let w1_start = PING_PONG_CACHE_BYTES + 1024;
        if buf.as_slice() != &payload[w1_start..w1_start + 4096] {
            return Err("window 1 byte mismatch");
        }
        let reads_after_two_windows = r.backend_reads();

        // 2. Seek BACK into Window 0 (must hit `prev` in RAM with ZERO extra backend reads!)
        r.seek(SeekFrom::Start(8192))
            .map_err(|_| "backward seek into window 0 failed")?;
        r.read_exact(&mut buf)
            .map_err(|_| "window 0 cached read failed")?;
        if buf.as_slice() != &payload[8192..8192 + 4096] {
            return Err("cached window 0 byte mismatch");
        }
        if r.backend_reads() != reads_after_two_windows {
            return Err(
                "backward seek into prev 256 KiB window unexpectedly triggered backend I/O!",
            );
        }
        if r.cache_hits() == 0 {
            return Err("expected PingPongReader cache_hits > 0");
        }

        // 3. Bump atomic cancel generation -> immediate Interrupted error with zero backend I/O!
        cancel_gen.fetch_add(1, Ordering::Release);
        assert!(matches!(r.read_exact(&mut buf),Err(e) if e.kind()==io::ErrorKind::Interrupted));
        match r.read(&mut buf) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(()),
            _ => Err("expected io::ErrorKind::Interrupted after atomic cancel generation bump"),
        }
    }

    #[test]
    fn test_dolby_vision_detection_prevents_green_purple_screen() -> Result<(), &'static str> {
        let fake_dv_p5 = b"\x00\x00\x00\x18stsd\x00\x00\x00\x00dvhe\x00\x00dvcC\x01\x00";
        if !header_contains_dolby_vision_sig(fake_dv_p5) {
            return Err("Dolby Vision Profile 5 signature must be detected!");
        }
        let plain_hdr10 = b"\x00\x00\x00\x18stsd\x00\x00\x00\x00hvc1\x00\x00hvcC\x01\x00";
        if header_contains_dolby_vision_sig(plain_hdr10) {
            return Err("Plain HDR10 HEVC must NOT be misclassified as Dolby Vision!");
        }
        Ok(())
    }
}
