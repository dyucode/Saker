use crate::keyframe_index::KeyframeIndex;
use crate::mpv_ffi::{
    MPV_END_FILE_REASON_EOF, MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_PROPERTY_CHANGE,
    MPV_EVENT_SHUTDOWN, MPV_FORMAT_DOUBLE, MPV_FORMAT_FLAG, MPV_FORMAT_INT64, MPV_FORMAT_NONE,
    MPV_FORMAT_STRING, MpvEventEndFile, MpvEventProperty, MpvLib,
};
use crate::storage::{AUDIO_EXTS, SakerConfig, UiLang, is_audio_path, normalize_media_metadata};
use crate::video_host::{
    MmcssGuard, ProcessMetricsSampler, ThreadQoS, WakeSignal, set_current_thread_qos,
    set_display_keep_awake,
};
use async_channel::Sender;
use gpui::SharedString;
use parking_lot::{Mutex, RwLock};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle, Thread};
use std::time::Duration;

const VIDEO_EXTS: &[&str] = &[
    "mp4", "mkv", "avi", "mov", "webm", "flv", "wmv", "m4v", "ts", "m2ts", "mpg", "mpeg", "3gp",
    "rmvb", "rm",
];

// Integer observation IDs for O(1) zero-allocation jump-table event dispatch (no per-frame CStr compare!)
const OBS_PAUSE: u64 = 1;
const OBS_TIME_POS: u64 = 2;
const OBS_DURATION: u64 = 3;
const OBS_VOLUME: u64 = 4;
const OBS_MUTE: u64 = 5;
const OBS_SPEED: u64 = 6;
const OBS_TITLE: u64 = 7;
const OBS_VIDEO_W: u64 = 8;
const OBS_VIDEO_H: u64 = 9;
const OBS_HWDEC: u64 = 10;
const OBS_VO: u64 = 11;
const OBS_PRIMARIES: u64 = 12;
const OBS_GAMMA: u64 = 13;
const OBS_PIXFMT: u64 = 14;
const OBS_CHAPTER: u64 = 15;
const OBS_AUDIO_CODEC: u64 = 16;
const OBS_AUDIO_RATE: u64 = 17;
const OBS_AUDIO_FMT: u64 = 18;
const OBS_EOF_REACHED: u64 = 19;
const OBS_CURRENT_AO: u64 = 20;
const OBS_AUDIO_DEVICE_LIST: u64 = 21;
const OBS_TRACK_LIST_COUNT: u64 = 22;
const OBS_CHAPTER_LIST_COUNT: u64 = 23;
const OBS_AID: u64 = 24;
const OBS_SID: u64 = 25;
const OBS_SUB_TEXT: u64 = 26;

#[derive(Default)]
struct TrackChapterCache {
    epoch: u64,
    tracks: Vec<MediaTrack>,
    external_sub_paths: Vec<String>,
    chapters: Vec<ChapterItem>,
    active_sub_is_bitmap: bool,
}

#[derive(Clone, Debug)]
pub struct MediaTrack {
    pub id: i64,
    pub kind: String, // "audio" or "sub"
    pub label: String,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub struct ChapterItem {
    pub index: usize,
    pub title: String,
    pub time_secs: f64,
}

/// Lock-free hot playback state updated directly from the `libmpv` event thread with ZERO Mutex
/// contention and ZERO heap allocations per frame.
pub struct HotPlaybackState {
    pub has_media: AtomicBool,
    pub is_audio_only: AtomicBool,
    pub is_paused: AtomicBool,
    pub is_muted: AtomicBool,
    pub eof_reached: AtomicBool,
    pub position_bits: AtomicU64,
    pub duration_bits: AtomicU64,
    pub volume_bits: AtomicU64,
    pub speed_bits: AtomicU64,
    pub video_width: AtomicU32,
    pub video_height: AtomicU32,
    pub audio_samplerate: AtomicU32,
    pub current_chapter: AtomicI64,
    pub sub_delay_ms: AtomicI64,
    pub sub_active_lines: AtomicU32,
    pub sub_recent_lines: AtomicU32,
    pub sub_style_custom: AtomicBool,
    pub sub_bold_on: AtomicBool,
    pub audio_delay_ms: AtomicI64,
    pub aspect_mode: AtomicU32,
    pub rotation_quadrant: AtomicU32,
    pub hq_mode: AtomicBool,
    pub audio_exclusive: AtomicBool,
    pub hdmi_passthrough: AtomicBool,
    pub spdif_active: AtomicBool,
    pub display_resample: AtomicBool,
    pub current_ao_is_null: AtomicBool,
    pub audio_hotplug_gen: AtomicU64,
    #[cfg(all(test, target_os = "windows"))]
    pub settled_pts: AtomicU64,
    pub cold_gen: AtomicU64,
    pub eof_count: AtomicU64,
}

impl HotPlaybackState {
    #[must_use]
    pub fn new_for_rust_audio(cfg: &SakerConfig) -> Self {
        Self::new(cfg)
    }

    fn new(cfg: &SakerConfig) -> Self {
        Self {
            has_media: AtomicBool::new(false),
            is_audio_only: AtomicBool::new(false),
            is_paused: AtomicBool::new(true),
            is_muted: AtomicBool::new(false),
            eof_reached: AtomicBool::new(false),
            position_bits: AtomicU64::new(0.0f64.to_bits()),
            duration_bits: AtomicU64::new(0.0f64.to_bits()),
            volume_bits: AtomicU64::new(100.0f64.to_bits()),
            speed_bits: AtomicU64::new(1.0f64.to_bits()),
            video_width: AtomicU32::new(0),
            video_height: AtomicU32::new(0),
            audio_samplerate: AtomicU32::new(0),
            current_chapter: AtomicI64::new(-1),
            sub_delay_ms: AtomicI64::new(0),
            sub_active_lines: AtomicU32::new(0),
            sub_recent_lines: AtomicU32::new(0),
            sub_style_custom: AtomicBool::new(cfg.sub_style_preset != 0),
            sub_bold_on: AtomicBool::new(cfg.sub_bold),
            audio_delay_ms: AtomicI64::new(0),
            aspect_mode: AtomicU32::new(0),
            rotation_quadrant: AtomicU32::new(0),
            hq_mode: AtomicBool::new(cfg.hq_mode),
            audio_exclusive: AtomicBool::new(cfg.audio_exclusive),
            hdmi_passthrough: AtomicBool::new(cfg.hdmi_passthrough),
            spdif_active: AtomicBool::new(false),
            display_resample: AtomicBool::new(cfg.display_resample),
            current_ao_is_null: AtomicBool::new(false),
            audio_hotplug_gen: AtomicU64::new(0),
            #[cfg(all(test, target_os = "windows"))]
            settled_pts: AtomicU64::new(0),
            cold_gen: AtomicU64::new(1),
            eof_count: AtomicU64::new(0),
        }
    }

    #[inline]
    #[must_use]
    pub fn position(&self) -> f64 {
        f64::from_bits(self.position_bits.load(Ordering::Relaxed))
    }
    #[inline]
    #[must_use]
    pub fn duration(&self) -> f64 {
        f64::from_bits(self.duration_bits.load(Ordering::Relaxed))
    }
    #[inline]
    #[must_use]
    pub fn volume(&self) -> f64 {
        f64::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }
    #[inline]
    #[must_use]
    pub fn speed(&self) -> f64 {
        f64::from_bits(self.speed_bits.load(Ordering::Relaxed))
    }
}

#[derive(Clone, Debug, Default)]
struct ColdMediaMetadata {
    title: SharedString,
    artist: SharedString,
    album: SharedString,
    file_path: SharedString,
    current_vo: SharedString,
    current_ao: SharedString,
    hwdec_current: SharedString,
    audio_codec: SharedString,
    audio_format: SharedString,
    pixel_format: SharedString,
    color_primaries: SharedString,
    color_gamma: SharedString,
    last_error: SharedString,
}

#[derive(Clone, Debug)]
pub struct PlaybackSnapshot {
    pub cold_gen: u64,
    pub has_media: bool,
    pub is_audio_only: bool,
    pub is_paused: bool,
    pub is_muted: bool,
    pub position: f64,
    pub duration: f64,
    pub volume: f64,
    pub speed: f64,
    pub video_width: u32,
    pub video_height: u32,
    pub audio_samplerate: u32,
    pub current_chapter: i64,
    pub title: SharedString,
    pub artist: SharedString,
    pub album: SharedString,
    pub file_path: SharedString,
    pub current_vo: SharedString,
    pub hwdec_current: SharedString,
    pub video_codec: SharedString,
    pub audio_codec: SharedString,
    pub audio_format: SharedString,
    pub pixel_format: SharedString,
    pub color_primaries: SharedString,
    pub color_gamma: SharedString,
    pub last_error: SharedString,
    pub fps: f64,
    pub display_fps: f64,
    pub dropped_frames: i64,
    pub rendered_frames: i64,
    pub video_bitrate_kbps: f64,
    pub audio_bitrate_kbps: f64,
    pub total_bitrate_kbps: f64,
    pub audio_channels: u32,
    pub current_ao: SharedString,
    pub read_speed_kbs: f64,
    pub cache_ahead_secs: f64,
    pub av_sync: f64,
    pub cpu_percent: f32,
    pub ram_mb: f32,
    pub hq_mode: bool,
    pub audio_exclusive: bool,
    pub display_resample: bool,
    pub hdr_output_active: bool,
    pub audio_passthrough_active: bool,
    pub audio_hw_channels: u32,
    pub audio_hw_samplerate: u32,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            cold_gen: 0,
            has_media: false,
            is_audio_only: false,
            is_paused: true,
            is_muted: false,
            position: 0.0,
            duration: 0.0,
            volume: 100.0,
            speed: 1.0,
            video_width: 0,
            video_height: 0,
            audio_samplerate: 0,
            current_chapter: -1,
            title: SharedString::default(),
            artist: SharedString::default(),
            album: SharedString::default(),
            file_path: SharedString::default(),
            current_vo: SharedString::new_static("gpu-next"),
            hwdec_current: SharedString::default(),
            video_codec: SharedString::default(),
            audio_codec: SharedString::default(),
            audio_format: SharedString::default(),
            pixel_format: SharedString::default(),
            color_primaries: SharedString::default(),
            color_gamma: SharedString::default(),
            last_error: SharedString::default(),
            fps: 0.0,
            display_fps: 0.0,
            dropped_frames: 0,
            rendered_frames: 0,
            video_bitrate_kbps: 0.0,
            audio_bitrate_kbps: 0.0,
            total_bitrate_kbps: 0.0,
            audio_channels: 0,
            current_ao: SharedString::new_static("wasapi"),
            read_speed_kbs: 0.0,
            cache_ahead_secs: 0.0,
            av_sync: 0.0,
            cpu_percent: 0.0,
            ram_mb: 0.0,
            hq_mode: false,
            audio_exclusive: false,
            display_resample: false,
            hdr_output_active: false,
            audio_passthrough_active: false,
            audio_hw_channels: 0,
            audio_hw_samplerate: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatBadgeKind {
    DolbyVision,
    Hdr10Plus,
    Hlg,
    Hdr10,
    DolbyAtmos,
    DolbyTrueHd,
    DtsX,
    DtsHdMa,
    DolbyDigitalPlus,
    DolbyDigital,
    Dts,
    Dsd,
    HiResLossless,
    Lossless,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatBadge {
    pub kind: FormatBadgeKind,
    pub label: SharedString,
    pub detail: SharedString,
}

impl PlaybackSnapshot {
    pub fn output_missing(&self) -> bool {
        self.has_media
            && self.current_ao.starts_with("null")
            && (self.is_audio_only
                || (!self.audio_codec.is_empty() && self.audio_codec.as_ref() != "none"))
    }
    pub fn output_mode(&self) -> &'static str {
        if self.current_ao.starts_with("null") {
            "No output"
        } else if self.current_ao.starts_with("wasapi-excl") {
            "Exclusive"
        } else if self.current_ao.as_ref() == "wasapi (rust)" {
            "Shared"
        } else if self.audio_passthrough_active {
            "Bitstream"
        } else {
            "System"
        }
    }

    #[inline]
    #[must_use]
    pub fn is_hdr(&self) -> bool {
        let g = self.color_gamma.as_ref();
        let p = self.color_primaries.as_ref();
        contains_ascii_nocase(g, b"pq")
            || contains_ascii_nocase(g, b"hlg")
            || contains_ascii_nocase(g, b"dovi")
            || contains_ascii_nocase(g, b"dolby")
            || contains_ascii_nocase(g, b"hdr10")
            || contains_ascii_nocase(p, b"2020")
    }

    #[inline]
    #[must_use]
    pub fn is_zero_copy(&self) -> bool {
        let h = self.hwdec_current.as_ref();
        !h.is_empty() && !h.eq_ignore_ascii_case("no") && !contains_ascii_nocase(h, b"copy")
    }

    /// Detects active commercial HDR (Dolby Vision / HDR10+ / HLG / HDR10) and cinema/audiophile
    /// audio formats (Dolby Atmos / `TrueHD` / DTS:X / DTS-HD MA / DD+ / DSD / Hi-Res Lossless)
    /// for both the transient cinema popup toast and the top-bar status badges.
    #[must_use]
    pub fn detect_premium_badges(&self, active_audio_title: Option<&str>) -> Vec<FormatBadge> {
        let mut badges = Vec::with_capacity(2);
        if !self.has_media {
            return badges;
        }

        let path_s = self.file_path.as_ref();
        let title_s = self.title.as_ref();
        let track_s = active_audio_title.unwrap_or("");

        // 1. Video Dynamic Range / Commercial HDR Badge
        // Strictly gated on `self.hdr_output_active` (Windows Advanced Color / DXGI HDR10 swapchain
        // ACTUALLY enabled on the current monitor — never shown on SDR monitors or with HDR off!).
        if !self.is_audio_only && self.hdr_output_active {
            let g = self.color_gamma.as_ref();
            let vc = self.video_codec.as_ref();
            let is_dovi = contains_ascii_nocase(g, b"dovi")
                || contains_ascii_nocase(g, b"dolby")
                || contains_ascii_nocase(vc, b"dvhe")
                || contains_ascii_nocase(vc, b"dvh1")
                || (self.is_hdr()
                    && (contains_ascii_nocase(path_s, b"dolby.vision")
                        || contains_ascii_nocase(path_s, b"dolby vision")
                        || contains_ascii_nocase(path_s, b".dovi.")
                        || contains_ascii_nocase(path_s, b".dv.")
                        || contains_ascii_nocase(path_s, b" dv ")
                        || contains_ascii_nocase(title_s, b"dolby vision")));
            let is_hdr10_plus = contains_ascii_nocase(g, b"hdr10+")
                || contains_ascii_nocase(g, b"hdr10plus")
                || contains_ascii_nocase(g, b"2094")
                || (self.is_hdr()
                    && (contains_ascii_nocase(path_s, b"hdr10+")
                        || contains_ascii_nocase(path_s, b"hdr10plus")
                        || contains_ascii_nocase(title_s, b"hdr10+")));
            let is_hlg = contains_ascii_nocase(g, b"hlg") || contains_ascii_nocase(g, b"std-b67");

            if is_dovi {
                badges.push(FormatBadge {
                    kind: FormatBadgeKind::DolbyVision,
                    label: SharedString::new_static("DOLBY VISION"),
                    detail: SharedString::new_static("HDR"),
                });
            } else if is_hdr10_plus {
                badges.push(FormatBadge {
                    kind: FormatBadgeKind::Hdr10Plus,
                    label: SharedString::new_static("HDR10+"),
                    detail: SharedString::new_static("DYNAMIC"),
                });
            } else if is_hlg {
                badges.push(FormatBadge {
                    kind: FormatBadgeKind::Hlg,
                    label: SharedString::new_static("HLG HDR"),
                    detail: SharedString::new_static("BT.2020"),
                });
            } else if self.is_hdr() {
                badges.push(FormatBadge {
                    kind: FormatBadgeKind::Hdr10,
                    label: SharedString::new_static("HDR10"),
                    detail: SharedString::new_static("10-BIT"),
                });
            }
        }

        // 2. Cinema / Hi-Res Audio Badge (strictly gated on ACTUAL active hardware capability!)
        let ac = self.audio_codec.as_ref();
        let ch_label: &'static str = match self.audio_channels {
            8.. => "7.1",
            6..=7 => "5.1",
            _ => "",
        };
        let passthrough_on = self.audio_passthrough_active;
        let hw_multichannel = passthrough_on || self.audio_hw_channels >= 6;
        if self.output_missing() {
            return badges;
        }
        let hw_hires =
            self.current_ao.starts_with("wasapi-excl") || self.audio_hw_samplerate > 48_000;
        let hw_lossless =
            self.current_ao.starts_with("wasapi-excl") || self.audio_hw_samplerate >= 44_100;

        let has_atmos_hint = contains_ascii_nocase(ac, b"atmos")
            || contains_ascii_nocase(track_s, b"atmos")
            || contains_ascii_nocase(track_s, b"joc")
            || contains_ascii_nocase(path_s, b"atmos")
            || contains_ascii_nocase(title_s, b"atmos");
        let is_truehd = contains_ascii_nocase(ac, b"truehd") || contains_ascii_nocase(ac, b"mlp");
        let is_eac3 = contains_ascii_nocase(ac, b"eac3")
            || contains_ascii_nocase(ac, b"ec-3")
            || contains_ascii_nocase(ac, b"ec3");
        let is_ac3 =
            !is_eac3 && (contains_ascii_nocase(ac, b"ac3") || contains_ascii_nocase(ac, b"ac-3"));
        let is_dts = contains_ascii_nocase(ac, b"dts");
        let is_dsd = contains_ascii_nocase(ac, b"dsd") || path_has_dsd_extension(path_s);

        if is_dsd && hw_hires {
            let dsd_label = if self.audio_samplerate >= 352_800 {
                SharedString::new_static("DSD256")
            } else if self.audio_samplerate >= 176_400 {
                SharedString::new_static("DSD128")
            } else {
                SharedString::new_static("DSD64")
            };
            badges.push(FormatBadge {
                kind: FormatBadgeKind::Dsd,
                label: dsd_label,
                detail: SharedString::new_static("DIRECT"),
            });
        } else if (is_truehd || is_eac3) && has_atmos_hint && passthrough_on {
            let detail = match (is_truehd, ch_label) {
                (true, "7.1") => SharedString::new_static("TRUEHD 7.1"),
                (true, "5.1") => SharedString::new_static("TRUEHD 5.1"),
                (true, _) => SharedString::new_static("TRUEHD"),
                (false, "7.1") => SharedString::new_static("DD+ 7.1"),
                (false, "5.1") => SharedString::new_static("DD+ 5.1"),
                (false, _) => SharedString::new_static("DD+"),
            };
            badges.push(FormatBadge {
                kind: FormatBadgeKind::DolbyAtmos,
                label: SharedString::new_static("DOLBY ATMOS"),
                detail,
            });
        } else if is_truehd && hw_multichannel {
            badges.push(FormatBadge {
                kind: FormatBadgeKind::DolbyTrueHd,
                label: SharedString::new_static("DOLBY TRUEHD"),
                detail: SharedString::new_static(if ch_label.is_empty() {
                    "LOSSLESS"
                } else {
                    ch_label
                }),
            });
        } else if is_dts && hw_multichannel {
            let is_dtsx = contains_ascii_nocase(ac, b"dts:x")
                || contains_ascii_nocase(track_s, b"dts:x")
                || contains_ascii_nocase(track_s, b"dts-x")
                || contains_ascii_nocase(path_s, b"dts:x")
                || contains_ascii_nocase(path_s, b"dts-x")
                || contains_ascii_nocase(path_s, b"dtsx");
            let is_dtshd = contains_ascii_nocase(ac, b"dts-hd")
                || contains_ascii_nocase(ac, b"dtshd")
                || contains_ascii_nocase(ac, b"dts_hd")
                || contains_ascii_nocase(track_s, b"dts-hd")
                || contains_ascii_nocase(track_s, b"ma")
                || contains_ascii_nocase(path_s, b"dts-hd")
                || contains_ascii_nocase(path_s, b"dtshd")
                || self.audio_bitrate_kbps > 1600.0;
            if is_dtsx && passthrough_on {
                badges.push(FormatBadge {
                    kind: FormatBadgeKind::DtsX,
                    label: SharedString::new_static("DTS:X"),
                    detail: SharedString::new_static(if ch_label.is_empty() {
                        "OBJECT"
                    } else {
                        ch_label
                    }),
                });
            } else if is_dtshd {
                badges.push(FormatBadge {
                    kind: FormatBadgeKind::DtsHdMa,
                    label: SharedString::new_static("DTS-HD MA"),
                    detail: SharedString::new_static(if ch_label.is_empty() {
                        "LOSSLESS"
                    } else {
                        ch_label
                    }),
                });
            } else if self.audio_channels >= 6 {
                badges.push(FormatBadge {
                    kind: FormatBadgeKind::Dts,
                    label: SharedString::new_static("DTS"),
                    detail: SharedString::new_static(ch_label),
                });
            }
        } else if is_eac3 && hw_multichannel {
            badges.push(FormatBadge {
                kind: FormatBadgeKind::DolbyDigitalPlus,
                label: SharedString::new_static("DOLBY DIGITAL+"),
                detail: SharedString::new_static(ch_label),
            });
        } else if is_ac3 && self.audio_channels >= 6 && hw_multichannel {
            badges.push(FormatBadge {
                kind: FormatBadgeKind::DolbyDigital,
                label: SharedString::new_static("DOLBY DIGITAL"),
                detail: SharedString::new_static(ch_label),
            });
        } else if self.is_audio_only && hw_lossless {
            let is_lossless = contains_ascii_nocase(ac, b"flac")
                || contains_ascii_nocase(ac, b"alac")
                || contains_ascii_nocase(ac, b"pcm")
                || contains_ascii_nocase(ac, b"wav")
                || contains_ascii_nocase(ac, b"ape")
                || contains_ascii_nocase(ac, b"aiff");
            if is_lossless {
                let source_hires = self.audio_samplerate > 48_000
                    || contains_ascii_nocase(self.audio_format.as_ref(), b"24")
                    || contains_ascii_nocase(self.audio_format.as_ref(), b"32");
                if source_hires && hw_hires {
                    let khz = if self.audio_samplerate >= 176_400 {
                        SharedString::from(format!("{}kHz", self.audio_samplerate / 1000))
                    } else if self.audio_samplerate > 48_000 {
                        SharedString::from(format!(
                            "{:.1}kHz",
                            f64::from(self.audio_samplerate) / 1000.0
                        ))
                    } else {
                        SharedString::new_static("24-BIT")
                    };
                    badges.push(FormatBadge {
                        kind: FormatBadgeKind::HiResLossless,
                        label: SharedString::new_static("HI-RES LOSSLESS"),
                        detail: khz,
                    });
                } else {
                    badges.push(FormatBadge {
                        kind: FormatBadgeKind::Lossless,
                        label: SharedString::new_static("LOSSLESS"),
                        detail: SharedString::new_static("FLAC / PCM"),
                    });
                }
            }
        }

        badges
    }
}

struct SendPtr(*mut c_void);
// SAFETY: `mpv_handle` is documented thread-safe for concurrent property/command calls.
unsafe impl Send for SendPtr {}
// SAFETY: Same as `Send`.
unsafe impl Sync for SendPtr {}

/// Single-slot latest-wins lock-free seek mailbox (`0` locks, `0` heap allocations, `0` queue buildup).
///
/// Packs `[bit 63: exact_settle] | [bits 32..62: 31-bit monotonic seq] | [bits 0..31: f32 target_secs]`
/// into a single 64-bit cache-line-aligned atomic word. Even at a 1000Hz gaming mouse polling rate,
/// intermediate scrub coordinates overwrite in place in `< 10 ns` while the dedicated Seek Worker
/// keeps `libmpv`'s in-flight seek depth strictly `<= 1`.
#[repr(align(64))]
pub struct LockFreeSeekMailbox {
    slot: AtomicU64,
    epoch_tag: AtomicU32,
    seq_gen: AtomicU32,
}

impl Default for LockFreeSeekMailbox {
    fn default() -> Self {
        Self::new()
    }
}

impl LockFreeSeekMailbox {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slot: AtomicU64::new(0),
            epoch_tag: AtomicU32::new(0),
            seq_gen: AtomicU32::new(0),
        }
    }

    #[inline]
    pub fn post(&self, target_secs: f64, exact: bool) {
        self.post_for_epoch(0, target_secs, exact);
    }

    #[inline]
    pub fn post_for_epoch(&self, epoch: u64, target_secs: f64, exact: bool) {
        if !target_secs.is_finite() {
            return;
        }
        let clamped_f32 = (target_secs.max(0.0)) as f32;
        // Advance `seq` strictly through `1..=0x7FFF_FFFF`, wrapping `0x7FFF_FFFF -> 1` cleanly
        // without ever emitting `0` (empty) or duplicating `1` on wraparound.
        let mut cur = self.seq_gen.load(Ordering::Relaxed);
        let seq = loop {
            let next = if cur >= 0x7FFF_FFFF { 1_u32 } else { cur + 1 };
            match self.seq_gen.compare_exchange_weak(
                cur,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break next,
                Err(actual) => cur = actual,
            }
        };
        let hi = u64::from(seq | (u32::from(exact) << 31));
        let lo = u64::from(clamped_f32.to_bits());
        self.epoch_tag.store(epoch as u32, Ordering::Release);
        self.slot.store((hi << 32) | lo, Ordering::Release);
    }

    #[inline]
    pub fn take_if_newer(&self, last_seq: &mut u32) -> Option<(f64, bool)> {
        self.take_if_newer_with_epoch(last_seq)
            .map(|(_, secs, exact)| (secs, exact))
    }

    #[inline]
    pub fn take_if_newer_with_epoch(&self, last_seq: &mut u32) -> Option<(u32, f64, bool)> {
        let packed = self.slot.load(Ordering::Acquire);
        let ep = self.epoch_tag.load(Ordering::Acquire);
        let hi = (packed >> 32) as u32;
        let seq = hi & 0x7FFF_FFFF;
        if seq == 0 || seq == *last_seq {
            return None;
        }
        *last_seq = seq;
        let exact = (hi >> 31) != 0;
        let secs = f64::from(f32::from_bits(packed as u32));
        Some((ep, secs, exact))
    }

    #[inline]
    #[must_use]
    pub fn has_newer(&self, last_seq: u32) -> bool {
        let packed = self.slot.load(Ordering::Acquire);
        let seq = ((packed >> 32) as u32) & 0x7FFF_FFFF;
        seq != 0 && seq != last_seq
    }

    #[inline]
    pub fn reset(&self) {
        self.slot.store(0, Ordering::Release);
    }
}

/// Returns `true` when `path` ends in `.dsf` or `.dff` (UTF-8 char-boundary safe).
#[inline]
fn path_has_dsd_extension(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("dsf") || e.eq_ignore_ascii_case("dff"))
}

/// Zero-allocation case-insensitive ASCII substring check (`0` `to_ascii_lowercase()` heap allocations!).
#[inline]
fn contains_ascii_nocase(haystack: &str, needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() || haystack.len() < needle_lower.len() {
        return false;
    }
    haystack
        .as_bytes()
        .windows(needle_lower.len())
        .any(|w| w.eq_ignore_ascii_case(needle_lower))
}

/// Pins background indexing / thumbnailing threads to Windows 11 Efficiency Cores (`EcoQoS`)
/// so background media scanning never steals P-Core cycles or induces playback frame jitter.
#[inline]
pub fn enable_current_thread_eco_qos() {
    set_current_thread_qos(ThreadQoS::Eco);
}

/// Classifies whether `path` resides on a remote network transport (HTTP/HTTPS/RTSP URL,
/// SMB/UNC share `\\server\share`, or a mapped Windows network drive `GetDriveTypeW == DRIVE_REMOTE`).
#[must_use]
fn is_remote_or_network_media_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.contains("://") {
        return true;
    }
    let normalized = if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
        if rest
            .get(..4)
            .is_some_and(|s| s.eq_ignore_ascii_case(r"UNC\"))
        {
            return true;
        }
        rest
    } else if trimmed.starts_with(r"\\") {
        return true;
    } else {
        trimmed
    };

    #[cfg(target_os = "windows")]
    {
        let bytes = normalized.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            const DRIVE_REMOTE_TYPE: u32 = 4;
            let root: [u16; 4] = [u16::from(bytes[0]), u16::from(b':'), u16::from(b'\\'), 0];
            // SAFETY: `root` is a NUL-terminated 4-element UTF-16 `X:\` drive root buffer on stack.
            let drive_type =
                unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
            return drive_type == DRIVE_REMOTE_TYPE;
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = normalized;
    }
    false
}

/// Storage-medium-aware demuxer packet ring sizing:
/// - **Local `NVMe` / SSD / Fixed Drive**: Lean `48MiB` forward / `24MiB` backward (`5s` readahead) keeps
///   active GOP packets hot for instant scrubbing while avoiding `~450 MB` of redundant user-space
///   duplication on top of the Windows NT Standby Page Cache.
/// - **Remote HTTP / RTSP / SMB / NAS / Mapped Network Drive**: Scales dynamically up to
///   `192MiB` forward / `96MiB` backward (`15s` readahead) via `GlobalMemoryStatusEx` to absorb
///   Wi-Fi / WAN / NAS spin-up jitter.
fn query_optimal_demuxer_cache_for_path(
    path: Option<&str>,
) -> (&'static CStr, &'static CStr, &'static CStr) {
    let is_remote = path.is_some_and(is_remote_or_network_media_path);
    if !is_remote {
        return (c"48MiB", c"24MiB", c"5");
    }

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

        #[repr(C)]
        struct MemoryStatusEx {
            dw_length: u32,
            dw_memory_load: u32,
            ull_total_phys: u64,
            ull_avail_phys: u64,
            ull_total_page_file: u64,
            ull_avail_page_file: u64,
            ull_total_virtual: u64,
            ull_avail_virtual: u64,
            ull_avail_extended_virtual: u64,
        }

        type FnGlobalMemoryStatusEx = unsafe extern "system" fn(*mut MemoryStatusEx) -> i32;

        let k32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        // SAFETY: `MemoryStatusEx` has `dw_length` initialized to its exact struct size before FFI call.
        unsafe {
            let h_mod = GetModuleHandleW(k32.as_ptr());
            if !h_mod.is_null()
                && let Some(proc) = GetProcAddress(h_mod, c"GlobalMemoryStatusEx".as_ptr().cast())
            {
                let get_mem: FnGlobalMemoryStatusEx = std::mem::transmute(proc);
                let mut st = MemoryStatusEx {
                    dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
                    dw_memory_load: 0,
                    ull_total_phys: 0,
                    ull_avail_phys: 0,
                    ull_total_page_file: 0,
                    ull_avail_page_file: 0,
                    ull_total_virtual: 0,
                    ull_avail_virtual: 0,
                    ull_avail_extended_virtual: 0,
                };
                if get_mem(&raw mut st) != 0 {
                    let avail_gib = st.ull_avail_phys / (1024 * 1024 * 1024);
                    if avail_gib >= 4 {
                        return (c"192MiB", c"96MiB", c"15");
                    } else if avail_gib >= 2 {
                        return (c"128MiB", c"64MiB", c"12");
                    }
                }
            }
        }
    }
    (c"96MiB", c"48MiB", c"10")
}

/// Returns `true` only when `libmpv`'s `video-sync=display-resample` can lock cleanly to real
/// physical DWM `VSync` + an active audio hardware clock.
///
/// Over Remote Desktop (`SM_REMOTESESSION != 0`) or when no audio render endpoint is present
/// (`ao=null`), `display-resample` loses DWM `VSync` cadence and causes `libmpv`'s `vo` thread to
/// spin at ~95% of a CPU core (22× CPU / 3× GPU 3D regression). Guarding to `video-sync=audio`
/// keeps 87 GB 4K UHD REMUX CPU at `~0.46%`!
#[must_use]
fn should_allow_display_resample() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
        // SAFETY: `GetSystemMetrics(SM_REMOTESESSION)` is a side-effect-free Win32 query.
        let is_rdp = unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
        if is_rdp {
            return false;
        }
        crate::video_host::query_default_audio_render_endpoint_id().is_some()
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

/// Returns `true` for image/bitmap subtitle codecs (Blu-ray PGS, DVD `VobSub`, DVB) whose authored
/// coordinates sit inside the video picture when `sub-pos=100` and require `sub-pos > 100` to
/// shift cleanly down into the bottom cinema black bar.
#[must_use]
pub fn is_bitmap_subtitle_codec(codec: &str) -> bool {
    contains_ascii_nocase(codec, b"pgs")
        || contains_ascii_nocase(codec, b"dvd_subtitle")
        || contains_ascii_nocase(codec, b"vobsub")
        || contains_ascii_nocase(codec, b"dvb_subtitle")
        || contains_ascii_nocase(codec, b"xsub")
        || contains_ascii_nocase(codec, b"bitmap")
        || contains_ascii_nocase(codec, b"sup")
}

/// Computes cinema-calibrated `(sub_scale, sub_pos, bottom_margin_y)` so 2-line CJK/English
/// subtitles sit cleanly inside the bottom black letterbox bar without overlapping the picture.
///
/// - For **text** subtitles (SRT/ASS/VTT): `sub-pos=100` + `sub-margin-y=8` aligns the bottom line
///   flush inside the black bar.
/// - For **bitmap** subtitles (Blu-ray PGS / `VobSub` / DVB): `sub-pos=100` keeps the disc's authored
///   Y coordinate (typically inside the picture at `~84%`), so `sub-pos` is shifted to `113`
///   (`100 + bar_frac * 104`) to drop 1–2 lines cleanly into the center of the bottom black bar.
#[must_use]
pub fn compute_auto_letterbox_subtitle(
    win_w: f32,
    win_h: f32,
    vid_w: u32,
    vid_h: u32,
    is_bitmap_sub: bool,
) -> (f32, i32, i64) {
    let win_ar = if win_h > 1.0 {
        win_w / win_h
    } else {
        16.0 / 9.0
    };
    let vid_ar = if vid_w > 0 && vid_h > 0 {
        vid_w as f32 / vid_h as f32
    } else {
        16.0 / 9.0
    };
    // Only shift subtitles into the lower letterbox bar when the video aspect ratio genuinely
    // exceeds the host viewport aspect ratio (e.g. 2.39:1 video on a 16:9 viewport).
    // On full-frame 16:9 content or 21:9 ultrawide monitors with no geometric black bars, keep
    // subtitles safely inside the active picture instead of pushing PGS off-screen.
    let has_geometric_letterbox = vid_ar > win_ar + 0.05;
    if !has_geometric_letterbox {
        return if is_bitmap_sub {
            (0.80, 100, 16)
        } else {
            (0.85, 98, 20)
        };
    }

    let bar_frac = ((1.0 - win_ar / vid_ar) * 0.5).clamp(0.06, 0.25);
    if is_bitmap_sub {
        let auto_scale = ((bar_frac * 0.68) / 0.135).clamp(0.50, 0.72);
        let rounded_scale = (auto_scale * 50.0).round() / 50.0;
        let auto_pos = (100.0 + bar_frac * 104.0).round().clamp(106.0, 120.0) as i32;
        (rounded_scale, auto_pos, 8)
    } else {
        // Two CJK lines at `sub-font-size=38, sub-scale=1.0` occupy ~13.5% of 720p virtual height.
        // Targeting 72% of the bottom black bar leaves crisp breathing room below the active picture!
        let auto_scale = ((bar_frac * 0.72) / 0.135).clamp(0.50, 0.85);
        let rounded_scale = (auto_scale * 50.0).round() / 50.0;
        (rounded_scale, 100, 8)
    }
}

/// Reads `track-list` and active bitmap-subtitle flag from `libmpv` strictly on the background
/// `saker-mpv-events` thread so the GPUI thread never blocks on `libmpv`'s core lock.
/// # Safety
/// `handle` must be a valid, active `mpv_handle`.
unsafe fn read_tracks_and_bitmap_from_mpv(
    lib: &MpvLib,
    handle: *mut c_void,
) -> (Vec<MediaTrack>, Vec<String>, bool) {
    // SAFETY: Caller guarantees valid `mpv_handle`.
    let count = unsafe { lib.get_prop_i64_cstr(handle, c"track-list/count") }.unwrap_or(0);
    // Query primary `aid` and primary `sid` once so bilingual `secondary-sid` never marks a
    // secondary subtitle as the primary `selected` track (which would corrupt saved preferences).
    // SAFETY: Valid `mpv_handle`.
    let active_aid = unsafe { lib.get_prop_i64_cstr(handle, c"aid") };
    // SAFETY: Valid `mpv_handle`.
    let active_sid = unsafe { lib.get_prop_i64_cstr(handle, c"sid") };
    let mut out = Vec::new();
    let mut ext_paths = Vec::new();
    let mut sub_is_bitmap = false;
    for i in 0..count.clamp(0, 64) {
        // SAFETY: Valid `mpv_handle` property reads.
        let kind = unsafe { lib.get_prop_string(handle, &format!("track-list/{i}/type")) }
            .unwrap_or_default();
        if kind != "audio" && kind != "sub" {
            continue;
        }
        // SAFETY: Valid `mpv_handle` property reads.
        let (id, title, lang, codec, ext_file) = unsafe {
            (
                lib.get_prop_i64(handle, &format!("track-list/{i}/id"))
                    .unwrap_or(0),
                lib.get_prop_string(handle, &format!("track-list/{i}/title"))
                    .unwrap_or_default(),
                lib.get_prop_string(handle, &format!("track-list/{i}/lang"))
                    .unwrap_or_default(),
                lib.get_prop_string(handle, &format!("track-list/{i}/codec"))
                    .unwrap_or_default(),
                lib.get_prop_string(handle, &format!("track-list/{i}/external-filename")),
            )
        };
        if kind == "sub"
            && let Some(ef) = ext_file
            && !ef.is_empty()
        {
            ext_paths.push(ef);
        }
        let selected = if kind == "sub" {
            active_sid == Some(id)
        } else {
            active_aid == Some(id)
        };
        if kind == "sub" && selected && is_bitmap_subtitle_codec(&codec) {
            sub_is_bitmap = true;
        }
        let mut parts: Vec<String> = Vec::new();
        if !title.is_empty() {
            parts.push(title);
        }
        if !lang.is_empty() {
            parts.push(lang.to_uppercase());
        }
        if !codec.is_empty() {
            parts.push(codec.to_uppercase());
        }
        let label = if parts.is_empty() {
            format!("Track #{id}")
        } else {
            parts.join(" · ")
        };
        out.push(MediaTrack {
            id,
            kind,
            label,
            selected,
        });
    }
    if !sub_is_bitmap
        // SAFETY: Valid `mpv_handle` fallback probe for `current-tracks/sub/codec`.
        && let Some(codec) = unsafe { lib.get_prop_string(handle, "current-tracks/sub/codec") }
        && is_bitmap_subtitle_codec(&codec)
    {
        sub_is_bitmap = true;
    }
    (out, ext_paths, sub_is_bitmap)
}

/// Reads `chapter-list` from `libmpv` strictly on the background `saker-mpv-events` thread.
/// # Safety
/// `handle` must be a valid, active `mpv_handle`.
unsafe fn read_chapters_from_mpv(lib: &MpvLib, handle: *mut c_void) -> Vec<ChapterItem> {
    // SAFETY: Caller guarantees valid `mpv_handle`.
    let count = unsafe { lib.get_prop_i64_cstr(handle, c"chapter-list/count") }.unwrap_or(0);
    let mut out = Vec::new();
    for i in 0..count.clamp(0, 128) {
        // SAFETY: Valid `mpv_handle`.
        let title = unsafe { lib.get_prop_string(handle, &format!("chapter-list/{i}/title")) }
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| format!("Chapter {}", i + 1));
        // SAFETY: Valid `mpv_handle`.
        let time_secs = unsafe { lib.get_prop_double(handle, &format!("chapter-list/{i}/time")) }
            .unwrap_or(0.0);
        out.push(ChapterItem {
            index: i as usize,
            title,
            time_secs,
        });
    }
    out
}

pub struct MpvEngine {
    lib: Arc<MpvLib>,
    handle: SendPtr,
    shutdown: Arc<AtomicBool>,
    pub hot: Arc<HotPlaybackState>,
    cold: Arc<Mutex<ColdMediaMetadata>>,
    track_cache: Arc<Mutex<TrackChapterCache>>,
    media_epoch: Arc<AtomicU64>,
    seek_dispatch_lock: Arc<Mutex<()>>,
    pending_resume_secs: Arc<Mutex<Option<f64>>>,
    metrics: Mutex<ProcessMetricsSampler>,
    seek_mailbox: Arc<LockFreeSeekMailbox>,
    keyframe_index: Arc<RwLock<Arc<KeyframeIndex>>>,
    prefetch_offset_slot: Arc<AtomicU64>,
    last_prefetch_bucket: AtomicU64,
    prefetch_worker_handle: Option<Thread>,
    prefetch_thread: Option<JoinHandle<()>>,
    seek_worker_thread_handle: Option<Thread>,
    seek_thread: Option<JoinHandle<()>>,
    event_thread: Option<JoinHandle<()>>,
}

impl MpvEngine {
    pub fn new(wid: i64, wake_tx: Sender<WakeSignal>, cfg: &SakerConfig) -> Result<Self, String> {
        let lib = MpvLib::load_cached()?;

        // SAFETY: `mpv_create` has no preconditions once `libmpv-2.dll` is loaded.
        let handle = unsafe { (lib.mpv_create)() };
        if handle.is_null() {
            return Err("mpv_create() returned null".into());
        }

        let shader_cache_dir = crate::storage::data_dir().join("shader-cache");
        let _ = std::fs::create_dir_all(&shader_cache_dir);
        let shader_cache_str = shader_cache_dir.to_string_lossy().into_owned();
        // Only enable IEC-61937 bitstream passthrough for codecs the active Windows render
        // endpoint actually advertises (`IsFormatSupported(EXCLUSIVE)`). Prevents Bluetooth
        // speakers, headphones, USB DACs & PCM-only monitors from rejecting `spdif-truehd`
        // / `spdif-ac3` and silently falling back to `ao=null` (zero sound)!
        let effective_spdif = if cfg.hdmi_passthrough {
            crate::video_host::default_audio_endpoint_spdif_codecs()
        } else {
            c""
        };
        let initial_spdif_active = !effective_spdif.is_empty();

        // SAFETY: `handle` is newly created and non-null; all options are configured prior to `mpv_initialize`.
        unsafe {
            lib.set_option_i64(handle, c"wid", wid);

            // Extreme-Performance Zero-Copy GPU Pipeline (D3D11 Flip on Windows; VideoToolbox + Metal/Vulkan on macOS)
            let force_swdec =
                cfg.force_software_decode || std::env::var_os("SAKER_FORCE_SWDEC").is_some();
            lib.set_option_cstr(handle, c"vo", c"gpu-next");
            #[cfg(target_os = "windows")]
            {
                lib.set_option_cstr(handle, c"gpu-api", c"d3d11");
                lib.set_option_cstr(handle, c"d3d11-flip", c"yes");
                lib.set_option_cstr(handle, c"gpu-swapchain-depth", c"3");
                lib.set_option_cstr(handle, c"d3d11-sync-interval", c"1");
                lib.set_option_cstr(
                    handle,
                    c"hwdec",
                    if force_swdec {
                        c"no"
                    } else {
                        c"d3d11va,auto-safe"
                    },
                );
                // 4 extra D3D11VA reference surfaces prevent surface-pool starvation during rapid scrubbing
                // while saving ~50 MB VRAM on 4K 10-bit P010 streams vs 6 surfaces (and ~200 MB vs 12).
                lib.set_option_cstr(handle, c"hwdec-extra-frames", c"4");
                lib.set_option_cstr(handle, c"d3d11-output-csp", c"auto");
            }
            #[cfg(target_os = "macos")]
            {
                lib.set_option_cstr(
                    handle,
                    c"hwdec",
                    if force_swdec {
                        c"no"
                    } else {
                        c"videotoolbox,auto-safe"
                    },
                );
                lib.set_option_cstr(handle, c"macos-title-bar-appearance", c"darkAqua");
            }
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            {
                lib.set_option_cstr(
                    handle,
                    c"hwdec",
                    if force_swdec { c"no" } else { c"auto-safe" },
                );
            }
            lib.set_option_cstr(handle, c"target-colorspace-hint", c"yes");
            lib.set_option_cstr(handle, c"gpu-shader-cache", c"yes");
            lib.set_option(handle, "gpu-shader-cache-dir", &shader_cache_str);

            // Scaling & Deband according to user preference
            lib.set_option_cstr(handle, c"profile", c"fast");
            lib.set_option_cstr(
                handle,
                c"scale",
                if cfg.hq_mode {
                    c"ewa_lanczossharp"
                } else {
                    c"spline36"
                },
            );
            lib.set_option_cstr(handle, c"dscale", c"mitchell");
            lib.set_option_cstr(handle, c"deband", if cfg.hq_mode { c"yes" } else { c"no" });

            // Storage-medium-aware circular GOP packet cache (lean 48MiB/24MiB on local NVMe/SSD;
            // auto-scales up to 192MiB/96MiB on NAS/SMB/HTTP streams in `load_file`)
            let (fwd_bytes, back_bytes, readahead_secs) =
                query_optimal_demuxer_cache_for_path(None);
            // Auto-scale FFmpeg software decoder threads (`0` = auto by CPU core count) so 4-core
            // low-end CPUs stay lean while 8-16 core CPUs unlock full 4K AV1/HEVC soft-decode headroom.
            lib.set_option_cstr(handle, c"vd-lavc-threads", c"0");
            lib.set_option_cstr(handle, c"vd-lavc-dr", c"yes");
            lib.set_option_cstr(handle, c"cache", c"auto");
            lib.set_option_cstr(handle, c"stream-buffer-size", c"4MiB");
            lib.set_option_cstr(handle, c"cache-pause-initial", c"no");
            lib.set_option_cstr(handle, c"cache-pause-wait", c"0.15");
            lib.set_option_cstr(handle, c"demuxer-seekable-cache", c"yes");
            lib.set_option_cstr(handle, c"demuxer-max-bytes", fwd_bytes);
            lib.set_option_cstr(handle, c"demuxer-max-back-bytes", back_bytes);
            lib.set_option_cstr(handle, c"demuxer-readahead-secs", readahead_secs);
            // Keep WASAPI Exclusive / HDMI AVR hardware clock warm across seeks (`0 ms` re-lock,
            // eliminates 2–3s post-seek `display-resample` A-V convergence jitter on 4K REMUX!).
            lib.set_option_cstr(handle, c"audio-stream-silence", c"yes");

            // High-refresh-rate frame pacing & native WASAPI audio
            let use_display_resample = cfg.display_resample && should_allow_display_resample();
            lib.set_option_cstr(
                handle,
                c"video-sync",
                if use_display_resample {
                    c"display-resample"
                } else {
                    c"audio"
                },
            );
            lib.set_option_cstr(handle, c"interpolation", c"no");
            // Prefer native WASAPI (Windows) / CoreAudio (macOS) with graceful `null` fallback!
            #[cfg(target_os = "windows")]
            lib.set_option_cstr(handle, c"ao", c"wasapi,null");
            #[cfg(target_os = "macos")]
            lib.set_option_cstr(handle, c"ao", c"coreaudio,null");
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            lib.set_option_cstr(handle, c"ao", c"auto,null");
            if cfg.audio_exclusive || initial_spdif_active {
                lib.set_option_cstr(handle, c"audio-exclusive", c"yes");
            }
            if initial_spdif_active {
                lib.set_option_cstr(handle, c"audio-spdif", effective_spdif);
            }

            // Strip built-in Lua/OSC/stats/ytdl overhead for <50ms startup
            lib.set_option_cstr(handle, c"load-scripts", c"no");
            lib.set_option_cstr(handle, c"load-stats-overlay", c"no");
            lib.set_option_cstr(handle, c"load-console", c"no");
            lib.set_option_cstr(handle, c"ytdl", c"no");

            // Power-user mpv.conf / input.conf compatibility
            lib.set_option_cstr(handle, c"config", c"yes");

            // Clean player UX defaults + Font Scheme A subtitles (Noto Sans SC)
            lib.set_option_cstr(handle, c"keep-open", c"yes");
            lib.set_option_cstr(handle, c"osc", c"no");
            lib.set_option_cstr(handle, c"osd-level", c"0");
            lib.set_option_cstr(handle, c"input-default-bindings", c"no");
            lib.set_option_cstr(handle, c"input-vo-keyboard", c"no");
            // Use `default` so Two-Tier seek flags (`absolute+keyframes` during fast drag vs
            // `absolute+exact` on settle / micro-scrub) execute without global forced P/B decode stalls!
            lib.set_option_cstr(handle, c"hr-seek", c"default");
            // Keep `hr-seek-framedrop=yes` (mpv default): lets mpv silently skip intermediate P/B
            // chase frames between IDR and exact target instead of stalling A-V sync after seek!
            lib.set_option_cstr(handle, c"hr-seek-framedrop", c"yes");
            lib.set_option_cstr(handle, c"audio-pitch-correction", c"yes");
            lib.set_option_cstr(handle, c"sub-auto", c"fuzzy");
            lib.set_option_cstr(handle, c"sub-codepage", c"auto");
            lib.set_option_cstr(handle, c"sub-fix-timing", c"yes");
            lib.set_option_cstr(
                handle,
                c"sub-file-paths",
                c"Subs;Sub;subs;sub;Subtitles;subtitles",
            );
            lib.set_option_cstr(handle, c"sub-font", c"Noto Sans SC");
            lib.set_option_cstr(handle, c"sub-font-size", c"38");
            let sub_scale_s = format!("{:.2}", cfg.sub_scale.clamp(0.45, 2.0));
            lib.set_option(handle, "sub-scale", &sub_scale_s);
            lib.set_option_cstr(handle, c"sub-use-margins", c"yes");
            lib.set_option_cstr(handle, c"sub-ass-force-margins", c"yes");
            let ass_ov = if cfg.sub_style_preset != 0 || cfg.sub_bold {
                c"force"
            } else {
                c"yes"
            };
            lib.set_option_cstr(handle, c"sub-ass-override", ass_ov);
            lib.set_option_cstr(handle, c"sub-ass-style-overrides", c"MarginV=10");
            let sub_pos_s = format!("{}", cfg.sub_pos.clamp(20, 100));
            lib.set_option(handle, "sub-pos", &sub_pos_s);
            let sub_spec = crate::storage::subtitle_style_spec(cfg.sub_style_preset);
            lib.set_option(handle, "sub-color", sub_spec.mpv_color);
            lib.set_option(handle, "sub-back-color", sub_spec.mpv_back_color);
            lib.set_option(handle, "sub-border-color", sub_spec.mpv_border_color);
            let border_s = format!("{:.1}", sub_spec.mpv_border_size);
            lib.set_option(handle, "sub-border-size", &border_s);
            let shadow_s = format!("{:.1}", sub_spec.mpv_shadow_offset);
            lib.set_option(handle, "sub-shadow-offset", &shadow_s);
            lib.set_option(handle, "sub-shadow-color", sub_spec.mpv_shadow_color);
            lib.set_option_cstr(
                handle,
                c"sub-bold",
                if cfg.sub_bold { c"yes" } else { c"no" },
            );
            lib.set_option_cstr(handle, c"sub-margin-y", c"8");
            lib.set_option_cstr(handle, c"slang", c"zh,zh-CN,chi,zho,chs,sc,en");
            lib.set_option_cstr(handle, c"alang", c"zh,zh-CN,chi,zho,jpn,ja,en");
            lib.set_option_cstr(handle, c"volume-max", c"150");
            // Power-user drop-in `<data_dir>/mpv.conf` overrides (`wid` is strictly blocked)
            for (k, v) in crate::glsl_shaders::load_user_mpv_conf_options() {
                lib.set_option(handle, &k, &v);
            }

            let err = (lib.mpv_initialize)(handle);
            if err < 0 {
                let msg = lib.error_string(err);
                (lib.mpv_terminate_destroy)(handle);
                return Err(format!("mpv_initialize(gpu-next) failed: {msg}"));
            }

            lib.observe(handle, OBS_PAUSE, c"pause", MPV_FORMAT_FLAG);
            lib.observe(handle, OBS_TIME_POS, c"time-pos", MPV_FORMAT_DOUBLE);
            lib.observe(handle, OBS_DURATION, c"duration", MPV_FORMAT_DOUBLE);
            lib.observe(handle, OBS_VOLUME, c"volume", MPV_FORMAT_DOUBLE);
            lib.observe(handle, OBS_MUTE, c"mute", MPV_FORMAT_FLAG);
            lib.observe(handle, OBS_SPEED, c"speed", MPV_FORMAT_DOUBLE);
            lib.observe(handle, OBS_TITLE, c"media-title", MPV_FORMAT_STRING);
            lib.observe(handle, OBS_VIDEO_W, c"video-params/w", MPV_FORMAT_INT64);
            lib.observe(handle, OBS_VIDEO_H, c"video-params/h", MPV_FORMAT_INT64);
            lib.observe(handle, OBS_HWDEC, c"hwdec-current", MPV_FORMAT_STRING);
            lib.observe(handle, OBS_VO, c"current-vo", MPV_FORMAT_STRING);
            lib.observe(
                handle,
                OBS_PRIMARIES,
                c"video-params/primaries",
                MPV_FORMAT_STRING,
            );
            lib.observe(handle, OBS_GAMMA, c"video-params/gamma", MPV_FORMAT_STRING);
            lib.observe(
                handle,
                OBS_PIXFMT,
                c"video-params/pixelformat",
                MPV_FORMAT_STRING,
            );
            lib.observe(handle, OBS_CHAPTER, c"chapter", MPV_FORMAT_INT64);
            lib.observe(
                handle,
                OBS_AUDIO_CODEC,
                c"audio-codec-name",
                MPV_FORMAT_STRING,
            );
            lib.observe(
                handle,
                OBS_AUDIO_RATE,
                c"audio-params/samplerate",
                MPV_FORMAT_INT64,
            );
            lib.observe(
                handle,
                OBS_AUDIO_FMT,
                c"audio-params/format",
                MPV_FORMAT_STRING,
            );
            lib.observe(handle, OBS_EOF_REACHED, c"eof-reached", MPV_FORMAT_FLAG);
            lib.observe(handle, OBS_CURRENT_AO, c"current-ao", MPV_FORMAT_STRING);
            lib.observe(handle, OBS_SUB_TEXT, c"sub-text", MPV_FORMAT_STRING);
            lib.observe(
                handle,
                OBS_AUDIO_DEVICE_LIST,
                c"audio-device-list",
                MPV_FORMAT_NONE,
            );
            lib.observe(
                handle,
                OBS_TRACK_LIST_COUNT,
                c"track-list/count",
                MPV_FORMAT_NONE,
            );
            lib.observe(
                handle,
                OBS_CHAPTER_LIST_COUNT,
                c"chapter-list/count",
                MPV_FORMAT_NONE,
            );
            lib.observe(handle, OBS_AID, c"aid", MPV_FORMAT_NONE);
            lib.observe(handle, OBS_SID, c"sid", MPV_FORMAT_NONE);
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let hot = Arc::new(HotPlaybackState::new(cfg));
        hot.spdif_active
            .store(initial_spdif_active, Ordering::Release);
        let cold = Arc::new(Mutex::new(ColdMediaMetadata {
            current_vo: SharedString::new_static("gpu-next"),
            current_ao: SharedString::new_static(if cfg!(target_os = "macos") {
                "coreaudio"
            } else {
                "wasapi"
            }),
            ..Default::default()
        }));
        let track_cache = Arc::new(Mutex::new(TrackChapterCache::default()));
        let media_epoch = Arc::new(AtomicU64::new(0));
        let seek_dispatch_lock = Arc::new(Mutex::new(()));
        let pending_resume_secs = Arc::new(Mutex::new(None));

        let ev_lib = lib.clone();
        let ev_handle = SendPtr(handle);
        let ev_shutdown = shutdown.clone();
        let ev_hot = hot.clone();
        let ev_cold = cold.clone();
        let ev_track_cache = track_cache.clone();
        let ev_media_epoch = media_epoch.clone();
        let ev_resume = pending_resume_secs.clone();
        let ev_wake_tx = wake_tx;
        let event_thread = match thread::Builder::new()
            .name("saker-mpv-events".into())
            .spawn(move || {
                let _mmcss = MmcssGuard::register_pro_audio();
                let ev_handle = ev_handle;
                let raw_handle = ev_handle.0;
                let mut eof_signaled_epoch: u64 = 0;

                while !ev_shutdown.load(Ordering::Relaxed) {
                    // TRUE 0-wakeup OS wait (-1.0): wakes ONLY on real mpv events or `mpv_wakeup()`!
                    // SAFETY: `raw_handle` stays valid until this thread exits and is joined in `Drop`.
                    let ev_ptr = unsafe { (ev_lib.mpv_wait_event)(raw_handle, -1.0) };
                    if ev_ptr.is_null() {
                        continue;
                    }
                    // SAFETY: `ev_ptr` is valid until the next `mpv_wait_event` call on this thread.
                    let ev = unsafe { &*ev_ptr };
                    match ev.event_id {
                        MPV_EVENT_SHUTDOWN => break,
                        MPV_EVENT_FILE_LOADED => {
                            eof_signaled_epoch = 0;
                            ev_hot.has_media.store(true, Ordering::Release);
                            ev_hot.eof_reached.store(false, Ordering::Relaxed);
                            if let Some(pos) = ev_resume.lock().take()
                                && pos >= 5.0
                            {
                                let val = format!("{pos:.2}");
                                // SAFETY: `raw_handle` is valid; universal seek-on-load resume.
                                unsafe {
                                    ev_lib.command(raw_handle, &["seek", &val, "absolute+exact"]);
                                }
                            }
                            // Pull audio tags once on file load (zero per-frame cost)
                            // SAFETY: `raw_handle` is valid and initialized.
                            let (artist, album, date) = unsafe {
                                (
                                    ev_lib
                                        .get_prop_string_cstr(raw_handle, c"metadata/by-key/artist")
                                        .or_else(|| {
                                            ev_lib.get_prop_string_cstr(
                                                raw_handle,
                                                c"metadata/by-key/ARTIST",
                                            )
                                        })
                                        .unwrap_or_default(),
                                    ev_lib
                                        .get_prop_string_cstr(raw_handle, c"metadata/by-key/album")
                                        .or_else(|| {
                                            ev_lib.get_prop_string_cstr(
                                                raw_handle,
                                                c"metadata/by-key/ALBUM",
                                            )
                                        })
                                        .unwrap_or_default(),
                                    ev_lib
                                        .get_prop_string_cstr(raw_handle, c"metadata/by-key/date")
                                        .or_else(|| {
                                            ev_lib.get_prop_string_cstr(
                                                raw_handle,
                                                c"metadata/by-key/year",
                                            )
                                        })
                                        .unwrap_or_default(),
                                )
                            };
                            {
                                let clean_artist = normalize_media_metadata(&artist);
                                let clean_album = normalize_media_metadata(&album);
                                let clean_date = normalize_media_metadata(&date);
                                let mut c = ev_cold.lock();
                                c.artist = SharedString::from(clean_artist);
                                c.album = if !clean_album.is_empty() && !clean_date.is_empty() {
                                    SharedString::from(format!("{clean_album} · {clean_date}"))
                                } else {
                                    SharedString::from(clean_album)
                                };
                            }
                            ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                            // Clear persistent `start` property once the file has loaded so
                            // reloads/playlist advances never inherit a stale resume timestamp.
                            // SAFETY: `raw_handle` is a valid active `mpv_handle` on the event thread.
                            unsafe {
                                ev_lib.set_prop_cstr(raw_handle, c"start", c"none");
                            }
                            let ep = ev_media_epoch.load(Ordering::Acquire);
                            // SAFETY: `raw_handle` is valid on this background event thread.
                            let (tracks, ext_paths, sub_is_bmp) =
                                unsafe { read_tracks_and_bitmap_from_mpv(&ev_lib, raw_handle) };
                            // SAFETY: `raw_handle` is valid on this background event thread.
                            let chapters = unsafe { read_chapters_from_mpv(&ev_lib, raw_handle) };
                            {
                                let mut tc = ev_track_cache.lock();
                                if ev_media_epoch.load(Ordering::Acquire) == ep {
                                    tc.epoch = ep;
                                    tc.tracks = tracks;
                                    tc.external_sub_paths = ext_paths;
                                    tc.chapters = chapters;
                                    tc.active_sub_is_bitmap = sub_is_bmp;
                                }
                            }
                            ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                            set_display_keep_awake(
                                !ev_hot.is_audio_only.load(Ordering::Relaxed)
                                    && !ev_hot.is_paused.load(Ordering::Relaxed),
                            );
                            let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                        }
                        MPV_EVENT_END_FILE => {
                            if !ev.data.is_null() {
                                // SAFETY: `MPV_EVENT_END_FILE` delivers a valid `MpvEventEndFile` pointer.
                                let end = unsafe { &*ev.data.cast::<MpvEventEndFile>() };
                                if end.error < 0 {
                                    // SAFETY: Valid `MpvLib` error translation.
                                    let err_msg = unsafe { ev_lib.error_string(end.error) };
                                    ev_hot.has_media.store(false, Ordering::Release);
                                    ev_cold.lock().last_error = SharedString::from(err_msg);
                                    ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    set_display_keep_awake(false);
                                } else if end.reason == MPV_END_FILE_REASON_EOF {
                                    let ep = ev_media_epoch.load(Ordering::Acquire);
                                    if ep == 0 || eof_signaled_epoch != ep {
                                        eof_signaled_epoch = ep;
                                        ev_hot.eof_count.fetch_add(1, Ordering::Release);
                                    }
                                    set_display_keep_awake(false);
                                }
                            }
                            let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                        }
                        MPV_EVENT_PROPERTY_CHANGE => {
                            if ev.data.is_null() {
                                continue;
                            }
                            // SAFETY: `MPV_EVENT_PROPERTY_CHANGE` delivers a valid `MpvEventProperty` pointer.
                            let prop = unsafe { &*ev.data.cast::<MpvEventProperty>() };
                            if ev.reply_userdata == OBS_AUDIO_DEVICE_LIST {
                                ev_hot.audio_hotplug_gen.fetch_add(1, Ordering::Release);
                                let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                continue;
                            }
                            if matches!(
                                ev.reply_userdata,
                                OBS_TRACK_LIST_COUNT | OBS_AID | OBS_SID
                            ) {
                                let ep = ev_media_epoch.load(Ordering::Acquire);
                                // SAFETY: `raw_handle` is valid on this background event thread.
                                let (tracks, ext_paths, sub_is_bmp) = unsafe {
                                    read_tracks_and_bitmap_from_mpv(&ev_lib, raw_handle)
                                };
                                {
                                    let mut tc = ev_track_cache.lock();
                                    if ev_media_epoch.load(Ordering::Acquire) == ep {
                                        tc.epoch = ep;
                                        tc.tracks = tracks;
                                        tc.external_sub_paths = ext_paths;
                                        tc.active_sub_is_bitmap = sub_is_bmp;
                                    }
                                }
                                ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                continue;
                            }
                            if ev.reply_userdata == OBS_CHAPTER_LIST_COUNT {
                                let ep = ev_media_epoch.load(Ordering::Acquire);
                                // SAFETY: `raw_handle` is valid on this background event thread.
                                let chapters =
                                    unsafe { read_chapters_from_mpv(&ev_lib, raw_handle) };
                                {
                                    let mut tc = ev_track_cache.lock();
                                    if ev_media_epoch.load(Ordering::Acquire) == ep {
                                        tc.epoch = ep;
                                        tc.chapters = chapters;
                                    }
                                }
                                ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                continue;
                            }
                            if prop.data.is_null() {
                                if ev.reply_userdata == OBS_CURRENT_AO {
                                    ev_hot.current_ao_is_null.store(true, Ordering::Release);
                                    ev_cold.lock().current_ao = SharedString::new_static("null");
                                    ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                }
                                continue;
                            }
                            // O(1) integer jump-table dispatch — ZERO CStr strlen/UTF-8 work per frame!
                            match (ev.reply_userdata, prop.format) {
                                (OBS_PAUSE, MPV_FORMAT_FLAG) => {
                                    // SAFETY: `MPV_FORMAT_FLAG` carries a valid `c_int` pointer.
                                    let paused = unsafe { *prop.data.cast::<c_int>() } != 0;
                                    ev_hot.is_paused.store(paused, Ordering::Release);
                                    set_display_keep_awake(
                                        ev_hot.has_media.load(Ordering::Relaxed)
                                            && !ev_hot.is_audio_only.load(Ordering::Relaxed)
                                            && !ev_hot.eof_reached.load(Ordering::Relaxed)
                                            && !paused,
                                    );
                                    let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                }
                                (OBS_TIME_POS, MPV_FORMAT_DOUBLE) => {
                                    // SAFETY: `MPV_FORMAT_DOUBLE` carries a valid `f64` pointer.
                                    let v = unsafe { *prop.data.cast::<f64>() };
                                    ev_hot.position_bits.store(v.to_bits(), Ordering::Relaxed);
                                }
                                (OBS_DURATION, MPV_FORMAT_DOUBLE) => {
                                    // SAFETY: `MPV_FORMAT_DOUBLE` carries a valid `f64` pointer.
                                    let v = unsafe { *prop.data.cast::<f64>() };
                                    ev_hot.duration_bits.store(v.to_bits(), Ordering::Relaxed);
                                }
                                (OBS_VOLUME, MPV_FORMAT_DOUBLE) => {
                                    // SAFETY: `MPV_FORMAT_DOUBLE` carries a valid `f64` pointer.
                                    let v = unsafe { *prop.data.cast::<f64>() };
                                    ev_hot.volume_bits.store(v.to_bits(), Ordering::Relaxed);
                                    let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                }
                                (OBS_MUTE, MPV_FORMAT_FLAG) => {
                                    // SAFETY: `MPV_FORMAT_FLAG` carries a valid `c_int` pointer.
                                    let m = unsafe { *prop.data.cast::<c_int>() } != 0;
                                    ev_hot.is_muted.store(m, Ordering::Relaxed);
                                    let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                }
                                (OBS_EOF_REACHED, MPV_FORMAT_FLAG) => {
                                    // SAFETY: `MPV_FORMAT_FLAG` carries a valid `c_int` pointer.
                                    let eof = unsafe { *prop.data.cast::<c_int>() } != 0;
                                    ev_hot.eof_reached.store(eof, Ordering::Relaxed);
                                    let ep = ev_media_epoch.load(Ordering::Acquire);
                                    if eof {
                                        // With `keep-open=yes`, mpv pauses at video EOF and sets
                                        // `eof-reached=true` without emitting `MPV_EVENT_END_FILE`!
                                        if ep != 0 && eof_signaled_epoch != ep {
                                            eof_signaled_epoch = ep;
                                            ev_hot.eof_count.fetch_add(1, Ordering::Release);
                                        }
                                        set_display_keep_awake(false);
                                        let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                    } else if eof_signaled_epoch == ep {
                                        eof_signaled_epoch = 0;
                                    }
                                }
                                (OBS_SPEED, MPV_FORMAT_DOUBLE) => {
                                    // SAFETY: `MPV_FORMAT_DOUBLE` carries a valid `f64` pointer.
                                    let v = unsafe { *prop.data.cast::<f64>() };
                                    ev_hot.speed_bits.store(v.to_bits(), Ordering::Relaxed);
                                }
                                (OBS_VIDEO_W, MPV_FORMAT_INT64) => {
                                    // SAFETY: `MPV_FORMAT_INT64` carries a valid `i64` pointer.
                                    let w = unsafe { *prop.data.cast::<i64>() }.max(0) as u32;
                                    let prev_w = ev_hot.video_width.swap(w, Ordering::Relaxed);
                                    // 8K / 5K+ high-bitrate auto-boost: expand demuxer cache to
                                    // 384MiB/128MiB for 200-400 Mbps GOPs and tighten DPB extra
                                    // surfaces to 3 (~100 MB VRAM saved per 8K 10-bit surface!).
                                    if w >= 5120 && prev_w < 5120 {
                                        // SAFETY: `raw_handle` is a valid active `mpv_handle`.
                                        unsafe {
                                            ev_lib.set_prop_cstr(
                                                raw_handle,
                                                c"demuxer-max-bytes",
                                                c"384MiB",
                                            );
                                            ev_lib.set_prop_cstr(
                                                raw_handle,
                                                c"demuxer-max-back-bytes",
                                                c"128MiB",
                                            );
                                            ev_lib.set_prop_cstr(
                                                raw_handle,
                                                c"hwdec-extra-frames",
                                                c"3",
                                            );
                                        }
                                    }
                                }
                                (OBS_VIDEO_H, MPV_FORMAT_INT64) => {
                                    // SAFETY: `MPV_FORMAT_INT64` carries a valid `i64` pointer.
                                    let h = unsafe { *prop.data.cast::<i64>() }.max(0) as u32;
                                    ev_hot.video_height.store(h, Ordering::Relaxed);
                                }
                                (OBS_AUDIO_RATE, MPV_FORMAT_INT64) => {
                                    // SAFETY: `MPV_FORMAT_INT64` carries a valid `i64` pointer.
                                    let r = unsafe { *prop.data.cast::<i64>() }.max(0) as u32;
                                    ev_hot.audio_samplerate.store(r, Ordering::Relaxed);
                                }
                                (OBS_CHAPTER, MPV_FORMAT_INT64) => {
                                    // SAFETY: `MPV_FORMAT_INT64` carries a valid `i64` pointer.
                                    let ch = unsafe { *prop.data.cast::<i64>() };
                                    ev_hot.current_chapter.store(ch, Ordering::Relaxed);
                                }
                                (OBS_TITLE, MPV_FORMAT_STRING) => {
                                    // SAFETY: `MPV_FORMAT_STRING` carries `*const *const c_char`.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().title =
                                            SharedString::from(normalize_media_metadata(&v));
                                        ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    }
                                }
                                (OBS_HWDEC, MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().hwdec_current = SharedString::from(v);
                                        ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    }
                                }
                                (OBS_VO, MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().current_vo = SharedString::from(v);
                                        ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    }
                                }
                                (OBS_PRIMARIES, MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().color_primaries = SharedString::from(v);
                                        ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    }
                                }
                                (OBS_GAMMA, MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().color_gamma = SharedString::from(v);
                                        ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    }
                                }
                                (OBS_PIXFMT, MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().pixel_format = SharedString::from(v);
                                        ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    }
                                }
                                (OBS_AUDIO_CODEC, MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().audio_codec = SharedString::from(v);
                                        ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    }
                                }
                                (OBS_AUDIO_FMT, MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    if let Some(v) = unsafe { read_cstr_prop(prop.data) } {
                                        ev_cold.lock().audio_format = SharedString::from(v);
                                        ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    }
                                }
                                (OBS_SUB_TEXT, MPV_FORMAT_STRING) => {
                                    // SAFETY: `MPV_FORMAT_STRING` carries `*const *const c_char`.
                                    let lines = unsafe { read_cstr_prop(prop.data) }.map_or(0_u32, |s| {
                                        s.lines()
                                            .filter(|l| !l.trim().is_empty())
                                            .count()
                                            .min(4) as u32
                                    });
                                    let prev = ev_hot.sub_active_lines.swap(lines, Ordering::AcqRel);
                                    if lines > 0 {
                                        ev_hot.sub_recent_lines.store(lines, Ordering::Release);
                                    }
                                    if prev != lines {
                                        let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                    }
                                }
                                (OBS_SUB_TEXT, _) => {
                                    if ev_hot.sub_active_lines.swap(0, Ordering::AcqRel) != 0 {
                                        let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                    }
                                }
                                (OBS_CURRENT_AO, MPV_FORMAT_STRING) => {
                                    // SAFETY: Same as above.
                                    let ao_str =
                                        unsafe { read_cstr_prop(prop.data) }.unwrap_or_default();
                                    let is_null = ao_str.is_empty() || ao_str == "null";
                                    ev_hot.current_ao_is_null.store(is_null, Ordering::Release);
                                    ev_cold.lock().current_ao = if is_null {
                                        SharedString::new_static("null")
                                    } else {
                                        SharedString::from(ao_str)
                                    };
                                    ev_hot.cold_gen.fetch_add(1, Ordering::Release);
                                    let _ = ev_wake_tx.try_send(WakeSignal::StateChanged);
                                    // Belt-and-suspenders self-healing: if `wasapi` rejected an
                                    // IEC-61937 bitstream (e.g., TrueHD 7.1 on an ARC-only TV) and
                                    // fell through to `ao=null` while a real audio endpoint exists,
                                    // immediately clear `audio-spdif` and reload WASAPI in PCM mode!
                                    if is_null
                                        && ev_hot.spdif_active.swap(false, Ordering::AcqRel)
                                        && crate::video_host::query_default_audio_render_endpoint_id()
                                            .is_some()
                                    {
                                        let want_excl =
                                            ev_hot.audio_exclusive.load(Ordering::Relaxed);
                                        // SAFETY: Valid `raw_handle` on the mpv event thread.
                                        unsafe {
                                            ev_lib.set_prop_cstr(raw_handle, c"audio-spdif", c"");
                                            ev_lib.set_prop_cstr(
                                                raw_handle,
                                                c"audio-exclusive",
                                                if want_excl { c"yes" } else { c"no" },
                                            );
                                            ev_lib.command_cstr(raw_handle, &[c"ao-reload"]);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
                set_display_keep_awake(false);
            }) {
            Ok(jh) => jh,
            Err(e) => {
                // SAFETY: `event_thread` failed to start, so we exclusively own `handle`.
                unsafe { (lib.mpv_terminate_destroy)(handle) };
                return Err(format!("Failed to spawn event thread: {e}"));
            }
        };

        let seek_mailbox = Arc::new(LockFreeSeekMailbox::new());
        let keyframe_index = Arc::new(RwLock::new(Arc::new(KeyframeIndex::default())));

        let sk_lib = lib.clone();
        let sk_handle = SendPtr(handle);
        let sk_shutdown = shutdown.clone();
        let sk_mailbox = seek_mailbox.clone();
        let sk_hot = hot.clone();
        let sk_epoch = media_epoch.clone();
        let sk_lock = seek_dispatch_lock.clone();

        let seek_thread = match thread::Builder::new()
            .name("saker-seek-worker".into())
            .spawn(move || {
                use std::io::Write as _;
                let _mmcss = MmcssGuard::register_pro_audio();
                let sk_handle = sk_handle;
                let raw_handle = sk_handle.0;
                let mut last_seq = 0_u32;

                while !sk_shutdown.load(Ordering::Acquire) {
                    if let Some((req_ep, target_secs, force_exact)) =
                        sk_mailbox.take_if_newer_with_epoch(&mut last_seq)
                    {
                        let audio_only = sk_hot.is_audio_only.load(Ordering::Relaxed);
                        // Keep Video scrub/drop strictly on instant IDR keyframes (`absolute+keyframes`)
                        // to eliminate the 250-600ms post-seek multi-frame decode hitch on 4K60 HEVC!
                        let use_exact = force_exact || audio_only;
                        let flags = if use_exact {
                            c"absolute+exact"
                        } else {
                            c"absolute+keyframes"
                        };

                        let mut buf = [0_u8; 32];
                        let mut cursor = std::io::Cursor::new(&mut buf[..31]);
                        if write!(cursor, "{target_secs:.3}").is_ok() {
                            let written = cursor.position() as usize;
                            buf[written] = 0;
                            if let Ok(target_cstr) = CStr::from_bytes_with_nul(&buf[..=written]) {
                                // Serialize against `load_file` so a late seek dequeued from movie A
                                // can never be dispatched after `loadfile` for movie B!
                                let _guard = sk_lock.lock();
                                let cur_ep = sk_epoch.load(Ordering::Acquire) as u32;
                                if req_ep == 0 || req_ep == cur_ep {
                                    // SAFETY: Valid `mpv_handle`; asynchronous dispatch lets `libmpv`
                                    // immediately cancel & supersede any in-flight stale drag seek
                                    // instead of blocking `300+ ms` over NAS SMB before starting `exact`!
                                    unsafe {
                                        sk_lib.command_cstr(
                                            raw_handle,
                                            &[c"seek", target_cstr, flags],
                                        );
                                    }
                                }
                            }
                        }
                        continue;
                    }
                    thread::park_timeout(Duration::from_millis(250));
                }
            }) {
            Ok(jh) => jh,
            Err(e) => {
                shutdown.store(true, Ordering::SeqCst);
                // SAFETY: Wake and join `event_thread` before destroying `handle`.
                unsafe { (lib.mpv_wakeup)(handle) };
                let _ = event_thread.join();
                // SAFETY: `event_thread` has joined and no other worker exists.
                unsafe { (lib.mpv_terminate_destroy)(handle) };
                return Err(format!("Failed to spawn seek worker thread: {e}"));
            }
        };

        let seek_worker_thread_handle = Some(seek_thread.thread().clone());

        // Dedicated EcoQoS speculative GOP byte-range prefetcher (`0%` CPU / `0` wakeups when idle)
        let prefetch_offset_slot = Arc::new(AtomicU64::new(u64::MAX));
        let pf_slot = prefetch_offset_slot.clone();
        let pf_shutdown = shutdown.clone();
        let pf_cold = cold.clone();
        let prefetch_thread = thread::Builder::new()
            .name("saker-gop-prefetch".into())
            .spawn(move || {
                enable_current_thread_eco_qos();
                while !pf_shutdown.load(Ordering::Relaxed) {
                    let off = pf_slot.swap(u64::MAX, Ordering::AcqRel);
                    if off != u64::MAX {
                        let path_str = pf_cold.lock().file_path.to_string();
                        if !path_str.is_empty()
                            && !path_str.contains("://")
                            && crate::mmap_io::is_local_fixed_drive(Path::new(&path_str))
                        {
                            crate::mpv_ffi::prefetch_file_range_into_os_cache(
                                Path::new(&path_str),
                                off,
                                4 * 1024 * 1024,
                            );
                        }
                        continue;
                    }
                    thread::park();
                }
            })
            .ok();
        let prefetch_worker_handle = prefetch_thread.as_ref().map(|t| t.thread().clone());

        Ok(Self {
            lib,
            handle: SendPtr(handle),
            shutdown,
            hot,
            cold,
            track_cache,
            media_epoch,
            seek_dispatch_lock,
            pending_resume_secs,
            metrics: Mutex::new(ProcessMetricsSampler::new()),
            seek_mailbox,
            keyframe_index,
            prefetch_offset_slot,
            last_prefetch_bucket: AtomicU64::new(u64::MAX),
            prefetch_worker_handle,
            prefetch_thread,
            seek_worker_thread_handle,
            seek_thread: Some(seek_thread),
            event_thread: Some(event_thread),
        })
    }

    /// Immediately silences audio and stops playback asynchronously without blocking the UI thread.
    pub fn stop_playback(&self) {
        self.seek_mailbox.reset();
        self.hot.has_media.store(false, Ordering::SeqCst);
        self.hot.is_paused.store(true, Ordering::SeqCst);
        // SAFETY: Valid `mpv_handle`; async commands never deadlock with the Win32 UI thread.
        unsafe {
            self.lib.command_cstr(self.handle.0, &[c"stop"]);
        }
        set_display_keep_awake(false);
    }

    /// Immediately silences audio, stops playback, and signals `libmpv` to shut down asynchronously.
    pub fn stop_for_exit(&self) {
        self.seek_mailbox.reset();
        self.hot.is_paused.store(true, Ordering::SeqCst);
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(th) = &self.seek_worker_thread_handle {
            th.unpark();
        }
        if let Some(th) = &self.prefetch_worker_handle {
            th.unpark();
        }
        // SAFETY: Valid `mpv_handle`; async commands never deadlock with the Win32 UI thread.
        unsafe {
            self.lib.set_prop_flag_async(self.handle.0, c"mute", true);
            self.lib.command_cstr(self.handle.0, &[c"stop"]);
            self.lib.command_cstr(self.handle.0, &[c"quit"]);
            (self.lib.mpv_wakeup)(self.handle.0);
        }
        set_display_keep_awake(false);
    }

    /// Zero-allocation in-place snapshot sync: reads lock-free atomics and ONLY locks `cold`
    /// when `cold_gen` has actually changed. Returns `true` if any rendered field changed.
    pub fn sync_snapshot(&self, snap: &mut PlaybackSnapshot) -> bool {
        // ARMv8 Acquire order matches reverse of `load_file` (`cold_gen` Release -> `has_media` Release):
        // Acquire `has_media` first, then Acquire `cold_gen`, then read remaining fields!
        let has_media = self.hot.has_media.load(Ordering::Acquire);
        let cold_gen = self.hot.cold_gen.load(Ordering::Acquire);
        let is_audio_only = self.hot.is_audio_only.load(Ordering::Relaxed);
        let is_paused = self.hot.is_paused.load(Ordering::Relaxed);
        let is_muted = self.hot.is_muted.load(Ordering::Relaxed);
        let position = self.hot.position();
        let duration = self.hot.duration();
        let volume = self.hot.volume();
        let speed = self.hot.speed();
        let video_width = self.hot.video_width.load(Ordering::Relaxed);
        let video_height = self.hot.video_height.load(Ordering::Relaxed);
        let audio_samplerate = self.hot.audio_samplerate.load(Ordering::Relaxed);
        let current_chapter = self.hot.current_chapter.load(Ordering::Relaxed);
        let hq_mode = self.hot.hq_mode.load(Ordering::Relaxed);
        let audio_exclusive = self.hot.audio_exclusive.load(Ordering::Relaxed);
        let display_resample = self.hot.display_resample.load(Ordering::Relaxed);
        let audio_passthrough_active = self.hot.spdif_active.load(Ordering::Relaxed);

        let mut changed = has_media != snap.has_media
            || is_audio_only != snap.is_audio_only
            || is_paused != snap.is_paused
            || is_muted != snap.is_muted
            || (position - snap.position).abs() > 0.12
            || (duration - snap.duration).abs() > 0.12
            || (volume - snap.volume).abs() > 0.1
            || (speed - snap.speed).abs() > 0.01
            || video_width != snap.video_width
            || video_height != snap.video_height
            || audio_samplerate != snap.audio_samplerate
            || current_chapter != snap.current_chapter
            || hq_mode != snap.hq_mode
            || audio_exclusive != snap.audio_exclusive
            || display_resample != snap.display_resample
            || audio_passthrough_active != snap.audio_passthrough_active;

        snap.has_media = has_media;
        snap.is_audio_only = is_audio_only;
        snap.is_paused = is_paused;
        snap.is_muted = is_muted;
        snap.position = position;
        snap.duration = duration;
        snap.volume = volume;
        snap.speed = speed;
        snap.video_width = video_width;
        snap.video_height = video_height;
        snap.audio_samplerate = audio_samplerate;
        snap.current_chapter = current_chapter;
        snap.hq_mode = hq_mode;
        snap.audio_exclusive = audio_exclusive;
        snap.display_resample = display_resample;
        snap.audio_passthrough_active = audio_passthrough_active;

        if cold_gen != snap.cold_gen {
            let c = self.cold.lock();
            snap.cold_gen = cold_gen;
            snap.title.clone_from(&c.title);
            snap.artist.clone_from(&c.artist);
            snap.album.clone_from(&c.album);
            snap.file_path.clone_from(&c.file_path);
            snap.current_vo.clone_from(&c.current_vo);
            if !c.current_ao.is_empty() {
                snap.current_ao.clone_from(&c.current_ao);
            }
            snap.hwdec_current.clone_from(&c.hwdec_current);
            snap.audio_codec.clone_from(&c.audio_codec);
            snap.audio_format.clone_from(&c.audio_format);
            snap.pixel_format.clone_from(&c.pixel_format);
            snap.color_primaries.clone_from(&c.color_primaries);
            snap.color_gamma.clone_from(&c.color_gamma);
            snap.last_error.clone_from(&c.last_error);
            changed = true;
        }
        changed
    }

    pub fn refresh_detailed_stats(&self, snap: &mut PlaybackSnapshot) {
        let _ = self.sync_snapshot(snap);
        let (cpu, ram) = self.metrics.lock().sample();
        let h = self.handle.0;
        // SAFETY: `self.handle.0` is valid for the entire lifetime of `MpvEngine`.
        unsafe {
            snap.video_codec = self
                .lib
                .get_prop_string_cstr(h, c"video-format")
                .or_else(|| self.lib.get_prop_string_cstr(h, c"video-codec"))
                .map_or_else(SharedString::default, SharedString::from);
            snap.audio_codec = self
                .lib
                .get_prop_string_cstr(h, c"audio-codec-name")
                .map_or_else(SharedString::default, SharedString::from);
            snap.current_ao = self
                .lib
                .get_prop_string_cstr(h, c"current-ao")
                .map_or_else(|| SharedString::new_static("wasapi"), SharedString::from);
            snap.audio_channels = self
                .lib
                .get_prop_i64_cstr(h, c"audio-params/channel-count")
                .unwrap_or(0)
                .max(0) as u32;
            snap.fps = self
                .lib
                .get_prop_double_cstr(h, c"container-fps")
                .or_else(|| self.lib.get_prop_double_cstr(h, c"estimated-vf-fps"))
                .unwrap_or(0.0);
            snap.display_fps = self
                .lib
                .get_prop_double_cstr(h, c"display-fps")
                .unwrap_or(0.0);
            let vo_drops = self
                .lib
                .get_prop_i64_cstr(h, c"frame-drop-count")
                .unwrap_or(0);
            let dec_drops = self
                .lib
                .get_prop_i64_cstr(h, c"decoder-frame-drop-count")
                .unwrap_or(0);
            snap.dropped_frames = vo_drops + dec_drops;
            snap.rendered_frames = self
                .lib
                .get_prop_i64_cstr(h, c"estimated-frame-number")
                .unwrap_or_else(|| {
                    if snap.fps > 1.0 {
                        (snap.position * snap.fps).round() as i64
                    } else {
                        0
                    }
                })
                .max(snap.dropped_frames);
            snap.video_bitrate_kbps = self
                .lib
                .get_prop_double_cstr(h, c"video-bitrate")
                .or_else(|| self.lib.get_prop_double_cstr(h, c"packet-video-bitrate"))
                .unwrap_or(0.0)
                / 1000.0;
            snap.audio_bitrate_kbps = self
                .lib
                .get_prop_double_cstr(h, c"audio-bitrate")
                .or_else(|| self.lib.get_prop_double_cstr(h, c"packet-audio-bitrate"))
                .unwrap_or(0.0)
                / 1000.0;
            let combined = snap.video_bitrate_kbps + snap.audio_bitrate_kbps;
            snap.total_bitrate_kbps = if combined > 1.0 {
                combined
            } else if snap.duration > 0.5 {
                let fsize = self
                    .lib
                    .get_prop_i64_cstr(h, c"file-size")
                    .unwrap_or(0)
                    .max(0) as f64;
                (fsize * 8.0 / snap.duration) / 1000.0
            } else {
                0.0
            };
            snap.read_speed_kbs = self
                .lib
                .get_prop_double_cstr(h, c"cache-speed")
                .unwrap_or(0.0)
                / 1024.0;
            snap.cache_ahead_secs = self
                .lib
                .get_prop_double_cstr(h, c"demuxer-cache-duration")
                .unwrap_or(0.0);
            snap.av_sync = self.lib.get_prop_double_cstr(h, c"avsync").unwrap_or(0.0);
        }
        snap.cpu_percent = cpu;
        snap.ram_mb = ram;
    }

    #[must_use]
    pub fn query_tracks(&self) -> Vec<MediaTrack> {
        let ep = self.media_epoch.load(Ordering::Acquire);
        let tc = self.track_cache.lock();
        if tc.epoch == ep {
            tc.tracks.clone()
        } else {
            Vec::new()
        }
    }

    #[must_use]
    pub fn query_chapters(&self) -> Vec<ChapterItem> {
        let ep = self.media_epoch.load(Ordering::Acquire);
        let tc = self.track_cache.lock();
        if tc.epoch == ep {
            tc.chapters.clone()
        } else {
            Vec::new()
        }
    }

    pub fn select_audio_track(&self, id: i64) {
        let val = if id <= 0 { "no".into() } else { id.to_string() };
        {
            let mut tc = self.track_cache.lock();
            for tr in &mut tc.tracks {
                if tr.kind == "audio" {
                    tr.selected = id > 0 && tr.id == id;
                }
            }
        }
        // SAFETY: Valid `mpv_handle`; async string write never blocks the UI thread.
        unsafe { self.lib.set_prop_string_async(self.handle.0, c"aid", &val) };
    }

    pub fn select_sub_track(&self, id: i64) {
        let val = if id <= 0 { "no".into() } else { id.to_string() };
        {
            let mut tc = self.track_cache.lock();
            for tr in &mut tc.tracks {
                if tr.kind == "sub" {
                    tr.selected = id > 0 && tr.id == id;
                }
            }
        }
        // SAFETY: Valid `mpv_handle`; async string write never blocks the UI thread.
        unsafe { self.lib.set_prop_string_async(self.handle.0, c"sid", &val) };
    }

    /// Dynamically lifts subtitles above the floating Video OSC when chrome is visible,
    /// keeping `.ass` `MarginV` aligned to the exact same vertical baseline as `.srt` text.
    pub fn set_sub_margin_y(&self, margin_px: i64) {
        let ass_margin_ov = if margin_px >= 80 {
            "MarginV=88"
        } else if margin_px >= 16 {
            "MarginV=28"
        } else {
            "MarginV=10"
        };
        // SAFETY: Valid `mpv_handle`; zero-allocation async property writes.
        unsafe {
            self.lib
                .set_prop_i64_async(self.handle.0, c"sub-margin-y", margin_px);
            self.lib.set_prop_string_async(
                self.handle.0,
                c"sub-ass-style-overrides",
                ass_margin_ov,
            );
        }
    }

    pub fn load_file(&self, path: &str, start_secs: Option<f64>) {
        let audio_only = is_audio_path(path);
        let dispatch_guard = self.seek_dispatch_lock.lock();
        let next_epoch = self.media_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.hot.sub_active_lines.store(0, Ordering::Release);
        self.hot.sub_recent_lines.store(0, Ordering::Release);
        {
            let mut tc = self.track_cache.lock();
            tc.epoch = next_epoch;
            tc.tracks.clear();
            tc.external_sub_paths.clear();
            tc.chapters.clear();
            tc.active_sub_is_bitmap = false;
        }
        self.seek_mailbox.reset();
        self.prefetch_offset_slot.store(u64::MAX, Ordering::Release);
        self.last_prefetch_bucket.store(u64::MAX, Ordering::Relaxed);
        *self.keyframe_index.write() = Arc::new(KeyframeIndex::default());
        if !audio_only {
            let kf_slot = self.keyframe_index.clone();
            let owned_path = path.to_string();
            let _ = thread::Builder::new()
                .name("saker-kf-index".into())
                .spawn(move || {
                    enable_current_thread_eco_qos();
                    let parsed = KeyframeIndex::from_path(&owned_path);
                    if !parsed.is_empty() {
                        *kf_slot.write() = Arc::new(parsed);
                    }
                });
        }
        self.hot.is_audio_only.store(audio_only, Ordering::Release);
        self.hot.is_paused.store(false, Ordering::Release);
        self.hot.eof_reached.store(false, Ordering::Release);
        self.hot.current_chapter.store(-1, Ordering::Release);
        self.hot.sub_delay_ms.store(0, Ordering::Release);
        self.hot
            .position_bits
            .store(0.0f64.to_bits(), Ordering::Release);
        self.hot
            .duration_bits
            .store(0.0f64.to_bits(), Ordering::Release);
        *self.pending_resume_secs.lock() = None;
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
        let is_http = path.starts_with("http://") || path.starts_with("https://");
        let (fwd_bytes, back_bytes, readahead_secs) =
            query_optimal_demuxer_cache_for_path(Some(path));
        // SAFETY: Valid `mpv_handle`; `vid=no` disables GPU video rendering entirely for audio-only files!
        unsafe {
            self.lib
                .set_prop_cstr(self.handle.0, c"demuxer-max-bytes", fwd_bytes);
            self.lib
                .set_prop_cstr(self.handle.0, c"demuxer-max-back-bytes", back_bytes);
            self.lib
                .set_prop_cstr(self.handle.0, c"demuxer-readahead-secs", readahead_secs);
            self.lib.set_prop_cstr(
                self.handle.0,
                c"vid",
                if audio_only { c"no" } else { c"auto" },
            );
            self.lib.set_prop_cstr(
                self.handle.0,
                c"keep-open",
                if audio_only { c"no" } else { c"yes" },
            );
            self.lib
                .set_prop_cstr(self.handle.0, c"ytdl", if is_http { c"yes" } else { c"no" });
            // Native single-pass resume: set `hr-seek=no` + `start` BEFORE `loadfile` so `libmpv`
            // snaps straight to the nearest IDR keyframe + TrueHD/DTS major sync unit without
            // stalling 2-15s exact-decoding through a 70GB+ 4K UHD Blu-ray GOP!
            if let Some(resume_s) = start_secs.filter(|&p| p >= 5.0) {
                self.lib.set_prop_cstr(self.handle.0, c"hr-seek", c"no");
                let start_val = format!("+{resume_s:.2}");
                self.lib.set_prop_string(self.handle.0, "start", &start_val);
            } else {
                self.lib.set_prop_cstr(self.handle.0, c"start", c"none");
            }
            self.lib
                .command(self.handle.0, &["loadfile", path, "replace"]);
            self.lib
                .set_prop_double_async(self.handle.0, c"sub-delay", 0.0);
            self.lib
                .set_prop_double_async(self.handle.0, c"audio-delay", 0.0);
            self.hot.audio_delay_ms.store(0, Ordering::Relaxed);
            self.hot.aspect_mode.store(0, Ordering::Relaxed);
            self.hot.rotation_quadrant.store(0, Ordering::Relaxed);
            self.lib
                .set_prop_cstr(self.handle.0, c"video-aspect-override", c"-1");
            self.lib
                .set_prop_double_async(self.handle.0, c"panscan", 0.0);
            self.lib
                .set_prop_double_async(self.handle.0, c"video-zoom", 0.0);
            self.lib.set_prop_cstr(self.handle.0, c"video-rotate", c"0");
            self.lib.set_prop_cstr(self.handle.0, c"ab-loop-a", c"no");
            self.lib.set_prop_cstr(self.handle.0, c"ab-loop-b", c"no");
            self.lib.set_prop_flag_async(self.handle.0, c"pause", false);
        }
        drop(dispatch_guard);
        set_display_keep_awake(!audio_only);
    }

    pub fn set_force_software_decode(&self, on: bool) {
        // SAFETY: Valid `mpv_handle`; switches `hwdec` live between hardware and pure CPU software decode.
        unsafe {
            #[cfg(target_os = "windows")]
            let val = if on { c"no" } else { c"d3d11va,auto-safe" };
            #[cfg(target_os = "macos")]
            let val = if on { c"no" } else { c"videotoolbox,auto-safe" };
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            let val = if on { c"no" } else { c"auto-safe" };
            self.lib.set_prop_cstr(self.handle.0, c"hwdec", val);
        }
    }

    pub fn toggle_hq_mode(&self) -> bool {
        let next = !self.hot.hq_mode.load(Ordering::Relaxed);
        self.hot.hq_mode.store(next, Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib.set_prop_cstr(
                self.handle.0,
                c"scale",
                if next {
                    c"ewa_lanczossharp"
                } else {
                    c"spline36"
                },
            );
            self.lib
                .set_prop_cstr(self.handle.0, c"dscale", c"mitchell");
            self.lib
                .set_prop_cstr(self.handle.0, c"deband", if next { c"yes" } else { c"no" });
        }
        next
    }

    #[must_use]
    pub fn is_audio_on_null_sink(&self) -> bool {
        self.hot.current_ao_is_null.load(Ordering::Acquire)
    }

    /// Re-probes Windows WASAPI default render endpoint and reloads `libmpv` audio output.
    /// Fixes mid-playback Bluetooth / USB audio hot-plug recovery when playback began on `ao=null`
    /// (zero audio devices connected) or switched default output endpoints, and re-evaluates
    /// IEC-61937 bitstream support for the newly active device.
    pub fn reload_audio_output(&self) {
        let effective_spdif = if self.hot.hdmi_passthrough.load(Ordering::Relaxed) {
            crate::video_host::default_audio_endpoint_spdif_codecs()
        } else {
            c""
        };
        let spdif_on = !effective_spdif.is_empty();
        self.hot.spdif_active.store(spdif_on, Ordering::Release);
        let want_excl = spdif_on || self.hot.audio_exclusive.load(Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`; async commands never block the Win32/GPUI UI thread.
        unsafe {
            #[cfg(target_os = "windows")]
            self.lib.set_prop_cstr(self.handle.0, c"ao", c"wasapi,null");
            self.lib
                .set_prop_cstr(self.handle.0, c"audio-spdif", effective_spdif);
            self.lib.set_prop_cstr(
                self.handle.0,
                c"audio-exclusive",
                if want_excl { c"yes" } else { c"no" },
            );
            self.lib
                .set_prop_cstr(self.handle.0, c"audio-device", c"auto");
            self.lib.command_cstr(self.handle.0, &[c"ao-reload"]);
        }
    }

    pub fn toggle_audio_exclusive(&self) -> bool {
        let next = !self.hot.audio_exclusive.load(Ordering::Relaxed);
        self.hot.audio_exclusive.store(next, Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib.set_prop_cstr(
                self.handle.0,
                c"audio-exclusive",
                if next { c"yes" } else { c"no" },
            );
            self.lib.command_cstr(self.handle.0, &[c"ao-reload"]);
        }
        next
    }

    pub fn toggle_display_resample(&self) -> bool {
        let next = !self.hot.display_resample.load(Ordering::Relaxed);
        self.hot.display_resample.store(next, Ordering::Relaxed);
        let effective = next && should_allow_display_resample();
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib.set_prop_cstr(
                self.handle.0,
                c"video-sync",
                if effective {
                    c"display-resample"
                } else {
                    c"audio"
                },
            );
        }
        next
    }

    pub fn add_subtitle(&self, path: &str) {
        // Use `cached` so if `sub-auto=fuzzy` already registered this file, mpv selects the
        // existing track instead of inserting a duplicate subtitle entry!
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib
                .command(self.handle.0, &["sub-add", path, "cached"]);
        }
    }

    pub fn add_subtitle_auto(&self, path: &str) {
        let already_loaded = {
            let ep = self.media_epoch.load(Ordering::Acquire);
            let tc = self.track_cache.lock();
            tc.epoch == ep
                && tc.external_sub_paths.iter().any(|existing| {
                    existing.eq_ignore_ascii_case(path)
                        || (Path::new(existing).file_name() == Path::new(path).file_name()
                            && Path::new(existing).parent() == Path::new(path).parent())
                })
        };
        if already_loaded {
            return;
        }
        // SAFETY: Valid `mpv_handle`; registers external subtitle track (`auto` selects if none active).
        unsafe {
            self.lib.command(self.handle.0, &["sub-add", path, "auto"]);
        }
    }

    pub fn add_audio_track(&self, path: &str) {
        // SAFETY: Valid `mpv_handle`; loads & selects external dubbed audio file (`.mka/.ac3/.dts/.flac/...`).
        unsafe {
            self.lib
                .command(self.handle.0, &["audio-add", path, "select"]);
        }
    }

    pub fn adjust_sub_delay_ms(&self, delta_ms: i64) -> f64 {
        let next_ms =
            (self.hot.sub_delay_ms.load(Ordering::Relaxed) + delta_ms).clamp(-60_000, 60_000);
        self.hot.sub_delay_ms.store(next_ms, Ordering::Relaxed);
        let secs = (next_ms as f64) / 1000.0;
        // SAFETY: Valid `mpv_handle`; zero-allocation async property write.
        unsafe {
            self.lib
                .set_prop_double_async(self.handle.0, c"sub-delay", secs);
        }
        secs
    }

    pub fn set_hdmi_passthrough(&self, enabled: bool) {
        self.hot.hdmi_passthrough.store(enabled, Ordering::Relaxed);
        let effective_spdif = if enabled {
            crate::video_host::default_audio_endpoint_spdif_codecs()
        } else {
            c""
        };
        let spdif_on = !effective_spdif.is_empty();
        self.hot.spdif_active.store(spdif_on, Ordering::Release);
        let want_excl = spdif_on || self.hot.audio_exclusive.load(Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`; enables/disables IEC-61937 bitstream passthrough only for
        // codecs supported by the active Windows render endpoint, and reloads WASAPI output!
        unsafe {
            self.lib
                .set_prop_cstr(self.handle.0, c"audio-spdif", effective_spdif);
            self.lib.set_prop_cstr(
                self.handle.0,
                c"audio-exclusive",
                if want_excl { c"yes" } else { c"no" },
            );
            self.lib.command_cstr(self.handle.0, &[c"ao-reload"]);
        }
    }

    pub fn set_sub_scale(&self, scale: f32) {
        let clamped = f64::from(scale.clamp(0.45, 2.0));
        // SAFETY: Valid `mpv_handle`; zero-allocation async property write.
        unsafe {
            self.lib
                .set_prop_double_async(self.handle.0, c"sub-scale", clamped);
        }
    }

    pub fn set_sub_pos(&self, pos: i32) {
        let clamped = i64::from(pos.clamp(20, 135));
        // SAFETY: Valid `mpv_handle`; zero-allocation async property write (works on SRT/ASS/PGS!).
        unsafe {
            self.lib
                .set_prop_i64_async(self.handle.0, c"sub-pos", clamped);
        }
    }

    pub fn set_sub_style_preset(&self, preset: u8) {
        let spec = crate::storage::subtitle_style_spec(preset);
        let is_custom = spec.index != 0;
        self.hot
            .sub_style_custom
            .store(is_custom, Ordering::Release);
        let force_ass = is_custom || self.hot.sub_bold_on.load(Ordering::Acquire);
        // SAFETY: Valid `mpv_handle`; non-blocking async property writes never stall the GPUI thread.
        unsafe {
            self.lib.set_prop_string_async(
                self.handle.0,
                c"sub-ass-override",
                if force_ass { "force" } else { "yes" },
            );
            self.lib
                .set_prop_string_async(self.handle.0, c"sub-color", spec.mpv_color);
            self.lib.set_prop_string_async(
                self.handle.0,
                c"sub-border-color",
                spec.mpv_border_color,
            );
            self.lib
                .set_prop_double_async(self.handle.0, c"sub-border-size", spec.mpv_border_size);
            self.lib.set_prop_string_async(
                self.handle.0,
                c"sub-shadow-color",
                spec.mpv_shadow_color,
            );
            self.lib.set_prop_double_async(
                self.handle.0,
                c"sub-shadow-offset",
                spec.mpv_shadow_offset,
            );
            self.lib
                .set_prop_string_async(self.handle.0, c"sub-back-color", spec.mpv_back_color);
        }
    }

    pub fn set_sub_bold(&self, bold: bool) {
        self.hot.sub_bold_on.store(bold, Ordering::Release);
        let force_ass = bold || self.hot.sub_style_custom.load(Ordering::Acquire);
        // SAFETY: Valid `mpv_handle`; non-blocking async property write.
        unsafe {
            self.lib.set_prop_string_async(
                self.handle.0,
                c"sub-ass-override",
                if force_ass { "force" } else { "yes" },
            );
            self.lib.set_prop_string_async(
                self.handle.0,
                c"sub-bold",
                if bold { "yes" } else { "no" },
            );
        }
    }

    /// Returns `true` when the currently selected subtitle track is a bitmap/image stream
    /// (e.g. Blu-ray `hdmv_pgs_subtitle` / DVD `dvd_subtitle`). Reads from background cache.
    #[must_use]
    pub fn active_subtitle_is_bitmap(&self) -> bool {
        let ep = self.media_epoch.load(Ordering::Acquire);
        let tc = self.track_cache.lock();
        tc.epoch == ep && tc.active_sub_is_bitmap
    }

    pub fn set_secondary_subtitle_track(&self, id: i64) {
        // SAFETY: Valid `mpv_handle`; enables/disables bilingual secondary subtitle track (`secondary-sid`).
        unsafe {
            if id <= 0 {
                self.lib
                    .set_prop_string_async(self.handle.0, c"secondary-sid", "no");
            } else {
                self.lib
                    .set_prop_i64_async(self.handle.0, c"secondary-sid", id);
            }
        }
    }

    pub fn set_video_eq(&self, brightness: i32, contrast: i32, saturation: i32, gamma: i32) {
        // SAFETY: Valid `mpv_handle`; zero-allocation async GPU shader uniform updates.
        unsafe {
            self.lib.set_prop_i64_async(
                self.handle.0,
                c"brightness",
                i64::from(brightness.clamp(-50, 50)),
            );
            self.lib.set_prop_i64_async(
                self.handle.0,
                c"contrast",
                i64::from(contrast.clamp(-50, 50)),
            );
            self.lib.set_prop_i64_async(
                self.handle.0,
                c"saturation",
                i64::from(saturation.clamp(-50, 50)),
            );
            self.lib
                .set_prop_i64_async(self.handle.0, c"gamma", i64::from(gamma.clamp(-50, 50)));
        }
    }

    pub fn set_video_zoom(&self, zoom: f64) {
        let clamped = zoom.clamp(-0.5, 1.5);
        // SAFETY: Valid `mpv_handle`; zero-allocation async GPU viewport zoom.
        unsafe {
            self.lib
                .set_prop_double_async(self.handle.0, c"video-zoom", clamped);
        }
    }

    #[must_use]
    pub fn sub_delay_ms(&self) -> i64 {
        self.hot.sub_delay_ms.load(Ordering::Relaxed)
    }

    pub fn adjust_audio_delay_ms(&self, delta_ms: i64) -> f64 {
        let next_ms =
            (self.hot.audio_delay_ms.load(Ordering::Relaxed) + delta_ms).clamp(-5_000, 5_000);
        self.hot.audio_delay_ms.store(next_ms, Ordering::Relaxed);
        let secs = (next_ms as f64) / 1000.0;
        // SAFETY: Valid `mpv_handle`; zero-allocation async property write.
        unsafe {
            self.lib
                .set_prop_double_async(self.handle.0, c"audio-delay", secs);
        }
        secs
    }

    pub fn reset_audio_delay(&self) {
        self.hot.audio_delay_ms.store(0, Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`; zero-allocation async property write.
        unsafe {
            self.lib
                .set_prop_double_async(self.handle.0, c"audio-delay", 0.0);
        }
    }

    pub fn cycle_aspect_mode(&self) -> u32 {
        let next = (self.hot.aspect_mode.load(Ordering::Relaxed) + 1) % 4;
        self.hot.aspect_mode.store(next, Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`; toggles Auto / 16:9 / Fill-Crop (`panscan=1.0`) / 4:3 asynchronously.
        unsafe {
            match next {
                1 => {
                    self.lib
                        .set_prop_double_async(self.handle.0, c"panscan", 0.0);
                    self.lib
                        .set_prop_string_async(self.handle.0, c"video-aspect-override", "16:9");
                }
                2 => {
                    self.lib
                        .set_prop_string_async(self.handle.0, c"video-aspect-override", "-1");
                    self.lib
                        .set_prop_double_async(self.handle.0, c"panscan", 1.0);
                }
                3 => {
                    self.lib
                        .set_prop_double_async(self.handle.0, c"panscan", 0.0);
                    self.lib
                        .set_prop_string_async(self.handle.0, c"video-aspect-override", "4:3");
                }
                _ => {
                    self.lib
                        .set_prop_double_async(self.handle.0, c"panscan", 0.0);
                    self.lib
                        .set_prop_string_async(self.handle.0, c"video-aspect-override", "-1");
                }
            }
        }
        next
    }

    pub fn rotate_90_cw(&self) -> u32 {
        let next = (self.hot.rotation_quadrant.load(Ordering::Relaxed) + 1) % 4;
        self.hot.rotation_quadrant.store(next, Ordering::Relaxed);
        let deg = match next {
            1 => "90",
            2 => "180",
            3 => "270",
            _ => "0",
        };
        // SAFETY: Valid `mpv_handle`; async string write never blocks the UI thread.
        unsafe {
            self.lib
                .set_prop_string_async(self.handle.0, c"video-rotate", deg);
        }
        next * 90
    }

    pub fn cycle_ab_loop(&self) -> Option<(f64, Option<f64>)> {
        // SAFETY: Valid `mpv_handle`; `ab-loop` cycles Set A -> Set B -> Clear natively in mpv.
        unsafe {
            self.lib.command_cstr(self.handle.0, &[c"ab-loop"]);
            let a = self.lib.get_prop_double_cstr(self.handle.0, c"ab-loop-a");
            let b = self.lib.get_prop_double_cstr(self.handle.0, c"ab-loop-b");
            a.map(|av| (av, b))
        }
    }

    pub fn reset_sub_delay(&self) {
        self.hot.sub_delay_ms.store(0, Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`; zero-allocation async property write.
        unsafe {
            self.lib
                .set_prop_double_async(self.handle.0, c"sub-delay", 0.0);
        }
    }

    pub fn toggle_pause(&self) {
        let paused = self.hot.is_paused.load(Ordering::Relaxed);
        let at_eof = self.hot.eof_reached.load(Ordering::Relaxed)
            || (self.hot.duration() > 0.5 && self.hot.position() >= self.hot.duration() - 0.15);
        // SAFETY: Valid `mpv_handle`; if unpausing at EOF (`keep-open=yes`), seek back to 0:00 first!
        unsafe {
            if paused && at_eof {
                self.lib
                    .command_cstr(self.handle.0, &[c"seek", c"0", c"absolute+exact"]);
            }
            self.lib
                .set_prop_flag_async(self.handle.0, c"pause", !paused);
        }
    }

    pub fn seek_relative(&self, seconds: f64) {
        self.dispatch_seek_cstr(seconds, c"relative+exact");
    }

    /// Speculatively warms the `4 MiB` GOP cluster bytes for `target_secs` into Windows Standby RAM
    /// on seekbar hover (`O(log N)` lookup + 2 MiB bucket dedup, `< 120 ns` on UI thread).
    pub fn prefetch_gop_at_secs(&self, target_secs: f64) {
        if self.hot.is_audio_only.load(Ordering::Relaxed) || !target_secs.is_finite() {
            return;
        }
        let Some(offset) = self
            .keyframe_index
            .read()
            .preceding_keyframe_offset(target_secs)
        else {
            return;
        };
        let bucket = offset >> 21; // 2 MiB coalescing window
        if self.last_prefetch_bucket.swap(bucket, Ordering::Relaxed) != bucket {
            self.prefetch_offset_slot.store(offset, Ordering::Release);
            if let Some(th) = &self.prefetch_worker_handle {
                th.unpark();
            }
        }
    }

    /// Posts a non-blocking latest-wins scrub coordinate (`< 15 ns`, `0` heap alloc, `0` queue buildup).
    pub fn seek_fast(&self, seconds: f64) {
        let ep = self.media_epoch.load(Ordering::Acquire);
        self.seek_mailbox
            .post_for_epoch(ep, seconds.max(0.0), false);
        if let Some(th) = &self.seek_worker_thread_handle {
            th.unpark();
        }
        if let Some(th) = &self.prefetch_worker_handle {
            th.unpark();
        }
    }

    /// Posts a non-blocking frame-exact settle seek (guaranteed final arrival on mouse release / click).
    pub fn seek_exact(&self, seconds: f64) {
        let ep = self.media_epoch.load(Ordering::Acquire);
        self.seek_mailbox.post_for_epoch(ep, seconds.max(0.0), true);
        if let Some(th) = &self.seek_worker_thread_handle {
            th.unpark();
        }
        if let Some(th) = &self.prefetch_worker_handle {
            th.unpark();
        }
    }

    /// Zero-heap-allocation async seek dispatch using a 32-byte stack buffer (`0 B` allocated per scrub tick).
    fn dispatch_seek_cstr(&self, seconds: f64, flags: &std::ffi::CStr) {
        use std::io::Write as _;
        if !seconds.is_finite() {
            return;
        }
        let mut buf = [0_u8; 32];
        let mut cursor = std::io::Cursor::new(&mut buf[..31]);
        if write!(cursor, "{seconds:.3}").is_err() {
            return;
        }
        let written = cursor.position() as usize;
        buf[written] = 0;
        let Ok(target_cstr) = std::ffi::CStr::from_bytes_with_nul(&buf[..=written]) else {
            return;
        };
        // SAFETY: Valid `mpv_handle`; `target_cstr` lives on stack across synchronous `mpv_command_async` enqueue.
        unsafe {
            self.lib
                .command_cstr(self.handle.0, &[c"seek", target_cstr, flags]);
        }
    }

    pub fn set_volume(&self, volume: f64) {
        let clamped = volume.clamp(0.0, 150.0);
        self.hot
            .volume_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
        let was_muted = self.hot.is_muted.load(Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`; zero-alloc async write never stalls UI during drag!
        unsafe {
            if was_muted && clamped > 0.5 {
                self.hot.is_muted.store(false, Ordering::Relaxed);
                self.lib.set_prop_flag_async(self.handle.0, c"mute", false);
            }
            self.lib
                .set_prop_double_async(self.handle.0, c"volume", clamped);
        }
    }

    pub fn adjust_volume(&self, delta: f64) {
        self.set_volume(self.hot.volume() + delta);
    }

    pub fn toggle_mute(&self) {
        let muted = self.hot.is_muted.load(Ordering::Relaxed);
        // SAFETY: Valid `mpv_handle`; zero-alloc async write.
        unsafe { self.lib.set_prop_flag_async(self.handle.0, c"mute", !muted) };
    }

    pub fn set_speed(&self, speed: f64) {
        let clamped = speed.clamp(0.20, 8.0);
        // SAFETY: Valid `mpv_handle`; zero-alloc async write.
        unsafe {
            self.lib
                .set_prop_double_async(self.handle.0, c"speed", clamped);
        }
    }

    pub fn cycle_audio(&self, lang: UiLang) -> String {
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.command_cstr(self.handle.0, &[c"cycle", c"audio"]) };
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.get_prop_string_cstr(self.handle.0, c"aid") }.map_or_else(
            || lang.tr("已切换音轨", "Switched Audio Track").into(),
            |id| format!("{} #{id}", lang.tr("音轨", "Audio")),
        )
    }

    pub fn cycle_subtitle(&self, lang: UiLang) -> String {
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.command_cstr(self.handle.0, &[c"cycle", c"sub"]) };
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.get_prop_string_cstr(self.handle.0, c"sid") }.map_or_else(
            || lang.tr("已切换字幕", "Switched Subtitles").into(),
            |id| {
                if id == "no" {
                    lang.tr("字幕：关闭", "Subtitles: Off").into()
                } else {
                    format!("{} #{id}", lang.tr("字幕", "Subtitles"))
                }
            },
        )
    }

    pub fn step_frame(&self, forward: bool) {
        let cmd = if forward {
            c"frame-step"
        } else {
            c"frame-back-step"
        };
        // SAFETY: Valid `mpv_handle`.
        unsafe { self.lib.command_cstr(self.handle.0, &[cmd]) };
    }

    pub fn screenshot(&self, lang: UiLang) -> String {
        let dir = std::env::var("USERPROFILE")
            .map_or_else(|_| ".".into(), |u| format!("{u}\\Pictures\\Saker"));
        let _ = std::fs::create_dir_all(&dir);
        // SAFETY: Valid `mpv_handle`.
        unsafe {
            self.lib
                .set_prop_string(self.handle.0, "screenshot-directory", &dir);
            self.lib
                .command_cstr(self.handle.0, &[c"screenshot", c"subtitles"]);
        }
        format!("{} {dir}", lang.tr("已保存截图至", "Saved screenshot to"))
    }
}

impl Drop for MpvEngine {
    fn drop(&mut self) {
        self.seek_mailbox.reset();
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(th) = self.seek_worker_thread_handle.take() {
            th.unpark();
        }
        if let Some(th) = self.prefetch_worker_handle.take() {
            th.unpark();
        }
        // SAFETY: Wake and join worker threads before handing off `mpv_handle` teardown.
        unsafe { (self.lib.mpv_wakeup)(self.handle.0) };
        if let Some(t) = self.prefetch_thread.take() {
            let _ = t.join();
        }
        if let Some(t) = self.seek_thread.take() {
            let _ = t.join();
        }
        if let Some(t) = self.event_thread.take() {
            let _ = t.join();
        }
        // Destroy `mpv_handle` off the Win32 UI thread so `vo=gpu-next` D3D11 teardown can never
        // deadlock against `SendMessageW(video_hwnd)` on the UI message pump!
        let lib = self.lib.clone();
        let raw_handle = SendPtr(self.handle.0);
        let _ = thread::Builder::new()
            .name("saker-mpv-teardown".into())
            .spawn(move || {
                let h = raw_handle;
                // SAFETY: Exclusive ownership after `event_thread.join()` and `Drop`.
                unsafe { (lib.mpv_terminate_destroy)(h.0) };
            });
        set_display_keep_awake(false);
    }
}

/// Unified Saker `1.1a` Playback Engine Abstraction:
/// - `RustAudio`: 100% Pure-Rust `symphonia` + 6-pt Lagrange + WSOLA + native Win32 WASAPI (`0` `libmpv-2.dll`!).
/// - `RustVideo`: 100% Pure-Rust `saker-demux` (`ReadOnlyMmap`) + `saker-hwdec` Single-Device D3D11 Flip + WASAPI (`0` `libmpv-2.dll`!).
/// - `Mpv`: Legacy container / network stream / external ASS subtitle fallback (`vo=gpu-next`).
#[derive(Clone)]
pub enum MediaBackend {
    Mpv(Arc<MpvEngine>),
    RustAudio(Arc<crate::rust_audio::RustAudioEngine>),
    RustVideo(Arc<crate::rust_video::RustVideoEngine>),
}

impl MediaBackend {
    pub fn restore_choices(
        &self,
        choices: &mut crate::storage::PlaybackChoices,
        tracks: &[MediaTrack],
    ) {
        use crate::storage::PlaybackChoices;
        if let Some(label) = &choices.audio
            && let Some(id) = PlaybackChoices::resolve(tracks, "audio", label)
        {
            if !tracks
                .iter()
                .any(|t| t.kind == "audio" && t.id == id && t.selected)
            {
                self.select_audio_track(id);
            }
            choices.audio = None;
        }
        // Bind subtitle delay strictly to a confirmed subtitle track match (never apply Ep1 delay
        // to an unmatched Ep2 subtitle track!).
        if let Some(label) = &choices.subtitle {
            if let Some(id) = PlaybackChoices::resolve(tracks, "sub", label) {
                self.select_sub_track(id);
                if id > 0 && choices.delay_ms != 0 {
                    let delta = choices.delay_ms.clamp(-60_000, 60_000) - self.sub_delay_ms();
                    if delta != 0 {
                        let _ = self.adjust_sub_delay_ms(delta);
                    }
                }
                choices.subtitle = None;
                choices.delay_ms = 0;
            }
        } else if choices.delay_ms != 0 {
            let delta = choices.delay_ms.clamp(-60_000, 60_000) - self.sub_delay_ms();
            if delta != 0 {
                let _ = self.adjust_sub_delay_ms(delta);
            }
            choices.delay_ms = 0;
        }
    }

    #[inline]
    #[must_use]
    pub fn hot(&self) -> &HotPlaybackState {
        match self {
            Self::Mpv(e) => &e.hot,
            Self::RustAudio(e) => &e.hot,
            Self::RustVideo(e) => &e.hot,
        }
    }

    #[must_use]
    pub fn take_mpv_fallback_request(&self) -> Option<crate::rust_video::MpvFallbackRequest> {
        match self {
            Self::RustVideo(e) => e.take_mpv_fallback_request(),
            Self::Mpv(_) | Self::RustAudio(_) => None,
        }
    }

    pub fn load_file(&self, path: &str, start_secs: Option<f64>) {
        match self {
            Self::Mpv(e) => e.load_file(path, start_secs),
            Self::RustAudio(e) => e.load_file(path, start_secs),
            Self::RustVideo(e) => e.load_file(path, start_secs),
        }
    }

    pub fn stop_playback(&self) {
        match self {
            Self::Mpv(e) => e.stop_playback(),
            Self::RustAudio(e) => e.stop_playback(),
            Self::RustVideo(e) => e.stop_playback(),
        }
    }

    pub fn stop_for_exit(&self) {
        match self {
            Self::Mpv(e) => e.stop_for_exit(),
            Self::RustAudio(e) => e.stop_for_exit(),
            Self::RustVideo(e) => e.stop_for_exit(),
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> PlaybackSnapshot {
        let mut s = PlaybackSnapshot::default();
        let _ = self.sync_snapshot(&mut s);
        s
    }

    pub fn sync_snapshot(&self, snap: &mut PlaybackSnapshot) -> bool {
        match self {
            Self::Mpv(e) => e.sync_snapshot(snap),
            Self::RustAudio(e) => e.sync_snapshot(snap),
            Self::RustVideo(e) => e.sync_snapshot(snap),
        }
    }

    pub fn refresh_detailed_stats(&self, snap: &mut PlaybackSnapshot) {
        match self {
            Self::Mpv(e) => e.refresh_detailed_stats(snap),
            Self::RustAudio(e) => e.refresh_detailed_stats(snap),
            Self::RustVideo(e) => e.refresh_detailed_stats(snap),
        }
    }

    pub fn toggle_pause(&self) {
        match self {
            Self::Mpv(e) => e.toggle_pause(),
            Self::RustAudio(e) => e.toggle_pause(),
            Self::RustVideo(e) => e.toggle_pause(),
        }
    }

    pub fn seek_relative(&self, seconds: f64) {
        match self {
            Self::Mpv(e) => e.seek_relative(seconds),
            Self::RustAudio(e) => e.seek_relative(seconds),
            Self::RustVideo(e) => e.seek_relative(seconds),
        }
    }

    pub fn seek_fast(&self, seconds: f64) {
        match self {
            Self::Mpv(e) => e.seek_fast(seconds),
            Self::RustAudio(e) => e.seek_fast(seconds),
            Self::RustVideo(e) => e.seek_fast(seconds),
        }
    }

    pub fn seek_exact(&self, seconds: f64) {
        match self {
            Self::Mpv(e) => e.seek_exact(seconds),
            Self::RustAudio(e) => e.seek_exact(seconds),
            Self::RustVideo(e) => e.seek_exact(seconds),
        }
    }

    pub fn prefetch_gop_at_secs(&self, target_secs: f64) {
        if let Self::Mpv(e) = self {
            e.prefetch_gop_at_secs(target_secs);
        }
    }

    pub fn set_volume(&self, volume: f64) {
        match self {
            Self::Mpv(e) => e.set_volume(volume),
            Self::RustAudio(e) => e.set_volume(volume),
            Self::RustVideo(e) => e.set_volume(volume),
        }
    }

    pub fn adjust_volume(&self, delta: f64) {
        match self {
            Self::Mpv(e) => e.adjust_volume(delta),
            Self::RustAudio(e) => e.adjust_volume(delta),
            Self::RustVideo(e) => e.adjust_volume(delta),
        }
    }

    pub fn toggle_mute(&self) {
        match self {
            Self::Mpv(e) => e.toggle_mute(),
            Self::RustAudio(e) => e.toggle_mute(),
            Self::RustVideo(e) => e.toggle_mute(),
        }
    }

    pub fn set_speed(&self, speed: f64) {
        match self {
            Self::Mpv(e) => e.set_speed(speed),
            Self::RustAudio(e) => e.set_speed(speed),
            Self::RustVideo(e) => e.set_speed(speed),
        }
    }

    #[must_use]
    pub fn is_audio_on_null_sink(&self) -> bool {
        match self {
            Self::Mpv(e) => e.is_audio_on_null_sink(),
            Self::RustAudio(e) => e.is_audio_on_null_sink(),
            Self::RustVideo(e) => e.is_audio_on_null_sink(),
        }
    }

    pub fn reload_audio_output(&self) {
        match self {
            Self::Mpv(e) => e.reload_audio_output(),
            Self::RustAudio(e) => e.reload_audio_output(),
            Self::RustVideo(e) => e.reload_audio_output(),
        }
    }

    pub fn toggle_hq_mode(&self) -> bool {
        match self {
            Self::Mpv(e) => e.toggle_hq_mode(),
            Self::RustVideo(e) => e.toggle_hq_mode(),
            Self::RustAudio(_) => false,
        }
    }

    pub fn set_force_software_decode(&self, on: bool) {
        if let Self::Mpv(e) = self {
            e.set_force_software_decode(on);
        }
    }

    pub fn toggle_audio_exclusive(&self) -> bool {
        match self {
            Self::Mpv(e) => e.toggle_audio_exclusive(),
            Self::RustAudio(e) => e.toggle_audio_exclusive(),
            Self::RustVideo(e) => e.toggle_audio_exclusive(),
        }
    }

    pub fn toggle_display_resample(&self) -> bool {
        match self {
            Self::Mpv(e) => e.toggle_display_resample(),
            Self::RustVideo(e) => e.toggle_display_resample(),
            Self::RustAudio(_) => true,
        }
    }

    pub fn set_sub_margin_y(&self, margin_px: i64) {
        if let Self::Mpv(e) = self {
            e.set_sub_margin_y(margin_px);
        }
    }

    #[must_use]
    pub fn query_tracks(&self) -> Vec<MediaTrack> {
        match self {
            Self::Mpv(e) => e.query_tracks(),
            Self::RustVideo(e) => e.query_tracks(),
            Self::RustAudio(_) => Vec::new(),
        }
    }

    #[must_use]
    pub fn query_chapters(&self) -> Vec<ChapterItem> {
        match self {
            Self::Mpv(e) => e.query_chapters(),
            Self::RustVideo(e) => e.query_chapters(),
            Self::RustAudio(_) => Vec::new(),
        }
    }

    pub fn select_audio_track(&self, id: i64) {
        match self {
            Self::Mpv(e) => e.select_audio_track(id),
            Self::RustVideo(e) => e.select_audio_track(id),
            Self::RustAudio(_) => {}
        }
    }

    pub fn select_sub_track(&self, id: i64) {
        match self {
            Self::Mpv(e) => e.select_sub_track(id),
            Self::RustVideo(e) => e.select_sub_track(id),
            Self::RustAudio(_) => {}
        }
    }

    /// Loads and selects an external subtitle. Returns `true` if handled natively; `false` if
    /// the subtitle format (e.g. `.sup`/`.sub` bitmap) requires switching to `MpvEngine`.
    pub fn add_subtitle(&self, path: &str) -> bool {
        match self {
            Self::Mpv(e) => {
                e.add_subtitle(path);
                true
            }
            Self::RustVideo(e) => e.add_subtitle(path),
            Self::RustAudio(_) => false,
        }
    }

    pub fn add_subtitle_auto(&self, path: &str) -> bool {
        match self {
            Self::Mpv(e) => {
                e.add_subtitle_auto(path);
                true
            }
            Self::RustVideo(e) => e.add_subtitle_auto(path),
            Self::RustAudio(_) => false,
        }
    }

    pub fn add_audio_track(&self, path: &str) {
        if let Self::Mpv(e) = self {
            e.add_audio_track(path);
        }
    }

    #[must_use]
    pub fn adjust_sub_delay_ms(&self, delta_ms: i64) -> Option<f64> {
        match self {
            Self::Mpv(e) => Some(e.adjust_sub_delay_ms(delta_ms)),
            Self::RustVideo(e) => Some(e.adjust_sub_delay_ms(delta_ms)),
            Self::RustAudio(_) => None,
        }
    }

    pub fn reset_sub_delay(&self) -> bool {
        match self {
            Self::Mpv(e) => {
                e.reset_sub_delay();
                true
            }
            Self::RustVideo(e) => {
                e.reset_sub_delay();
                true
            }
            Self::RustAudio(_) => false,
        }
    }

    pub fn cycle_audio(&self, lang: UiLang) -> String {
        match self {
            Self::Mpv(e) => e.cycle_audio(lang),
            Self::RustVideo(e) => e.cycle_audio(lang),
            Self::RustAudio(_) => lang
                .tr("纯 Rust 无损音频直出", "Pure-Rust Hi-Fi Audio")
                .into(),
        }
    }

    pub fn cycle_subtitle(&self, lang: UiLang) -> String {
        match self {
            Self::Mpv(e) => e.cycle_subtitle(lang),
            Self::RustVideo(e) => e.cycle_subtitle(lang),
            Self::RustAudio(_) => lang.tr("字幕：关闭", "Subtitles: Off").into(),
        }
    }

    #[must_use]
    pub fn subtitle_state_gens(&self) -> (u64, u64) {
        match self {
            Self::RustVideo(e) => (e.subtitle_cue_gen(), e.subtitle_tracks_gen()),
            Self::Mpv(_) | Self::RustAudio(_) => (0, 0),
        }
    }

    #[must_use]
    pub fn active_subtitle_cues(&self) -> Vec<crate::rust_subtitle::ActiveSubtitleCue> {
        match self {
            Self::RustVideo(e) => e.active_subtitle_cues(),
            Self::Mpv(_) | Self::RustAudio(_) => Vec::new(),
        }
    }

    pub fn set_hdmi_passthrough(&self, enabled: bool) {
        if let Self::Mpv(e) = self {
            e.set_hdmi_passthrough(enabled);
        }
    }

    pub fn set_sub_scale(&self, scale: f32) {
        if let Self::Mpv(e) = self {
            e.set_sub_scale(scale);
        }
    }

    pub fn set_sub_pos(&self, pos: i32) {
        if let Self::Mpv(e) = self {
            e.set_sub_pos(pos);
        }
    }

    pub fn set_sub_style_preset(&self, preset: u8) {
        if let Self::Mpv(e) = self {
            e.set_sub_style_preset(preset);
        }
    }

    pub fn set_sub_bold(&self, bold: bool) {
        if let Self::Mpv(e) = self {
            e.set_sub_bold(bold);
        }
    }

    #[must_use]
    pub fn active_subtitle_is_bitmap(&self) -> bool {
        match self {
            Self::Mpv(e) => e.active_subtitle_is_bitmap(),
            Self::RustVideo(e) => e.active_subtitle_is_bitmap(),
            Self::RustAudio(_) => false,
        }
    }

    pub fn set_secondary_subtitle_track(&self, id: i64) {
        if let Self::Mpv(e) = self {
            e.set_secondary_subtitle_track(id);
        }
    }

    pub fn set_video_eq(&self, brightness: i32, contrast: i32, saturation: i32, gamma: i32) {
        if let Self::Mpv(e) = self {
            e.set_video_eq(brightness, contrast, saturation, gamma);
        }
    }

    pub fn set_video_zoom(&self, zoom: f64) {
        if let Self::Mpv(e) = self {
            e.set_video_zoom(zoom);
        }
    }

    #[must_use]
    pub fn sub_delay_ms(&self) -> i64 {
        match self {
            Self::Mpv(e) => e.sub_delay_ms(),
            Self::RustVideo(e) => e.hot.sub_delay_ms.load(Ordering::Acquire),
            Self::RustAudio(_) => 0,
        }
    }

    pub fn update_audio_dsp(
        &self,
        mode: crate::audio_dsp::ReplayGainMode,
        peq: crate::audio_dsp::PeqConfig,
        crossfeed: bool,
    ) {
        if let Self::RustAudio(e) = self {
            e.update_audio_dsp(mode, peq, crossfeed);
        }
    }

    #[allow(dead_code)]
    pub fn set_visualizer_enabled(&self, enabled: bool) {
        if let Self::RustAudio(e) = self {
            e.set_visualizer_enabled(enabled);
        }
    }

    #[allow(dead_code)]
    #[must_use]
    pub fn visualizer_snapshot(&self) -> ([f32; crate::audio_dsp::VIS_BANDS], f32, f32) {
        if let Self::RustAudio(e) = self {
            e.visualizer_snapshot()
        } else {
            ([0.0; crate::audio_dsp::VIS_BANDS], 0.0, 0.0)
        }
    }

    #[must_use]
    pub fn embedded_lyrics(&self) -> String {
        if let Self::RustAudio(e) = self {
            e.embedded_lyrics()
        } else {
            String::new()
        }
    }

    pub fn set_gapless_next_track(&self, next_path: Option<String>) {
        if let Self::RustAudio(e) = self {
            e.set_gapless_next_track(next_path);
        }
    }

    #[must_use]
    pub fn gapless_transition_count(&self) -> u64 {
        if let Self::RustAudio(e) = self {
            e.gapless_transition_count()
        } else {
            0
        }
    }

    #[must_use]
    pub fn adjust_audio_delay_ms(&self, delta_ms: i64) -> Option<f64> {
        match self {
            Self::Mpv(e) => Some(e.adjust_audio_delay_ms(delta_ms)),
            Self::RustVideo(e) => Some(e.adjust_audio_delay_ms(delta_ms)),
            Self::RustAudio(_) => None,
        }
    }

    pub fn reset_audio_delay(&self) -> bool {
        match self {
            Self::Mpv(e) => {
                e.reset_audio_delay();
                true
            }
            Self::RustVideo(e) => {
                e.reset_audio_delay();
                true
            }
            Self::RustAudio(_) => false,
        }
    }

    #[must_use]
    pub fn cycle_aspect_mode(&self) -> Option<u32> {
        match self {
            Self::Mpv(e) => Some(e.cycle_aspect_mode()),
            Self::RustVideo(e) => Some(e.cycle_aspect_mode()),
            Self::RustAudio(_) => None,
        }
    }

    #[must_use]
    pub fn rotate_90_cw(&self) -> Option<u32> {
        match self {
            Self::Mpv(e) => Some(e.rotate_90_cw()),
            Self::RustVideo(e) => Some(e.rotate_90_cw()),
            Self::RustAudio(_) => None,
        }
    }

    pub fn cycle_ab_loop(&self) -> Option<(f64, Option<f64>)> {
        match self {
            Self::Mpv(e) => e.cycle_ab_loop(),
            Self::RustVideo(e) => e.cycle_ab_loop(),
            Self::RustAudio(_) => None,
        }
    }

    pub fn force_repaint(&self) {
        if let Self::RustVideo(e) = self {
            e.force_repaint();
        }
    }

    pub fn step_frame(&self, forward: bool) {
        match self {
            Self::Mpv(e) => e.step_frame(forward),
            Self::RustVideo(e) => e.step_frame(forward),
            Self::RustAudio(_) => {}
        }
    }

    pub fn screenshot(&self, lang: UiLang) -> String {
        match self {
            Self::Mpv(e) => e.screenshot(lang),
            Self::RustVideo(e) => e.screenshot(lang),
            Self::RustAudio(_) => lang
                .tr("仅视频模式支持截图", "Screenshots are for video mode")
                .into(),
        }
    }
}

/// Scans sibling media files in the same folder using `DirEntry::file_type()` (`WIN32_FIND_DATAW`),
/// issuing **`0` per-file `GetFileAttributesExW` / SMB `stat` round-trips**!
#[must_use]
pub fn scan_sibling_media(current_path: &str) -> Vec<String> {
    let p = Path::new(current_path);
    let Some(dir) = p.parent() else {
        return vec![current_path.to_string()];
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![current_path.to_string()];
    };
    let target_exts = if is_audio_path(current_path) {
        AUDIO_EXTS
    } else {
        VIDEO_EXTS
    };
    let mut list: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|ft| ft.is_file()))
        .map(|e| e.path())
        .filter(|path| {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| target_exts.contains(&ext.to_ascii_lowercase().as_str()))
        })
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    list.sort_by_key(|a| a.to_ascii_lowercase());
    if list.is_empty() {
        list.push(current_path.to_string());
    }
    list
}

const AUTO_SUB_EXTS: &[&str] = &["ass", "ssa", "srt", "vtt", "sub", "sup"];
const SUB_SUBFOLDERS: &[&str] = &["Subs", "Sub", "subs", "sub", "Subtitles", "subtitles"];

#[inline]
fn is_matching_subtitle_stem(video_stem_lower: &str, candidate_stem_lower: &str) -> bool {
    if video_stem_lower.is_empty() {
        return false;
    }
    if candidate_stem_lower == video_stem_lower {
        return true;
    }
    let Some(rest) = candidate_stem_lower.strip_prefix(video_stem_lower) else {
        return false;
    };
    // Require an explicit delimiter (`E04.chs`, `E04_zh`, `E04-sc`, `E04 [SC]`) so `E04` never matches `E040`!
    rest.bytes()
        .next()
        .is_some_and(|b| matches!(b, b'.' | b'_' | b'-' | b' ' | b'[' | b'('))
}

fn subtitle_priority_rank(path_str: &str) -> u8 {
    let is_ass = Path::new(path_str)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ass") || e.eq_ignore_ascii_case("ssa"));
    let lower = path_str.to_ascii_lowercase();
    let is_zh = lower.contains("zh")
        || lower.contains("chs")
        || lower.contains("sc")
        || lower.contains("chi");
    match (is_zh, is_ass) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    }
}

/// Discovers matching external subtitle files in `<video_dir>` and `<video_dir>/Subs` (`Sub`, `Subtitles`)
/// using `DirEntry::file_type()` (`0` per-file `stat` round-trips!), sorted with `.ass`/Chinese tracks first.
#[must_use]
pub fn find_matching_external_subtitles(video_path: &str) -> Vec<String> {
    if video_path.is_empty() || video_path.contains("://") || is_audio_path(video_path) {
        return Vec::new();
    }
    let p = Path::new(video_path);
    let Some(dir) = p.parent() else {
        return Vec::new();
    };
    let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let stem_lower = stem.to_ascii_lowercase();
    if stem_lower.is_empty() {
        return Vec::new();
    }

    let mut found: Vec<String> = Vec::new();
    let mut subdirs_to_scan: Vec<std::path::PathBuf> = Vec::new();

    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let Ok(ft) = e.file_type() else {
                continue;
            };
            if ft.is_dir() {
                if let Some(dname) = e.file_name().to_str()
                    && SUB_SUBFOLDERS
                        .iter()
                        .any(|&sf| sf.eq_ignore_ascii_case(dname))
                {
                    subdirs_to_scan.push(e.path());
                }
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let ep = e.path();
            let Some(ext) = ep.extension().and_then(|x| x.to_str()) else {
                continue;
            };
            if !AUTO_SUB_EXTS.iter().any(|&se| se.eq_ignore_ascii_case(ext)) {
                continue;
            }
            let Some(c_stem) = ep.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if is_matching_subtitle_stem(&stem_lower, &c_stem.to_ascii_lowercase()) {
                found.push(ep.to_string_lossy().into_owned());
            }
        }
    }

    for subdir in subdirs_to_scan {
        if let Ok(entries) = std::fs::read_dir(&subdir) {
            for e in entries.flatten() {
                if !e.file_type().is_ok_and(|ft| ft.is_file()) {
                    continue;
                }
                let ep = e.path();
                let Some(ext) = ep.extension().and_then(|x| x.to_str()) else {
                    continue;
                };
                if !AUTO_SUB_EXTS.iter().any(|&se| se.eq_ignore_ascii_case(ext)) {
                    continue;
                }
                let Some(c_stem) = ep.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if is_matching_subtitle_stem(&stem_lower, &c_stem.to_ascii_lowercase()) {
                    found.push(ep.to_string_lossy().into_owned());
                }
            }
        }
    }

    found.sort_by(|a, b| {
        subtitle_priority_rank(a)
            .cmp(&subtitle_priority_rank(b))
            .then_with(|| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()))
    });
    found.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    found
}

/// # Safety
/// `data` must be a non-null pointer to a valid `*const c_char` delivered by `MPV_FORMAT_STRING`.
unsafe fn read_cstr_prop(data: *mut c_void) -> Option<String> {
    // SAFETY: Caller guarantees `data` points to a readable `*const c_char`.
    let str_ptr = unsafe { *data.cast::<*const c_char>() };
    if str_ptr.is_null() {
        return None;
    }
    // SAFETY: Non-null NUL-terminated C string from `libmpv`.
    Some(unsafe { CStr::from_ptr(str_ptr).to_string_lossy().into_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "windows")]
    use std::time::Instant;
    /// Serializes live NAS + WASAPI Exclusive tests so concurrent test threads never fight over
    /// the single Windows Exclusive-Mode audio endpoint.
    #[cfg(target_os = "windows")]
    static LIVE_MPV_TEST_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

    #[test]
    fn test_lock_free_seek_mailbox_latest_wins_and_exact_flag() -> Result<(), &'static str> {
        let mb = LockFreeSeekMailbox::new();
        let mut last_seq = 0_u32;
        if mb.take_if_newer(&mut last_seq).is_some() {
            return Err("empty mailbox should return None");
        }

        // Simulate 5 rapid scrub events arriving before worker wakes: only the 5th must win!
        for t in [10.0, 22.5, 48.0, 91.25, 135.5] {
            mb.post(t, false);
        }
        let Some((secs, exact)) = mb.take_if_newer(&mut last_seq) else {
            return Err("expected coalesced scrub coordinate");
        };
        if (secs - 135.5).abs() > 0.01 || exact {
            return Err("latest scrub value or exact=false mismatch");
        }
        if mb.take_if_newer(&mut last_seq).is_some() {
            return Err("mailbox should not re-emit already consumed seq");
        }

        // MouseUp exact settle must preserve exact=true
        mb.post(135.75, true);
        let Some((settle_secs, settle_exact)) = mb.take_if_newer(&mut last_seq) else {
            return Err("expected settle coordinate");
        };
        if (settle_secs - 135.75).abs() > 0.01 || !settle_exact {
            return Err("settle coordinate or exact=true mismatch");
        }

        // Verify 31-bit sequence wraparound `0x7FFF_FFFF -> 1 -> 2` never duplicates `1` or drops seeks!
        mb.seq_gen.store(0x7FFF_FFFE, Ordering::Relaxed);
        for expected in [10.0_f64, 20.0, 30.0] {
            mb.post(expected, true);
            let Some((got, _)) = mb.take_if_newer(&mut last_seq) else {
                return Err("seek dropped across 31-bit sequence wraparound!");
            };
            if (got - expected).abs() > 0.01 {
                return Err("seek coordinate mismatch across 31-bit sequence wraparound");
            }
        }
        Ok(())
    }

    #[test]
    fn test_storage_medium_aware_demuxer_cache_tiers() -> Result<(), &'static str> {
        if is_remote_or_network_media_path(r"C:\Movies\Tears_of_Steel_4K_HDR10.mkv") {
            return Err("local C: path misclassified as remote");
        }
        if is_remote_or_network_media_path(r"\\?\C:\Movies\Tears_of_Steel_4K_HDR10.mkv") {
            return Err("extended-length local C: path misclassified as remote");
        }
        // Regression test: UTF-8 multibyte filenames immediately after `\\?\C:\` or short extensions
        // must NEVER trigger a char-boundary byte-slice panic!
        if is_remote_or_network_media_path(r"\\?\C:\电影\样片.avi")
            || is_remote_or_network_media_path("电影.ts")
        {
            return Err("UTF-8 multibyte local path misclassified as remote");
        }
        let utf8_snap = PlaybackSnapshot {
            has_media: true,
            file_path: SharedString::from("电影.ts"),
            title: SharedString::from("电影"),
            ..PlaybackSnapshot::default()
        };
        let _ = utf8_snap.detect_premium_badges(Some("普通话"));
        if path_has_dsd_extension("电影.ts") || !path_has_dsd_extension("曲目.DSF") {
            return Err("UTF-8 DSD extension check failed");
        }
        if !is_remote_or_network_media_path(r"\\NAS01\Cinema\Dune2_Remux.mkv") {
            return Err("UNC SMB path should be classified as remote");
        }
        if !is_remote_or_network_media_path(r"\\?\UNC\NAS01\Cinema\Dune2_Remux.mkv") {
            return Err("extended UNC path should be classified as remote");
        }
        if !is_remote_or_network_media_path("https://stream.example.com/uhd.m3u8") {
            return Err("HTTPS stream should be classified as remote");
        }
        let (local_fwd, local_back, local_ahead) =
            query_optimal_demuxer_cache_for_path(Some(r"C:\Video\clip.mp4"));
        if local_fwd != c"48MiB" || local_back != c"24MiB" || local_ahead != c"5" {
            return Err("local SSD tier must use lean 48MiB/24MiB/5s cache");
        }
        let (remote_fwd, _, _) =
            query_optimal_demuxer_cache_for_path(Some(r"\\NAS01\Cinema\clip.mkv"));
        if remote_fwd == c"48MiB" {
            return Err("remote NAS tier must expand beyond 48MiB local cache");
        }
        Ok(())
    }

    #[test]
    fn test_fuzzy_external_subtitle_discovery_and_boundary_safety() -> Result<(), &'static str> {
        if !is_matching_subtitle_stem("e04", "e04")
            || !is_matching_subtitle_stem("e04", "e04.zh-hans")
            || !is_matching_subtitle_stem("e04", "e04_chs")
            || !is_matching_subtitle_stem("e04", "e04 [sc]")
        {
            return Err("expected valid language-suffixed subtitle stems to match");
        }
        if is_matching_subtitle_stem("e04", "e040") || is_matching_subtitle_stem("e04", "e04b") {
            return Err("E04 must NEVER falsely match E040 or E04b!");
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_post_seek_4k_nas_stutter_diag() -> Result<(), &'static str> {
        use crate::rust_video::RustVideoEngine;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP, WS_VISIBLE,
        };

        let cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let make_hwnd = || {
            // SAFETY: Creates a small offscreen popup HWND to host D3D11/mpv during live bench.
            unsafe {
                CreateWindowExW(
                    0,
                    cls.as_ptr(),
                    cls.as_ptr(),
                    WS_POPUP | WS_VISIBLE,
                    40,
                    40,
                    1280,
                    720,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            }
        };

        let user_cfg = SakerConfig {
            hq_mode: true,
            audio_exclusive: true,
            display_resample: false,
            hdmi_passthrough: true,
            ..SakerConfig::default()
        };

        // 1) Pure-Rust 4K60 HEVC + ASS on NAS (`E04.mkv`)
        let e04 = r"\\192.168.0.99\Movie\E04.mkv";
        if Path::new(e04).exists() {
            let hwnd = make_hwnd();
            let (tx, _rx) = async_channel::bounded(16);
            let eng = RustVideoEngine::new(hwnd as i64, tx, &user_cfg);
            eng.set_volume(0.0);
            eng.load_file(e04, Some(120.0));
            let t0 = std::time::Instant::now();
            let mut snap = PlaybackSnapshot::default();
            while t0.elapsed() < Duration::from_secs(4) {
                eng.refresh_detailed_stats(&mut snap);
                if snap.rendered_frames >= 10 {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            // 3 consecutive rapid drags -> mid-GOP exact settles on 4K60 HEVC + ASS!
            for &(drag_targets, settle_target) in &[
                (&[450.0_f64, 920.0, 1540.0, 1543.8][..], 1543.8_f64),
                (&[2100.0_f64, 2410.0, 2457.6][..], 2457.6_f64),
                (&[800.0_f64, 312.4][..], 312.4_f64),
            ] {
                for &s in drag_targets {
                    eng.seek_fast(s);
                    thread::sleep(Duration::from_millis(30));
                }
                let t_seek = Instant::now();
                eng.seek_exact(settle_target);
                eng.refresh_detailed_stats(&mut snap);
                let mut prev_r = snap.rendered_frames;
                let mut prev_d = snap.dropped_frames;
                let start_drops = prev_d;
                println!(
                    "=== [STRESS RustVideoEngine 4K60 HQ + ASS] E04.mkv seek -> {settle_target:.1}s ==="
                );
                for _ in 1..=12_u32 {
                    thread::sleep(Duration::from_millis(250));
                    eng.refresh_detailed_stats(&mut snap);
                    let dr = snap.rendered_frames - prev_r;
                    let dd = snap.dropped_frames - prev_d;
                    prev_r = snap.rendered_frames;
                    prev_d = snap.dropped_frames;
                    println!(
                        "  t={:4.2}s | +ren={:2} (~{:5.1}fps) | +drop={:2} | pos={:7.2}s | av={:+6.1}ms",
                        t_seek.elapsed().as_secs_f64(),
                        dr,
                        (dr as f64) * 4.0,
                        dd,
                        snap.position,
                        snap.av_sync * 1000.0
                    );
                }
                let landed = f64::from_bits(eng.hot.settled_pts.load(Ordering::Acquire));
                println!("P0 NAS exact target={settle_target} settled={landed:.3}");
                assert!((landed - settle_target).abs() <= 0.100 && snap.position > landed);
                let total_drops_after_seek = snap.dropped_frames - start_drops;
                if total_drops_after_seek > 1 {
                    eng.stop_for_exit();
                    drop(eng);
                    // SAFETY: Destroys temporary HWND.
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                    return Err("Pure-Rust 4K60 post-seek dropped > 1 frame during 3s window!");
                }
            }
            eng.stop_for_exit();
            drop(eng);
            thread::sleep(Duration::from_millis(80));
            // SAFETY: Destroys temporary HWND.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }

        // 2) Heavy 87.3 GB & 70.9 GB 4K UHD Blu-ray REMUX (HDR10 + Atmos 7.1) on NAS (`MpvEngine`)
        for &(label, path, drag_targets, settle_target) in &[
            (
                "Forrest Gump 87.3GB 4K REMUX",
                r"\\192.168.0.99\Movie\Forrest.Gump.1994.2160p.BluRay.REMUX.HEVC.DTS-HD.MA.TrueHD.7.1.Atmos-FGT\Forrest.Gump.1994.2160p.BluRay.REMUX.HEVC.DTS-HD.MA.TrueHD.7.1.Atmos-FGT.mkv",
                &[1200.0_f64, 2400.0, 3600.0, 4217.4][..],
                4217.4_f64,
            ),
            (
                "Batman v Superman 70.9GB 4K HDR",
                r"\\192.168.0.99\Movie\Batman.vs.Superman.Dawn.Of.Justice.2016.2160p 4K UltraHD BluRay Atmos7.1 HDR.mkv",
                &[1500.0_f64, 3300.0, 5124.7][..],
                5124.7_f64,
            ),
        ] {
            if !Path::new(path).exists() {
                continue;
            }
            let hwnd = make_hwnd();
            let (tx, _rx) = async_channel::bounded(16);
            if let Ok(eng) = MpvEngine::new(hwnd as i64, tx, &user_cfg) {
                eng.set_volume(0.0);
                eng.load_file(path, Some(300.0));
                let t0 = std::time::Instant::now();
                let mut snap = PlaybackSnapshot::default();
                while t0.elapsed() < Duration::from_secs(8) {
                    eng.refresh_detailed_stats(&mut snap);
                    if snap.duration > 100.0 && snap.position > 290.0 {
                        break;
                    }
                    thread::sleep(Duration::from_millis(40));
                }
                thread::sleep(Duration::from_millis(300));
                for &s in drag_targets {
                    eng.seek_fast(s);
                    thread::sleep(Duration::from_millis(50));
                }
                let t_seek = Instant::now();
                eng.seek_exact(settle_target);
                eng.refresh_detailed_stats(&mut snap);
                let mut prev_r = snap.rendered_frames;
                let mut prev_d = snap.dropped_frames;
                let start_drops = prev_d;
                println!("=== [STRESS MpvEngine HQ] {label} seek -> {settle_target:.1}s ===");
                let mut max_loop_ms = 0.0_f64;
                for _ in 1..=14_u32 {
                    let t_step = Instant::now();
                    thread::sleep(Duration::from_millis(250));
                    eng.refresh_detailed_stats(&mut snap);
                    max_loop_ms = max_loop_ms.max(t_step.elapsed().as_secs_f64() * 1000.0);
                    let dr = snap.rendered_frames - prev_r;
                    let dd = snap.dropped_frames - prev_d;
                    prev_r = snap.rendered_frames;
                    prev_d = snap.dropped_frames;
                    println!(
                        "  t={:4.2}s | +ren={:2} (~{:5.1}fps) | +drop={:2} | pos={:7.2}s | av={:+6.1}ms | cache={:4.1}s | vo={} | hw={}",
                        t_seek.elapsed().as_secs_f64(),
                        dr,
                        (dr as f64) * 4.0,
                        dd,
                        snap.position,
                        snap.av_sync * 1000.0,
                        snap.cache_ahead_secs,
                        snap.current_vo,
                        snap.hwdec_current,
                    );
                }
                let remux_drops = snap.dropped_frames - start_drops;
                // SAFETY: Valid `mpv_handle`; checks decoder drops independently from sleeping-monitor DWM VO throttle.
                let dec_drops = unsafe {
                    eng.lib
                        .get_prop_i64_cstr(eng.handle.0, c"decoder-frame-drop-count")
                        .unwrap_or(0)
                };
                eng.stop_for_exit();
                drop(eng);
                thread::sleep(Duration::from_millis(120));
                // SAFETY: Destroys temporary HWND.
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                if dec_drops > 2 {
                    return Err("4K UHD REMUX post-seek suffered > 2 decoder frame drops!");
                }
                // Only assert VO drop count when display DWM is awake (not 10Hz DPMS screen-off throttled!)
                if max_loop_ms < 270.0 && remux_drops > 2 {
                    return Err("4K UHD REMUX post-seek dropped > 2 VO frames on awake display!");
                }
            } else {
                // SAFETY: Destroys temporary HWND.
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_bitstream_passthrough_falls_back_to_wasapi_pcm_on_non_avr() -> Result<(), &'static str>
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP, WS_VISIBLE,
        };

        let _serial = LIVE_MPV_TEST_LOCK.lock();
        let spdif = crate::video_host::default_audio_endpoint_spdif_codecs();
        // Probe must always return one of the three known static capability tiers.
        if spdif != c"" && spdif != c"ac3,dts" && spdif != c"ac3,eac3,dts,dts-hd,truehd" {
            return Err("unexpected IEC-61937 spdif codec capability string");
        }

        let bvs = r"\\192.168.0.99\Movie\Batman.vs.Superman.Dawn.Of.Justice.2016.2160p 4K UltraHD BluRay Atmos7.1 HDR.mkv";
        if !std::path::Path::new(bvs).exists()
            || crate::video_host::query_default_audio_render_endpoint_id().is_none()
        {
            return Ok(());
        }

        let cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: Temporary hidden Win32 HWND for live libmpv WASAPI initialization test.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                cls.as_ptr(),
                cls.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                -3000,
                -3000,
                640,
                360,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        let cfg = SakerConfig {
            audio_exclusive: false,
            hdmi_passthrough: true,
            ..SakerConfig::default()
        };
        let (tx, _rx) = async_channel::bounded(8);
        let eng = MpvEngine::new(hwnd as usize as i64, tx, &cfg)
            .map_err(|_| "MpvEngine::new failed for TrueHD Atmos audio verification")?;
        eng.load_file(bvs, Some(0.0));

        let t0 = std::time::Instant::now();
        let mut snap = PlaybackSnapshot::default();
        while t0.elapsed() < Duration::from_secs(12) {
            thread::sleep(Duration::from_millis(120));
            eng.refresh_detailed_stats(&mut snap);
            if snap.has_media && snap.audio_samplerate > 0 && !eng.is_audio_on_null_sink() {
                break;
            }
        }
        let spdif_active = eng.hot.spdif_active.load(Ordering::Acquire);
        let sr = snap.audio_samplerate;
        eng.stop_for_exit();
        drop(eng);
        thread::sleep(Duration::from_millis(100));
        // SAFETY: Destroys temporary HWND.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }

        if spdif.is_empty() && spdif_active {
            return Err("Non-AVR endpoint must NOT activate IEC-61937 spdif passthrough!");
        }
        if sr == 0 {
            return Err("TrueHD Atmos audio stream failed to decode sample rate!");
        }
        Ok(())
    }

    #[test]
    fn test_premium_format_badge_detection() -> Result<(), &'static str> {
        // 0. Hardware-inactive guard: SDR monitor + 2.0 stereo speakers must NEVER show false badges!
        let sdr_stereo = PlaybackSnapshot {
            has_media: true,
            color_gamma: SharedString::new_static("pq"),
            video_codec: SharedString::new_static("hevc"),
            audio_codec: SharedString::new_static("truehd"),
            audio_channels: 8,
            hdr_output_active: false,
            audio_passthrough_active: false,
            audio_hw_channels: 2,
            audio_hw_samplerate: 48_000,
            file_path: SharedString::new_static(
                r"\\nas\Movies\Dune.2160p.UHD.BluRay.DV.Atmos.7.1.mkv",
            ),
            ..PlaybackSnapshot::default()
        };
        if !sdr_stereo
            .detect_premium_badges(Some("English TrueHD 7.1 Atmos"))
            .is_empty()
        {
            return Err("Must not show HDR/Atmos badges when display is SDR and audio is 2.0 PCM");
        }

        // 1. Hardware-active Dolby Vision + Dolby Atmos TrueHD 7.1 (HDR active + HDMI passthrough)
        let mut s = PlaybackSnapshot {
            hdr_output_active: true,
            audio_passthrough_active: true,
            audio_hw_channels: 8,
            ..sdr_stereo
        };
        let b1 = s.detect_premium_badges(Some("English TrueHD 7.1 Atmos"));
        if b1.len() != 2
            || b1[0].kind != FormatBadgeKind::DolbyVision
            || b1[1].kind != FormatBadgeKind::DolbyAtmos
        {
            return Err("Expected Dolby Vision + Dolby Atmos badges when hardware is active");
        }

        // 2. Hardware-active HLG HDR + 5.1/7.1 Multichannel DTS-HD MA
        s.color_gamma = SharedString::new_static("hlg");
        s.audio_codec = SharedString::new_static("dts");
        s.audio_channels = 6;
        s.audio_passthrough_active = false;
        s.audio_hw_channels = 6;
        s.file_path = SharedString::new_static(r"D:\Videos\NHK_8K_HLG_DTS-HD.mkv");
        let b2 = s.detect_premium_badges(Some("Japanese DTS-HD MA 5.1"));
        if b2.len() != 2
            || b2[0].kind != FormatBadgeKind::Hlg
            || b2[1].kind != FormatBadgeKind::DtsHdMa
        {
            return Err("Expected HLG HDR + DTS-HD MA badges when hardware is active");
        }

        // 3. Hi-Res Lossless FLAC 24-bit / 96kHz in Music Mode: only HI-RES when hardware > 48kHz or exclusive
        let m = PlaybackSnapshot {
            has_media: true,
            is_audio_only: true,
            audio_codec: SharedString::new_static("flac"),
            audio_format: SharedString::new_static("s24"),
            audio_samplerate: 96_000,
            audio_hw_channels: 2,
            audio_hw_samplerate: 96_000,
            file_path: SharedString::new_static(r"\\nas\Music\Hotel_California.flac"),
            ..PlaybackSnapshot::default()
        };
        let b3 = m.detect_premium_badges(None);
        if b3.len() != 1 || b3[0].kind != FormatBadgeKind::HiResLossless {
            return Err("Expected Hi-Res Lossless badge when hardware DAC >= 96kHz");
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_resume_from_saved_position_advances_playback_on_4k_remux() -> Result<(), &'static str> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP, WS_VISIBLE,
        };

        let _serial = LIVE_MPV_TEST_LOCK.lock();
        let bvs = r"\\192.168.0.99\Movie\Batman.vs.Superman.Dawn.Of.Justice.2016.2160p 4K UltraHD BluRay Atmos7.1 HDR.mkv";
        if !std::path::Path::new(bvs).exists() {
            return Ok(());
        }

        let cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: Temporary hidden Win32 HWND for live resume-playback regression test.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                cls.as_ptr(),
                cls.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                -3000,
                -3000,
                640,
                360,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        let cfg = SakerConfig::default();
        let (tx, _rx) = async_channel::bounded(16);
        let eng = MpvEngine::new(hwnd as usize as i64, tx, &cfg)
            .map_err(|_| "MpvEngine::new failed in resume regression test")?;

        // Reproduce the exact saved timestamp (5197.526s = 1:26:37) where resume froze!
        eng.load_file(bvs, Some(5197.526));

        let mut first_pos: Option<f64> = None;
        let mut last_pos = 0.0_f64;
        let mut snap = PlaybackSnapshot::default();
        let t0 = std::time::Instant::now();
        while t0.elapsed() < Duration::from_secs(9) {
            thread::sleep(Duration::from_millis(250));
            let _ = eng.sync_snapshot(&mut snap);
            eng.refresh_detailed_stats(&mut snap);
            if snap.has_media && snap.position >= 5000.0 && snap.audio_samplerate > 0 {
                if first_pos.is_none() {
                    first_pos = Some(snap.position);
                }
                last_pos = snap.position;
                if last_pos - first_pos.unwrap_or(last_pos) >= 1.5 {
                    break;
                }
            }
        }
        eng.stop_for_exit();
        drop(eng);
        thread::sleep(Duration::from_millis(100));
        // SAFETY: Destroys temporary HWND.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }

        let Some(p0) = first_pos else {
            return Err("Resume did not reach saved 5197s timestamp within 9s!");
        };
        if last_pos - p0 < 1.5 {
            return Err("Playback froze at saved resume timestamp instead of advancing!");
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_all_settings_toggles_during_live_4k_video_never_crash() -> Result<(), &'static str> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP, WS_VISIBLE,
        };

        let _serial = LIVE_MPV_TEST_LOCK.lock();
        let bvs = r"\\192.168.0.99\Movie\Batman.vs.Superman.Dawn.Of.Justice.2016.2160p 4K UltraHD BluRay Atmos7.1 HDR.mkv";
        if !std::path::Path::new(bvs).exists() {
            return Ok(());
        }

        let cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: Temporary hidden Win32 HWND for live 4K video settings torture test.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                cls.as_ptr(),
                cls.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                -3000,
                -3000,
                640,
                360,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        let cfg = SakerConfig::default();
        let (tx, _rx) = async_channel::bounded(32);
        let eng = MpvEngine::new(hwnd as usize as i64, tx, &cfg)
            .map_err(|_| "MpvEngine::new failed in settings torture test")?;
        eng.load_file(bvs, Some(120.0));

        let mut snap = PlaybackSnapshot::default();
        let t0 = std::time::Instant::now();
        while t0.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(200));
            let _ = eng.sync_snapshot(&mut snap);
            if snap.has_media && snap.position >= 100.0 && snap.audio_samplerate > 0 {
                break;
            }
        }
        if !snap.has_media {
            eng.stop_for_exit();
            drop(eng);
            // SAFETY: Destroys temporary HWND.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err("Video failed to start before settings torture test");
        }

        // Toggle EVERY live engine setting during active 4K HDR10 TrueHD playback!
        let _ = eng.toggle_hq_mode();
        thread::sleep(Duration::from_millis(250));
        let _ = eng.toggle_hq_mode();

        eng.set_force_software_decode(true);
        thread::sleep(Duration::from_millis(500));
        eng.set_force_software_decode(false);
        thread::sleep(Duration::from_millis(500));

        let _ = eng.toggle_display_resample();
        thread::sleep(Duration::from_millis(250));
        let _ = eng.toggle_display_resample();

        let _ = eng.toggle_audio_exclusive();
        thread::sleep(Duration::from_millis(350));
        let _ = eng.toggle_audio_exclusive();

        eng.set_hdmi_passthrough(true);
        thread::sleep(Duration::from_millis(350));
        eng.set_hdmi_passthrough(false);

        eng.set_video_eq(10, 5, -5, 5);
        thread::sleep(Duration::from_millis(200));
        eng.set_video_eq(0, 0, 0, 0);

        // Verify engine is STILL alive and advancing playback cleanly after all toggles!
        // Allow up to 4s for WASAPI `ao-reload` + D3D11VA re-lock (e.g. Bluetooth A2DP endpoints).
        let _ = eng.sync_snapshot(&mut snap);
        let pos_after = snap.position;
        let mut pos_later = pos_after;
        let t_settle = std::time::Instant::now();
        while t_settle.elapsed() < Duration::from_secs(4) {
            thread::sleep(Duration::from_millis(250));
            let _ = eng.sync_snapshot(&mut snap);
            pos_later = snap.position;
            if snap.has_media && pos_later > pos_after + 0.3 {
                break;
            }
        }

        eng.stop_for_exit();
        drop(eng);
        thread::sleep(Duration::from_millis(100));
        // SAFETY: Destroys temporary HWND.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }

        if !snap.has_media || pos_later <= pos_after + 0.3 {
            return Err("Live 4K playback stalled or died after toggling settings!");
        }
        Ok(())
    }

    #[test]
    fn test_auto_letterbox_subtitle_fits_two_lines_in_black_bar() -> Result<(), &'static str> {
        // 1. 2.39:1 cropped widescreen (3840x1600) on 16:9 (1920x1080) -> real geometric bottom bar ~13.3%
        let (scale_wide, pos_wide, margin_wide) =
            compute_auto_letterbox_subtitle(1920.0, 1080.0, 3840, 1600, false);
        if !(0.60..=0.76).contains(&scale_wide) || pos_wide != 100 || margin_wide != 8 {
            return Err(
                "2.39:1 widescreen text auto subtitle scale should fit 2 lines inside black bar",
            );
        }
        // 2. 2.39:1 cropped widescreen PGS on 16:9 -> shifts cleanly into the real geometric black bar
        let (scale_pgs_wide, pos_pgs_wide, margin_pgs_wide) =
            compute_auto_letterbox_subtitle(1920.0, 1080.0, 3840, 1600, true);
        if !(0.58..=0.72).contains(&scale_pgs_wide)
            || !(110..=118).contains(&pos_pgs_wide)
            || margin_pgs_wide != 8
        {
            return Err(
                "2.39:1 widescreen PGS bitmap subtitle should shift cleanly into the real black bar",
            );
        }
        // 3. Full-frame 16:9 video (3840x2160) on 16:9 viewport -> NO fake letterbox shift!
        let (scale_full, pos_full, margin_full) =
            compute_auto_letterbox_subtitle(1920.0, 1080.0, 3840, 2160, true);
        if pos_full != 100 || scale_full < 0.75 || margin_full < 12 {
            return Err(
                "Full-frame 16:9 PGS subtitle must stay safely inside the picture (pos=100)",
            );
        }
        // 4. 2.40:1 video on 21:9 ultrawide (3440x1440) -> NO fake letterbox shift!
        let (_scale_uw, pos_uw, _) =
            compute_auto_letterbox_subtitle(3440.0, 1440.0, 3840, 1600, true);
        if pos_uw != 100 {
            return Err("2.40:1 video on 21:9 ultrawide has no letterbox and must keep pos=100");
        }
        if !is_bitmap_subtitle_codec("hdmv_pgs_subtitle")
            || is_bitmap_subtitle_codec("subrip")
            || is_bitmap_subtitle_codec("ass")
        {
            return Err("is_bitmap_subtitle_codec classification mismatch");
        }
        Ok(())
    }
}
