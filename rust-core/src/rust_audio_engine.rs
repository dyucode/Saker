//! Pure-Rust Apple Silicon NEON Hi-Fi Audio Engine for macOS (`libsaker_core.a`).
//!
//! Decodes FLAC / ALAC / WAV / AIFF / MP3 / M4A / AAC / OGG Vorbis (`symphonia`) and native
//! DSD64/128/256 (`.dsf`/`.dff` via `rust_dsd`), processes through Saker's ARM64 NEON
//! 32-tap Kaiser-Sinc resampler, 64-bit 10-band PEQ, Bauer Crossfeed, `ReplayGain` 2.0,
//! and soft peak limiter (`audio_dsp`), with true 0-instruction Bit-Exact 1:1 passthrough
//! when DSP/ReplayGain are bypassed at unity volume and matched sample rate.

use crate::audio_dsp::{
    BauerCrossfeed, BiquadPeq10, KaiserSincResampler, PEQ_BANDS, PeqBand, PeqConfig, PeqFilterType,
    ReplayGainMode, ReplayGainTags, SharedAudioVisualizer, VIS_BANDS, parse_autoeq_txt,
    soft_limit_sample,
};
#[cfg(target_os = "macos")]
use crate::coreaudio_macos::{
    CoreAudioSink, default_output_device_id, is_output_device_alive, restore_baseline_rates,
};
use crate::lyrics::SyncedLyrics;
use crate::rust_dsd::{DopV11Packer, DsdStreamDecoder};
use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, Decoder, DecoderOptions};
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::{MetadataOptions, StandardTagKey, Tag};
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

#[derive(Clone, Debug, Default)]
pub struct AudioTrackMetadata {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub bits_per_sample: u32,
}

#[derive(Clone, Debug, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct AudioSnapshot {
    pub active: bool,
    pub paused: bool,
    pub eof: bool,
    pub position: f64,
    pub duration: f64,
    pub sample_rate: u32,
    pub device_rate: u32,
    pub channels: u32,
    pub bits_per_sample: u32,
    pub underruns: u64,
    pub exclusive_active: bool,
    pub bit_exact: bool,
    pub backend_auhal: bool,
    pub track_generation: u64,
    pub codec: String,
    pub current_path: String,
    pub track_title: String,
    pub track_artist: String,
    pub track_album: String,
    pub lyric_line: String,
    pub lyric_translation: String,
}

enum EngineCmd {
    Load { path: String, start_secs: f64 },
    QueueNext(String),
    ClearNext,
    Stop,
    Seek(f64),
    ReopenSink,
    Shutdown,
}

enum ActiveDecoder {
    Symphonia {
        format: Box<dyn FormatReader>,
        decoder: Box<dyn Decoder>,
        track_id: u32,
        channels: u32,
        pcm_buf: Option<SampleBuffer<f32>>,
    },
    Dsd(DsdStreamDecoder),
}

struct SharedState {
    paused: AtomicBool,
    muted: AtomicBool,
    exclusive: AtomicBool,
    replaygain_mode: AtomicU8,
    volume_bits: AtomicU32,
    speed_bits: AtomicU32,
    crossfeed: AtomicBool,
    dsp_gen: AtomicU64,
    visualizer: SharedAudioVisualizer,
    peq_config: Mutex<PeqConfig>,
    cmds: Mutex<VecDeque<EngineCmd>>,
    cmd_cvar: Condvar,
    snapshot: Mutex<AudioSnapshot>,
    lyrics: Mutex<SyncedLyrics>,
}

pub struct RustAudioEngine {
    shared: Arc<SharedState>,
    worker: Option<JoinHandle<()>>,
}

impl RustAudioEngine {
    #[must_use]
    pub fn new() -> Self {
        let shared = Arc::new(SharedState {
            paused: AtomicBool::new(true),
            muted: AtomicBool::new(false),
            exclusive: AtomicBool::new(false),
            replaygain_mode: AtomicU8::new(0),
            volume_bits: AtomicU32::new(100.0_f32.to_bits()),
            speed_bits: AtomicU32::new(1.0_f32.to_bits()),
            crossfeed: AtomicBool::new(false),
            dsp_gen: AtomicU64::new(1),
            visualizer: SharedAudioVisualizer::new(false),
            peq_config: Mutex::new(PeqConfig::flat()),
            cmds: Mutex::new(VecDeque::new()),
            cmd_cvar: Condvar::new(),
            snapshot: Mutex::new(AudioSnapshot::default()),
            lyrics: Mutex::new(SyncedLyrics::default()),
        });
        let worker_shared = shared.clone();
        let worker = thread::Builder::new()
            .name("saker-rust-hifi".into())
            .spawn(move || run_audio_worker(&worker_shared))
            .ok();
        Self { shared, worker }
    }

    #[must_use]
    pub fn supports_path(path: &str) -> bool {
        if path.contains("://") {
            return false;
        }
        let ext = Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .map_or_default(str::to_ascii_lowercase);
        matches!(
            ext.as_str(),
            "flac"
                | "alac"
                | "wav"
                | "aiff"
                | "aif"
                | "mp3"
                | "m4a"
                | "aac"
                | "ogg"
                | "dsf"
                | "dff"
        )
    }

    pub fn load(&self, path: String, start_secs: f64) {
        self.shared.paused.store(false, Ordering::Release);
        let mut q = self.shared.cmds.lock();
        // Coalesce stale Load / ReopenSink / Seek commands so loading a new track never wastes
        // a 300ms CoreAudio PLL cycle reopening the previous track's sink first.
        q.retain(|cmd| matches!(cmd, EngineCmd::Shutdown));
        q.push_back(EngineCmd::Load { path, start_secs });
        drop(q);
        self.shared.cmd_cvar.notify_one();
    }

    /// Pre-queues the next track for true 0ms gapless handoff when the current track reaches EOF.
    pub fn queue_next(&self, path: String) {
        let mut q = self.shared.cmds.lock();
        q.retain(|cmd| !matches!(cmd, EngineCmd::QueueNext(_) | EngineCmd::ClearNext));
        q.push_back(EngineCmd::QueueNext(path));
        drop(q);
        self.shared.cmd_cvar.notify_one();
    }

    pub fn clear_next(&self) {
        let mut q = self.shared.cmds.lock();
        q.retain(|cmd| !matches!(cmd, EngineCmd::QueueNext(_) | EngineCmd::ClearNext));
        q.push_back(EngineCmd::ClearNext);
        drop(q);
        self.shared.cmd_cvar.notify_one();
    }

    pub fn stop(&self) {
        self.shared.paused.store(true, Ordering::Release);
        self.shared.cmds.lock().push_back(EngineCmd::Stop);
        self.shared.cmd_cvar.notify_one();
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Release);
        self.shared.snapshot.lock().paused = paused;
        self.shared.cmd_cvar.notify_one();
    }

    pub fn seek(&self, secs: f64) {
        self.shared
            .cmds
            .lock()
            .push_back(EngineCmd::Seek(secs.max(0.0)));
        self.shared.cmd_cvar.notify_one();
    }

    pub fn set_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 150.0);
        self.shared
            .volume_bits
            .store(clamped.to_bits(), Ordering::Release);
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Release);
    }

    pub fn set_speed(&self, speed: f32) {
        let clamped = speed.clamp(0.25, 4.0);
        self.shared
            .speed_bits
            .store(clamped.to_bits(), Ordering::Release);
    }

    pub fn set_peq_preset(&self, preset_id: u8) {
        *self.shared.peq_config.lock() = build_peq_preset(preset_id);
        self.shared.dsp_gen.fetch_add(1, Ordering::AcqRel);
    }

    pub fn set_peq_band(&self, band_idx: usize, gain_db: f32) {
        if band_idx >= PEQ_BANDS || !gain_db.is_finite() {
            return;
        }
        let mut cfg = self.shared.peq_config.lock();
        cfg.bands[band_idx].gain_db = gain_db.clamp(-12.0, 12.0);
        let max_boost = cfg
            .bands
            .iter()
            .map(|b| b.gain_db.max(0.0))
            .fold(0.0_f32, f32::max);
        let any_nonzero = cfg.bands.iter().any(|b| b.gain_db.abs() > 0.05);
        cfg.enabled = any_nonzero;
        cfg.preamp_db = if max_boost > 0.5 { -max_boost } else { 0.0 };
        cfg.preset_name = if any_nonzero {
            "Custom 10-Band".to_string()
        } else {
            String::new()
        };
        drop(cfg);
        self.shared.dsp_gen.fetch_add(1, Ordering::AcqRel);
    }

    pub fn load_autoeq_file(&self, path: &str) -> Result<String, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("Failed to read AutoEQ file: {e}"))?;
        let name = Path::new(path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("AutoEQ")
            .to_string();
        let cfg = parse_autoeq_txt(&text, &name)?;
        let preset_name = cfg.preset_name.clone();
        *self.shared.peq_config.lock() = cfg;
        self.shared.dsp_gen.fetch_add(1, Ordering::AcqRel);
        Ok(preset_name)
    }

    #[must_use]
    pub fn peq_config(&self) -> PeqConfig {
        self.shared.peq_config.lock().clone()
    }

    pub fn set_crossfeed(&self, enabled: bool) {
        self.shared.crossfeed.store(enabled, Ordering::Release);
        self.shared.dsp_gen.fetch_add(1, Ordering::AcqRel);
    }

    pub fn set_exclusive(&self, enabled: bool) {
        let prev = self.shared.exclusive.swap(enabled, Ordering::AcqRel);
        if prev != enabled {
            self.shared.cmds.lock().push_back(EngineCmd::ReopenSink);
            self.shared.cmd_cvar.notify_one();
        }
    }

    /// Sets `ReplayGain` mode (`0 = Off (Bit-Exact eligible)`, `1 = Track`, `2 = Album`).
    pub fn set_replaygain_mode(&self, mode: u8) {
        self.shared
            .replaygain_mode
            .store(mode.min(2), Ordering::Release);
    }

    #[must_use]
    pub fn replaygain_mode(&self) -> u8 {
        self.shared.replaygain_mode.load(Ordering::Acquire)
    }

    pub fn set_visualizer_enabled(&self, enabled: bool) {
        self.shared.visualizer.set_enabled(enabled);
    }

    #[must_use]
    pub fn visualizer_snapshot(&self) -> ([f32; VIS_BANDS], f32, f32) {
        self.shared.visualizer.snapshot()
    }

    #[must_use]
    pub fn lyrics_count(&self) -> usize {
        self.shared.lyrics.lock().lines.len()
    }

    #[must_use]
    pub fn lyric_line(&self, index: usize) -> Option<(f64, String, String)> {
        let lyr = self.shared.lyrics.lock();
        let line = lyr.lines.get(index)?;
        Some((
            line.time_secs,
            line.text.clone(),
            line.translation.clone().unwrap_or_default(),
        ))
    }

    #[must_use]
    pub fn snapshot(&self) -> AudioSnapshot {
        let mut snap = self.shared.snapshot.lock().clone();
        if snap.active {
            let lyr = self.shared.lyrics.lock();
            if let Some(idx) = lyr.active_index(snap.position)
                && let Some(line) = lyr.lines.get(idx)
            {
                snap.lyric_line.clone_from(&line.text);
                snap.lyric_translation = line.translation.clone().unwrap_or_default();
            }
        }
        snap
    }
}

impl Default for RustAudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for RustAudioEngine {
    fn drop(&mut self) {
        self.shared.cmds.lock().push_back(EngineCmd::Shutdown);
        self.shared.cmd_cvar.notify_one();
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

#[must_use]
pub fn build_peq_preset(preset_id: u8) -> PeqConfig {
    match preset_id {
        1 => PeqConfig::harman_reference(),
        2 => {
            let mut cfg = PeqConfig::flat();
            cfg.enabled = true;
            cfg.preamp_db = -4.0;
            cfg.preset_name = "Warm Bass".into();
            cfg.bands = [
                PeqBand {
                    freq_hz: 32.0,
                    gain_db: 4.5,
                    q: 0.71,
                    filter_type: PeqFilterType::LowShelf,
                },
                PeqBand {
                    freq_hz: 64.0,
                    gain_db: 3.5,
                    q: 1.2,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 125.0,
                    gain_db: 1.5,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 250.0,
                    gain_db: 0.0,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 500.0,
                    gain_db: 0.0,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 1000.0,
                    gain_db: 0.0,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 2000.0,
                    gain_db: 0.5,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 4000.0,
                    gain_db: 0.5,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 8000.0,
                    gain_db: 0.0,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 16000.0,
                    gain_db: 0.0,
                    q: 0.71,
                    filter_type: PeqFilterType::HighShelf,
                },
            ];
            cfg
        }
        3 => {
            let mut cfg = PeqConfig::flat();
            cfg.enabled = true;
            cfg.preamp_db = -2.5;
            cfg.preset_name = "Vocal Clarity".into();
            cfg.bands = [
                PeqBand {
                    freq_hz: 32.0,
                    gain_db: -1.0,
                    q: 0.71,
                    filter_type: PeqFilterType::LowShelf,
                },
                PeqBand {
                    freq_hz: 64.0,
                    gain_db: -0.5,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 125.0,
                    gain_db: -1.0,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 250.0,
                    gain_db: -1.0,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 500.0,
                    gain_db: 0.5,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 1000.0,
                    gain_db: 1.5,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 2000.0,
                    gain_db: 2.5,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 4000.0,
                    gain_db: 2.0,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 8000.0,
                    gain_db: 1.0,
                    q: 1.41,
                    filter_type: PeqFilterType::Peaking,
                },
                PeqBand {
                    freq_hz: 16000.0,
                    gain_db: 0.5,
                    q: 0.71,
                    filter_type: PeqFilterType::HighShelf,
                },
            ];
            cfg
        }
        _ => PeqConfig::flat(),
    }
}

type OpenedAudioStream = (
    ActiveDecoder,
    f64,
    u32,
    u32,
    String,
    ReplayGainTags,
    String,
    AudioTrackMetadata,
);

fn is_embedded_lyrics_key(key: &str) -> bool {
    let up = key.trim().to_ascii_uppercase();
    up == "LYRICS"
        || up == "UNSYNCEDLYRICS"
        || up == "USLT"
        || up == "\u{A9}LYR"
        || up.starts_with("LYRICS:")
        || up.starts_with("USLT:")
}

fn ingest_metadata_tag(
    tag: &Tag,
    meta: &mut AudioTrackMetadata,
    album_artist_fallback: &mut String,
) {
    let val = tag.value.to_string();
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return;
    }
    match tag.std_key {
        Some(StandardTagKey::TrackTitle) if meta.title.is_empty() => {
            meta.title = trimmed.to_string();
            return;
        }
        Some(StandardTagKey::Artist) if meta.artist.is_empty() => {
            meta.artist = trimmed.to_string();
            return;
        }
        Some(StandardTagKey::AlbumArtist) if album_artist_fallback.is_empty() => {
            *album_artist_fallback = trimmed.to_string();
            return;
        }
        Some(StandardTagKey::Album) if meta.album.is_empty() => {
            meta.album = trimmed.to_string();
            return;
        }
        _ => {}
    }
    let up = tag.key.trim().to_ascii_uppercase();
    match up.as_str() {
        "TITLE" | "TIT2" | "\u{A9}NAM" if meta.title.is_empty() => {
            meta.title = trimmed.to_string();
        }
        "ARTIST" | "TPE1" | "\u{A9}ART" | "PERFORMER" if meta.artist.is_empty() => {
            meta.artist = trimmed.to_string();
        }
        "ALBUMARTIST" | "ALBUM ARTIST" | "TPE2" | "AART" if album_artist_fallback.is_empty() => {
            *album_artist_fallback = trimmed.to_string();
        }
        "ALBUM" | "TALB" | "\u{A9}ALB" if meta.album.is_empty() => {
            meta.album = trimmed.to_string();
        }
        _ => {}
    }
}

fn open_decoder(path: &str) -> Result<OpenedAudioStream, String> {
    if DsdStreamDecoder::is_dsd_path(path) {
        let dec = DsdStreamDecoder::open(path)?;
        let dur = dec.header.duration_secs;
        let sr = dec.header.pcm_sample_rate;
        let ch = dec.header.channels;
        let label = dec.header.label.to_string();
        return Ok((
            ActiveDecoder::Dsd(dec),
            dur,
            sr,
            ch,
            label,
            ReplayGainTags::default(),
            String::new(),
            AudioTrackMetadata {
                bits_per_sample: 1,
                ..AudioTrackMetadata::default()
            },
        ));
    }

    let file = File::open(path).map_err(|e| format!("Failed to open audio file: {e}"))?;
    // 512 KiB power-of-2 sequential buffer cuts SMB/NAS read round-trips by 8x vs 64 KiB default.
    let mss_opts = MediaSourceStreamOptions {
        buffer_len: 512 * 1024,
    };
    let mss = MediaSourceStream::new(Box::new(file), mss_opts);
    let mut hint = Hint::new();
    if let Some(ext) = Path::new(path).extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }

    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Symphonia probe failed: {e}"))?;

    let mut rg = ReplayGainTags::default();
    let mut embedded_lyrics = String::new();
    let mut track_meta = AudioTrackMetadata::default();
    let mut album_artist_fallback = String::new();
    if let Some(meta) = probed.metadata.get()
        && let Some(rev) = meta.current()
    {
        for tag in rev.tags() {
            let val = tag.value.to_string();
            rg.ingest_tag(&tag.key, &val);
            ingest_metadata_tag(tag, &mut track_meta, &mut album_artist_fallback);
            if embedded_lyrics.is_empty()
                && is_embedded_lyrics_key(&tag.key)
                && !val.trim().is_empty()
            {
                embedded_lyrics = val;
            }
        }
    }
    if let Some(rev) = probed.format.metadata().current() {
        for tag in rev.tags() {
            let val = tag.value.to_string();
            rg.ingest_tag(&tag.key, &val);
            ingest_metadata_tag(tag, &mut track_meta, &mut album_artist_fallback);
            if embedded_lyrics.is_empty()
                && is_embedded_lyrics_key(&tag.key)
                && !val.trim().is_empty()
            {
                embedded_lyrics = val;
            }
        }
    }
    if track_meta.artist.is_empty() && !album_artist_fallback.is_empty() {
        track_meta.artist = album_artist_fallback;
    }

    let track = probed
        .format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| "No supported audio track found".to_string())?;

    let track_id = track.id;
    let params = track.codec_params.clone();
    let sample_rate = params.sample_rate.unwrap_or(48_000);
    let channels = params.channels.map_or(2, |c| c.count() as u32);
    track_meta.bits_per_sample = params.bits_per_sample.unwrap_or(0);
    let duration = params
        .n_frames
        .map_or(0.0, |n| (n as f64) / f64::from(sample_rate.max(1)));
    let codec_name = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map_or_else(|| "PCM".to_string(), str::to_ascii_uppercase);

    let decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .map_err(|e| format!("Symphonia decoder init failed: {e}"))?;

    Ok((
        ActiveDecoder::Symphonia {
            format: probed.format,
            decoder,
            track_id,
            channels,
            pcm_buf: None,
        },
        duration,
        sample_rate,
        channels,
        codec_name,
        rg,
        embedded_lyrics,
        track_meta,
    ))
}

fn decode_next_chunk(
    dec: &mut ActiveDecoder,
    out: &mut VecDeque<[f32; 2]>,
    dsd_scratch: &mut Vec<[f32; 2]>,
) -> bool {
    const INV_SQRT2: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match dec {
        ActiveDecoder::Dsd(dsd) => {
            dsd_scratch.clear();
            let (n, _) = dsd.decode_pcm_chunk(dsd_scratch, 512);
            out.extend(dsd_scratch.iter().copied());
            n > 0
        }
        ActiveDecoder::Symphonia {
            format,
            decoder,
            track_id,
            channels,
            pcm_buf,
            ..
        } => loop {
            let Ok(packet) = format.next_packet() else {
                return false;
            };
            if packet.track_id() != *track_id {
                continue;
            }
            let Ok(decoded) = decoder.decode(&packet) else {
                continue;
            };
            let spec = *decoded.spec();
            let frames = decoded.frames();
            let ch = spec.channels.count().max((*channels as usize).max(1));
            let buf = pcm_buf
                .get_or_insert_with(|| SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
            if buf.capacity() < frames * ch {
                *buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            }
            buf.copy_interleaved_ref(decoded);
            let samples = buf.samples();
            // ITU-R BS.775 stereo downmix for multichannel PCM (3.0 / 5.1 / 7.1)
            for i in 0..frames {
                let base = i * ch;
                let s = |idx: usize| samples.get(base + idx).copied().unwrap_or(0.0);
                let frame = match ch {
                    1 => {
                        let m = s(0);
                        [m, m]
                    }
                    2 => [s(0), s(1)],
                    3 => {
                        let c = s(2) * INV_SQRT2;
                        [(s(0) + c) * 0.5858, (s(1) + c) * 0.5858]
                    }
                    4 => [
                        (s(0) + s(2) * INV_SQRT2) * 0.5858,
                        (s(1) + s(3) * INV_SQRT2) * 0.5858,
                    ],
                    5 => {
                        // FL, FR, FC, SL, SR
                        let c = s(2) * INV_SQRT2;
                        let norm = 1.0 / (1.0 + INV_SQRT2 + INV_SQRT2);
                        [
                            (s(0) + c + s(3) * INV_SQRT2) * norm,
                            (s(1) + c + s(4) * INV_SQRT2) * norm,
                        ]
                    }
                    6 => {
                        // 5.1: FL, FR, FC, LFE, SL, SR
                        let c = s(2) * INV_SQRT2;
                        let norm = 1.0 / (1.0 + INV_SQRT2 + INV_SQRT2);
                        [
                            (s(0) + c + s(4) * INV_SQRT2) * norm,
                            (s(1) + c + s(5) * INV_SQRT2) * norm,
                        ]
                    }
                    _ => {
                        // 7.1+: FL, FR, FC, LFE, BL, BR, SL, SR
                        let c = s(2) * INV_SQRT2;
                        let norm = 1.0 / (1.0 + INV_SQRT2 + INV_SQRT2 + 0.5);
                        [
                            (s(0) + c + s(4) * 0.5 + s(6) * INV_SQRT2) * norm,
                            (s(1) + c + s(5) * 0.5 + s(7) * INV_SQRT2) * norm,
                        ]
                    }
                };
                out.push_back(frame);
            }
            if frames > 0 {
                return true;
            }
        },
    }
}

#[cfg(target_os = "macos")]
struct SessionBaselineGuard(Vec<(u32, f64)>);

#[cfg(target_os = "macos")]
impl Drop for SessionBaselineGuard {
    fn drop(&mut self) {
        restore_baseline_rates(&mut self.0);
    }
}

fn replaygain_mode_from_u8(raw: u8) -> ReplayGainMode {
    match raw {
        1 => ReplayGainMode::Track,
        2 => ReplayGainMode::Album,
        _ => ReplayGainMode::Off,
    }
}

fn run_audio_worker(shared: &Arc<SharedState>) {
    let mut active_dec: Option<ActiveDecoder> = None;
    let mut queued_next_path: Option<String> = None;
    let mut preopened_next: Option<(String, OpenedAudioStream)> = None;
    let mut track_generation = 0_u64;
    let mut src_queue: VecDeque<[f32; 2]> = VecDeque::with_capacity(4096);
    let mut resampler = KaiserSincResampler::new();
    let mut peq = BiquadPeq10::new();
    let mut crossfeed = BauerCrossfeed::new();
    let mut last_dsp_gen = 0_u64;
    let mut source_rate = 48_000_u32;
    let mut source_channels = 2_u32;
    let mut device_rate = 48_000_u32;
    let mut exclusive_active = false;
    let mut active_rg = ReplayGainTags::default();
    let mut pos_secs = 0.0_f64;
    let mut dur_secs = 0.0_f64;
    let mut out_batch: Vec<[f32; 2]> = Vec::with_capacity(2048);
    let mut dsd_scratch: Vec<[f32; 2]> = Vec::with_capacity(512);
    #[cfg(target_os = "macos")]
    let mut dop_packer = DopV11Packer::new();
    #[cfg(target_os = "macos")]
    let mut dop_batch: Vec<[i32; 2]> = Vec::with_capacity(4096);
    #[cfg(target_os = "macos")]
    let mut dop_active = false;

    #[cfg(target_os = "macos")]
    let mut sink: Option<CoreAudioSink> = None;
    #[cfg(target_os = "macos")]
    let mut hal_baselines = SessionBaselineGuard(Vec::new());
    #[cfg(target_os = "macos")]
    let mut last_open = std::time::Instant::now();
    #[cfg(target_os = "macos")]
    let mut last_dev_check = std::time::Instant::now();

    loop {
        // Drain pending commands
        while let Some(cmd) = shared.cmds.lock().pop_front() {
            match cmd {
                EngineCmd::Shutdown => {
                    #[cfg(target_os = "macos")]
                    {
                        drop(sink.take());
                        restore_baseline_rates(&mut hal_baselines.0);
                    }
                    return;
                }
                EngineCmd::QueueNext(path) => {
                    if queued_next_path.as_deref() != Some(path.as_str()) {
                        queued_next_path = Some(path);
                        preopened_next = None;
                    }
                }
                EngineCmd::ClearNext => {
                    queued_next_path = None;
                    preopened_next = None;
                }
                EngineCmd::Stop => {
                    active_dec = None;
                    queued_next_path = None;
                    preopened_next = None;
                    #[cfg(target_os = "macos")]
                    {
                        dop_active = false;
                        drop(sink.take());
                        restore_baseline_rates(&mut hal_baselines.0);
                    }
                    exclusive_active = false;
                    active_rg = ReplayGainTags::default();
                    src_queue.clear();
                    resampler.reset();
                    *shared.lyrics.lock() = SyncedLyrics::default();
                    *shared.snapshot.lock() = AudioSnapshot::default();
                }
                EngineCmd::ReopenSink => {
                    if active_dec.is_some() {
                        let want_excl = shared.exclusive.load(Ordering::Acquire);
                        let is_auhal: bool;
                        #[cfg(target_os = "macos")]
                        {
                            drop(sink.take());
                            let cur_rg = active_rg.linear_gain(replaygain_mode_from_u8(
                                shared.replaygain_mode.load(Ordering::Acquire),
                            ));
                            let dop_rate_opt = if want_excl
                                && !shared.muted.load(Ordering::Acquire)
                                && (f32::from_bits(shared.volume_bits.load(Ordering::Acquire))
                                    - 100.0)
                                    .abs()
                                    < 1e-4
                                && (cur_rg - 1.0).abs() < 1e-6
                                && (f32::from_bits(shared.speed_bits.load(Ordering::Acquire)) - 1.0)
                                    .abs()
                                    < 1e-4
                                && !shared.peq_config.lock().enabled
                                && !shared.crossfeed.load(Ordering::Acquire)
                                && let Some(ActiveDecoder::Dsd(ref dsd)) = active_dec
                            {
                                DopV11Packer::required_pcm_rate(dsd.header.dsd_sample_rate)
                            } else {
                                None
                            };
                            sink = dop_rate_opt
                                .and_then(|dr| {
                                    CoreAudioSink::open_dop_session(dr, Some(&mut hal_baselines.0))
                                })
                                .or_else(|| {
                                    CoreAudioSink::open_session(
                                        source_rate,
                                        want_excl,
                                        Some(&mut hal_baselines.0),
                                    )
                                });
                            dop_active = sink.as_ref().is_some_and(|s| s.is_dop);
                            if dop_active {
                                dop_packer = DopV11Packer::new();
                            }
                            last_open = std::time::Instant::now();
                            device_rate = sink.as_ref().map_or(0, |s| s.device_rate);
                            exclusive_active = sink.as_ref().is_some_and(|s| s.exclusive_active);
                            is_auhal = sink.as_ref().is_some_and(|s| s.is_auhal);
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            device_rate = if want_excl { source_rate } else { 48_000 };
                            exclusive_active = want_excl;
                            is_auhal = false;
                        }
                        resampler.reset();
                        last_dsp_gen = 0;
                        let mut snap = shared.snapshot.lock();
                        snap.device_rate = device_rate;
                        snap.exclusive_active = exclusive_active;
                        snap.backend_auhal = is_auhal;
                    }
                }
                EngineCmd::Load { path, start_secs } => {
                    src_queue.clear();
                    queued_next_path = None;
                    preopened_next = None;
                    resampler.reset();
                    peq.reset();
                    crossfeed.reset();
                    if let Ok((mut dec, dur, sr, ch, codec, rg, embedded_lyrics, track_meta)) =
                        open_decoder(&path)
                    {
                        track_generation = track_generation.wrapping_add(1);
                        source_rate = sr.max(8_000);
                        source_channels = ch;
                        dur_secs = dur;
                        active_rg = rg;
                        pos_secs = 0.0;
                        if start_secs >= 1.0 {
                            pos_secs = seek_decoder(&mut dec, start_secs, source_rate);
                        }
                        let want_excl = shared.exclusive.load(Ordering::Acquire);
                        let is_auhal: bool;
                        let mut codec_label = codec;
                        #[cfg(target_os = "macos")]
                        {
                            drop(sink.take());
                            let cur_rg = active_rg.linear_gain(replaygain_mode_from_u8(
                                shared.replaygain_mode.load(Ordering::Acquire),
                            ));
                            let dop_rate_opt = if want_excl
                                && !shared.muted.load(Ordering::Acquire)
                                && (f32::from_bits(shared.volume_bits.load(Ordering::Acquire))
                                    - 100.0)
                                    .abs()
                                    < 1e-4
                                && (cur_rg - 1.0).abs() < 1e-6
                                && (f32::from_bits(shared.speed_bits.load(Ordering::Acquire)) - 1.0)
                                    .abs()
                                    < 1e-4
                                && !shared.peq_config.lock().enabled
                                && !shared.crossfeed.load(Ordering::Acquire)
                                && let ActiveDecoder::Dsd(ref dsd) = dec
                            {
                                DopV11Packer::required_pcm_rate(dsd.header.dsd_sample_rate)
                            } else {
                                None
                            };
                            sink = dop_rate_opt
                                .and_then(|dr| {
                                    CoreAudioSink::open_dop_session(dr, Some(&mut hal_baselines.0))
                                })
                                .or_else(|| {
                                    CoreAudioSink::open_session(
                                        source_rate,
                                        want_excl,
                                        Some(&mut hal_baselines.0),
                                    )
                                });
                            dop_active = sink.as_ref().is_some_and(|s| s.is_dop);
                            if dop_active {
                                dop_packer = DopV11Packer::new();
                                codec_label = format!("{} DoP", codec_label.to_uppercase());
                            }
                            last_open = std::time::Instant::now();
                            device_rate = sink.as_ref().map_or(0, |s| s.device_rate);
                            exclusive_active = sink.as_ref().is_some_and(|s| s.exclusive_active);
                            is_auhal = sink.as_ref().is_some_and(|s| s.is_auhal);
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            device_rate = if want_excl { source_rate } else { 48_000 };
                            exclusive_active = want_excl;
                            is_auhal = false;
                        }
                        last_dsp_gen = 0; // force DSP reconfigure for new device_rate
                        *shared.lyrics.lock() =
                            SyncedLyrics::load_for_track(&path, &embedded_lyrics);
                        *shared.snapshot.lock() = AudioSnapshot {
                            active: true,
                            paused: shared.paused.load(Ordering::Acquire),
                            eof: false,
                            position: pos_secs,
                            duration: dur_secs,
                            sample_rate: source_rate,
                            device_rate,
                            channels: ch,
                            bits_per_sample: track_meta.bits_per_sample,
                            underruns: 0,
                            exclusive_active,
                            bit_exact: {
                                #[cfg(target_os = "macos")]
                                {
                                    dop_active
                                }
                                #[cfg(not(target_os = "macos"))]
                                {
                                    false
                                }
                            },
                            backend_auhal: is_auhal,
                            track_generation,
                            codec: codec_label,
                            current_path: path.clone(),
                            track_title: track_meta.title,
                            track_artist: track_meta.artist,
                            track_album: track_meta.album,
                            lyric_line: String::new(),
                            lyric_translation: String::new(),
                        };
                        active_dec = Some(dec);
                    } else {
                        active_dec = None;
                        *shared.snapshot.lock() = AudioSnapshot::default();
                    }
                }
                EngineCmd::Seek(target) => {
                    if let Some(ref mut dec) = active_dec {
                        src_queue.clear();
                        resampler.reset();
                        pos_secs = seek_decoder(dec, target, source_rate);
                        let mut snap = shared.snapshot.lock();
                        snap.position = pos_secs;
                        snap.eof = false;
                    }
                }
            }
        }

        let Some(ref mut dec) = active_dec else {
            // Event-driven sleep: 0.0 wakeups/sec when idle or playing video!
            let mut q = shared.cmds.lock();
            if q.is_empty() {
                shared.cmd_cvar.wait(&mut q);
            }
            continue;
        };

        // Monitor CoreAudio output device hot-plug / headphone disconnect every 250ms
        #[cfg(target_os = "macos")]
        if let Some(ref s) = sink
            && last_dev_check.elapsed() >= Duration::from_millis(250)
        {
            last_dev_check = std::time::Instant::now();
            let bound_dev = s.device_id;
            if !is_output_device_alive(bound_dev) {
                // Headphones / USB DAC unplugged -> pause automatically and restore baselines
                shared.paused.store(true, Ordering::Release);
                drop(sink.take());
                restore_baseline_rates(&mut hal_baselines.0);
                let mut snap = shared.snapshot.lock();
                snap.paused = true;
                snap.device_rate = 0;
                snap.exclusive_active = false;
                snap.bit_exact = false;
                continue;
            } else if default_output_device_id().is_some_and(|cur| cur != bound_dev) {
                // User manually switched default output device in macOS Control Center -> seamless migrate
                drop(sink.take());
                restore_baseline_rates(&mut hal_baselines.0);
                let want_excl = shared.exclusive.load(Ordering::Acquire);
                let cur_rg = active_rg.linear_gain(replaygain_mode_from_u8(
                    shared.replaygain_mode.load(Ordering::Acquire),
                ));
                let dop_rate_opt = if want_excl
                    && !shared.muted.load(Ordering::Acquire)
                    && (f32::from_bits(shared.volume_bits.load(Ordering::Acquire)) - 100.0).abs()
                        < 1e-4
                    && (f32::from_bits(shared.speed_bits.load(Ordering::Acquire)) - 1.0).abs()
                        < 1e-4
                    && (cur_rg - 1.0).abs() < 1e-6
                    && !shared.peq_config.lock().enabled
                    && !shared.crossfeed.load(Ordering::Acquire)
                    && let ActiveDecoder::Dsd(ref dsd) = *dec
                {
                    DopV11Packer::required_pcm_rate(dsd.header.dsd_sample_rate)
                } else {
                    None
                };
                sink = dop_rate_opt
                    .and_then(|dr| CoreAudioSink::open_dop_session(dr, Some(&mut hal_baselines.0)))
                    .or_else(|| {
                        CoreAudioSink::open_session(
                            source_rate,
                            want_excl,
                            Some(&mut hal_baselines.0),
                        )
                    });
                dop_active = sink.as_ref().is_some_and(|ns| ns.is_dop);
                if dop_active {
                    dop_packer = DopV11Packer::new();
                } else if let ActiveDecoder::Dsd(ref dsd) = *dec {
                    shared.snapshot.lock().codec = dsd.header.label.to_string();
                }
                last_open = std::time::Instant::now();
                device_rate = sink.as_ref().map_or(0, |ns| ns.device_rate);
                exclusive_active = sink.as_ref().is_some_and(|ns| ns.exclusive_active);
                resampler.reset();
                last_dsp_gen = 0;
            }
        }

        let is_paused = shared.paused.load(Ordering::Acquire);
        #[cfg(target_os = "macos")]
        if let Some(ref s) = sink {
            s.set_paused_flag(is_paused);
        }
        if is_paused {
            let mut q = shared.cmds.lock();
            if q.is_empty() && shared.paused.load(Ordering::Acquire) {
                // Bounded 500ms wait while paused so device-unplug checks still fire with ~2/s wakeups
                let _ = shared.cmd_cvar.wait_for(&mut q, Duration::from_millis(500));
            }
            continue;
        }

        #[cfg(target_os = "macos")]
        if sink.is_none() {
            if last_open.elapsed() >= Duration::from_secs(2) {
                shared.cmds.lock().push_back(EngineCmd::ReopenSink);
            }
            thread::sleep(Duration::from_millis(50));
            continue;
        }

        // Reconfigure DSP when PEQ preset/band/AutoEQ or Crossfeed changed
        let cur_gen = shared.dsp_gen.load(Ordering::Acquire);
        if cur_gen != last_dsp_gen {
            last_dsp_gen = cur_gen;
            let peq_cfg = shared.peq_config.lock().clone();
            peq.apply_config(&peq_cfg, device_rate);
            crossfeed.configure(device_rate, shared.crossfeed.load(Ordering::Acquire));
        }

        #[cfg(target_os = "macos")]
        let want_frames = sink
            .as_ref()
            .map_or(512, |s| s.available_write_frames().min(4096));
        #[cfg(not(target_os = "macos"))]
        let want_frames = 512_usize;

        if want_frames < 1024 {
            // Ring holds >= 225 ms of decoded PCM; wait 15 ms (interruptible by command!)
            // keeping both CPU/wakeups ultra-low AND underruns at 0!
            let mut q = shared.cmds.lock();
            if q.is_empty() {
                let _ = shared.cmd_cvar.wait_for(&mut q, Duration::from_millis(15));
            }
            continue;
        }

        // Gapless pre-open: 5 seconds before EOF, open the queued next decoder in background worker
        // so the transition at EOF is instantaneous (0ms silence, 0 CoreAudio PLL glitch!).
        if preopened_next.is_none()
            && dur_secs > 1.0
            && pos_secs >= (dur_secs - 5.0).max(0.0)
            && let Some(np) = queued_next_path.clone()
            && let Ok(opened) = open_decoder(&np)
        {
            preopened_next = Some((np, opened));
        }

        let speed = f64::from(f32::from_bits(shared.speed_bits.load(Ordering::Acquire)));
        let rg_mode = replaygain_mode_from_u8(shared.replaygain_mode.load(Ordering::Acquire));
        let rg_linear = active_rg.linear_gain(rg_mode);
        let raw_vol_pct = f32::from_bits(shared.volume_bits.load(Ordering::Acquire));
        let muted = shared.muted.load(Ordering::Acquire);
        let vol = if muted {
            0.0_f32
        } else {
            (raw_vol_pct / 100.0) * rg_linear
        };
        let effective_src_rate =
            ((f64::from(source_rate) * speed).round() as u32).clamp(8_000, 768_000);
        let is_direct_passthrough = device_rate > 0
            && effective_src_rate == device_rate
            && (speed - 1.0).abs() < 1e-6
            && !muted
            && (raw_vol_pct - 100.0).abs() < 1e-4
            && (rg_linear - 1.0).abs() < 1e-6
            && !peq.is_enabled()
            && !crossfeed.is_enabled();
        let is_native_pcm_stereo_or_mono =
            !matches!(dec, ActiveDecoder::Dsd(_)) && source_channels <= 2;
        #[cfg(target_os = "macos")]
        let dop_still_valid = dop_active
            && !muted
            && (raw_vol_pct - 100.0).abs() < 1e-4
            && (rg_linear - 1.0).abs() < 1e-6
            && (speed - 1.0).abs() < 1e-6
            && !peq.is_enabled()
            && !crossfeed.is_enabled();
        #[cfg(target_os = "macos")]
        if dop_active && !dop_still_valid {
            dop_active = false;
            let want_excl = shared.exclusive.load(Ordering::Acquire);
            drop(sink.take());
            sink = CoreAudioSink::open_session(source_rate, want_excl, Some(&mut hal_baselines.0));
            last_open = std::time::Instant::now();
            device_rate = sink.as_ref().map_or(0, |s| s.device_rate);
            exclusive_active = sink.as_ref().is_some_and(|s| s.exclusive_active);
            resampler.reset();
            last_dsp_gen = 0;
            if let ActiveDecoder::Dsd(ref dsd) = *dec {
                shared.snapshot.lock().codec = dsd.header.label.to_string();
            }
        }
        #[cfg(target_os = "macos")]
        let is_bit_exact = dop_active
            || (is_direct_passthrough && exclusive_active && is_native_pcm_stereo_or_mono);
        #[cfg(not(target_os = "macos"))]
        let is_bit_exact =
            is_direct_passthrough && exclusive_active && is_native_pcm_stereo_or_mono;

        out_batch.clear();
        let mut eof_hit = false;

        #[cfg(target_os = "macos")]
        let handled_dop = if dop_active && let ActiveDecoder::Dsd(ref mut dsd) = *dec {
            let n = dsd.decode_dop_chunk(&mut dop_packer, &mut dop_batch, want_frames);
            if n > 0 {
                if let Some(s) = sink.as_ref() {
                    let _ = s.push_dop_frames(&dop_batch);
                }
                pos_secs += (n as f64) / f64::from(device_rate.max(1));
            } else {
                eof_hit = true;
            }
            true
        } else {
            false
        };
        #[cfg(not(target_os = "macos"))]
        let handled_dop = false;

        if !handled_dop {
            for _ in 0..want_frames {
                while src_queue.len() < 64 {
                    if !decode_next_chunk(dec, &mut src_queue, &mut dsd_scratch) {
                        break;
                    }
                }
                if let Some(frame) =
                    resampler.next_frame(effective_src_rate, device_rate, || src_queue.pop_front())
                {
                    if is_direct_passthrough {
                        out_batch.push(frame);
                    } else {
                        let mut f = [frame[0] * vol, frame[1] * vol];
                        if peq.is_enabled() {
                            f = peq.process_stereo(f);
                        }
                        if crossfeed.is_enabled() {
                            f = crossfeed.process_stereo(f);
                        }
                        out_batch.push([soft_limit_sample(f[0]), soft_limit_sample(f[1])]);
                    }
                    pos_secs += speed / f64::from(device_rate.max(1));
                } else {
                    eof_hit = true;
                    break;
                }
            }
        }

        if !out_batch.is_empty() {
            shared
                .visualizer
                .ingest_stereo_frames(&out_batch, device_rate.max(8_000));
            #[cfg(target_os = "macos")]
            if let Some(s) = sink.as_ref() {
                let _ = s.push_stereo_frames(&out_batch);
            } else {
                // Headless CI fallback pacing (~5ms per 256 frames @ 48kHz)
                thread::sleep(Duration::from_millis(5));
            }
            #[cfg(not(target_os = "macos"))]
            thread::sleep(Duration::from_millis(5));
        }

        let mut gapless_switched = false;
        if eof_hit {
            let next_ready = preopened_next.take().or_else(|| {
                let np = queued_next_path.take()?;
                open_decoder(&np).ok().map(|opened| (np, opened))
            });
            if let Some((
                next_path,
                (next_dec, next_dur, next_sr, next_ch, next_codec, next_rg, next_lyrics, next_meta),
            )) = next_ready
            {
                queued_next_path = None;
                track_generation = track_generation.wrapping_add(1);
                source_rate = next_sr.max(8_000);
                source_channels = next_ch;
                dur_secs = next_dur;
                active_rg = next_rg;
                pos_secs = 0.0;
                active_dec = Some(next_dec);
                let want_excl = shared.exclusive.load(Ordering::Acquire);
                #[cfg(target_os = "macos")]
                if dop_active || (want_excl && source_rate != device_rate) {
                    dop_active = false;
                    drop(sink.take());
                    sink = CoreAudioSink::open_session(
                        source_rate,
                        want_excl,
                        Some(&mut hal_baselines.0),
                    );
                    last_open = std::time::Instant::now();
                    device_rate = sink.as_ref().map_or(0, |s| s.device_rate);
                    exclusive_active = sink.as_ref().is_some_and(|s| s.exclusive_active);
                    resampler.reset();
                    last_dsp_gen = 0;
                }
                let next_rg_linear = active_rg.linear_gain(rg_mode);
                let next_eff_rate =
                    ((f64::from(source_rate) * speed).round() as u32).clamp(8_000, 768_000);
                let next_direct = device_rate > 0
                    && next_eff_rate == device_rate
                    && (speed - 1.0).abs() < 1e-6
                    && !muted
                    && (raw_vol_pct - 100.0).abs() < 1e-4
                    && (next_rg_linear - 1.0).abs() < 1e-6
                    && !peq.is_enabled()
                    && !crossfeed.is_enabled();
                let next_native_pcm =
                    !matches!(active_dec, Some(ActiveDecoder::Dsd(_))) && source_channels <= 2;
                let next_bit_exact = next_direct && exclusive_active && next_native_pcm;
                *shared.lyrics.lock() = SyncedLyrics::load_for_track(&next_path, &next_lyrics);
                let mut snap = shared.snapshot.lock();
                snap.active = true;
                snap.paused = shared.paused.load(Ordering::Acquire);
                snap.eof = false;
                snap.position = 0.0;
                snap.duration = dur_secs;
                snap.sample_rate = source_rate;
                snap.device_rate = device_rate;
                snap.channels = next_ch;
                snap.bits_per_sample = next_meta.bits_per_sample;
                snap.exclusive_active = exclusive_active;
                snap.bit_exact = next_bit_exact;
                snap.track_generation = track_generation;
                snap.codec = next_codec;
                snap.current_path = next_path;
                snap.track_title = next_meta.title;
                snap.track_artist = next_meta.artist;
                snap.track_album = next_meta.album;
                snap.lyric_line.clear();
                snap.lyric_translation.clear();
                gapless_switched = true;
            }
        }

        if !gapless_switched {
            let mut snap = shared.snapshot.lock();
            snap.position = if dur_secs > 0.0 {
                pos_secs.min(dur_secs)
            } else {
                pos_secs
            };
            snap.device_rate = device_rate;
            snap.exclusive_active = exclusive_active;
            snap.bit_exact = is_bit_exact;
            snap.track_generation = track_generation;
            #[cfg(target_os = "macos")]
            {
                snap.backend_auhal = sink.as_ref().is_some_and(|s| s.is_auhal);
                snap.underruns = sink.as_ref().map_or(0, CoreAudioSink::underrun_frames);
            }
            snap.paused = shared.paused.load(Ordering::Acquire);
            if eof_hit {
                snap.eof = true;
                shared.paused.store(true, Ordering::Release);
                snap.paused = true;
            }
        }
    }
}

fn seek_decoder(dec: &mut ActiveDecoder, target_secs: f64, sample_rate: u32) -> f64 {
    match dec {
        ActiveDecoder::Dsd(dsd) => dsd.seek_secs(target_secs),
        ActiveDecoder::Symphonia {
            format,
            decoder,
            track_id,
            ..
        } => {
            let secs = target_secs.max(0.0).trunc() as u64;
            let frac = target_secs.max(0.0).fract();
            let req = SeekTo::Time {
                time: Time::new(secs, frac),
                track_id: Some(*track_id),
            };
            if let Ok(seeked) = format.seek(SeekMode::Accurate, req) {
                decoder.reset();
                (seeked.actual_ts as f64) / f64::from(sample_rate.max(1))
            } else {
                target_secs
            }
        }
    }
}
