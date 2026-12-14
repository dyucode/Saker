//! Pure-Rust Apple Silicon NEON Hi-Fi Audio Engine for macOS (`libsaker_core.a`).
//!
//! Decodes FLAC / ALAC / WAV / MP3 / M4A / AAC / OGG / Opus (`symphonia`) and native
//! DSD64/128/256 (`.dsf`/`.dff` via `rust_dsd`), processes through Saker's ARM64 NEON
//! 32-tap Kaiser-Sinc resampler, 64-bit 10-band PEQ, Bauer Crossfeed, `ReplayGain` 2.0,
//! and soft peak limiter (`audio_dsp`), outputting wait-free stereo float32 directly to
//! macOS `CoreAudio` (`AudioToolbox.framework` `AudioQueue`).

use crate::audio_dsp::{
    BauerCrossfeed, BiquadPeq10, KaiserSincResampler, PEQ_BANDS, PeqBand, PeqConfig, PeqFilterType,
    ReplayGainMode, ReplayGainTags, parse_autoeq_txt, soft_limit_sample,
};
#[cfg(target_os = "macos")]
use crate::coreaudio_macos::CoreAudioSink;
use crate::lyrics::SyncedLyrics;
use crate::rust_dsd::DsdStreamDecoder;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, Decoder, DecoderOptions};
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

#[derive(Clone, Debug, Default)]
pub struct AudioSnapshot {
    pub active: bool,
    pub paused: bool,
    pub eof: bool,
    pub position: f64,
    pub duration: f64,
    pub sample_rate: u32,
    pub device_rate: u32,
    pub channels: u32,
    pub exclusive_active: bool,
    pub bit_exact: bool,
    pub codec: String,
    pub lyric_line: String,
    pub lyric_translation: String,
}

enum EngineCmd {
    Load { path: String, start_secs: f64 },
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
    volume_bits: AtomicU32,
    speed_bits: AtomicU32,
    crossfeed: AtomicBool,
    dsp_gen: AtomicU64,
    peq_config: Mutex<PeqConfig>,
    cmds: Mutex<VecDeque<EngineCmd>>,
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
            volume_bits: AtomicU32::new(100.0_f32.to_bits()),
            speed_bits: AtomicU32::new(1.0_f32.to_bits()),
            crossfeed: AtomicBool::new(false),
            dsp_gen: AtomicU64::new(1),
            peq_config: Mutex::new(PeqConfig::flat()),
            cmds: Mutex::new(VecDeque::new()),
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
        self.shared
            .cmds
            .lock()
            .push_back(EngineCmd::Load { path, start_secs });
    }

    pub fn stop(&self) {
        self.shared.paused.store(true, Ordering::Release);
        self.shared.cmds.lock().push_back(EngineCmd::Stop);
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Release);
        self.shared.snapshot.lock().paused = paused;
    }

    pub fn seek(&self, secs: f64) {
        self.shared
            .cmds
            .lock()
            .push_back(EngineCmd::Seek(secs.max(0.0)));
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
        }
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

fn open_decoder(
    path: &str,
) -> Result<(ActiveDecoder, f64, u32, u32, String, ReplayGainTags), String> {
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
        ));
    }

    let file = File::open(path).map_err(|e| format!("Failed to open audio file: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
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
    if let Some(meta) = probed.metadata.get()
        && let Some(rev) = meta.current()
    {
        for tag in rev.tags() {
            rg.ingest_tag(&tag.key, &tag.value.to_string());
        }
    }
    if let Some(rev) = probed.format.metadata().current() {
        for tag in rev.tags() {
            rg.ingest_tag(&tag.key, &tag.value.to_string());
        }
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
    ))
}

fn decode_next_chunk(dec: &mut ActiveDecoder, out: &mut VecDeque<[f32; 2]>) -> bool {
    match dec {
        ActiveDecoder::Dsd(dsd) => {
            let mut chunk = Vec::with_capacity(512);
            let (n, _) = dsd.decode_pcm_chunk(&mut chunk, 512);
            for f in chunk {
                out.push_back(f);
            }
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
            for i in 0..frames {
                let base = i * ch;
                let l = samples.get(base).copied().unwrap_or(0.0);
                let r = if ch >= 2 {
                    samples.get(base + 1).copied().unwrap_or(l)
                } else {
                    l
                };
                out.push_back([l, r]);
            }
            if frames > 0 {
                return true;
            }
        },
    }
}

fn run_audio_worker(shared: &Arc<SharedState>) {
    let mut active_dec: Option<ActiveDecoder> = None;
    let mut src_queue: VecDeque<[f32; 2]> = VecDeque::with_capacity(4096);
    let mut resampler = KaiserSincResampler::new();
    let mut peq = BiquadPeq10::new();
    let mut crossfeed = BauerCrossfeed::new();
    let mut last_dsp_gen = 0_u64;
    let mut source_rate = 48_000_u32;
    let mut device_rate = 48_000_u32;
    let mut exclusive_active = false;
    let mut rg_linear = 1.0_f32;
    let mut pos_secs = 0.0_f64;
    let mut dur_secs = 0.0_f64;
    let mut out_batch: Vec<[f32; 2]> = Vec::with_capacity(512);

    #[cfg(target_os = "macos")]
    let mut sink: Option<CoreAudioSink> = None;
    #[cfg(target_os = "macos")]
    let mut last_open = std::time::Instant::now();

    loop {
        // Drain pending commands
        while let Some(cmd) = shared.cmds.lock().pop_front() {
            match cmd {
                EngineCmd::Shutdown => return,
                EngineCmd::Stop => {
                    active_dec = None;
                    #[cfg(target_os = "macos")]
                    {
                        sink = None;
                    }
                    exclusive_active = false;
                    src_queue.clear();
                    resampler.reset();
                    *shared.lyrics.lock() = SyncedLyrics::default();
                    *shared.snapshot.lock() = AudioSnapshot::default();
                }
                EngineCmd::ReopenSink => {
                    if active_dec.is_some() {
                        let want_excl = shared.exclusive.load(Ordering::Acquire);
                        #[cfg(target_os = "macos")]
                        {
                            // Drop old sink first so CoreAudio HAL releases previous Hog/rate lock cleanly.
                            drop(sink.take());
                            sink = CoreAudioSink::open(source_rate, want_excl);
                            last_open = std::time::Instant::now();
                            device_rate = sink.as_ref().map_or(0, |s| s.device_rate);
                            exclusive_active = sink.as_ref().is_some_and(|s| s.exclusive_active);
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            device_rate = if want_excl { source_rate } else { 48_000 };
                            exclusive_active = want_excl;
                        }
                        resampler.reset();
                        last_dsp_gen = 0;
                        let mut snap = shared.snapshot.lock();
                        snap.device_rate = device_rate;
                        snap.exclusive_active = exclusive_active;
                        snap.bit_exact = false;
                    }
                }
                EngineCmd::Load { path, start_secs } => {
                    src_queue.clear();
                    resampler.reset();
                    peq.reset();
                    crossfeed.reset();
                    if let Ok((mut dec, dur, sr, ch, codec, rg)) = open_decoder(&path) {
                        source_rate = sr.max(8_000);
                        dur_secs = dur;
                        rg_linear = rg.linear_gain(ReplayGainMode::Track);
                        pos_secs = 0.0;
                        if start_secs >= 1.0 {
                            pos_secs = seek_decoder(&mut dec, start_secs, source_rate);
                        }
                        let want_excl = shared.exclusive.load(Ordering::Acquire);
                        #[cfg(target_os = "macos")]
                        {
                            drop(sink.take());
                            sink = CoreAudioSink::open(source_rate, want_excl);
                            last_open = std::time::Instant::now();
                            device_rate = sink.as_ref().map_or(0, |s| s.device_rate);
                            exclusive_active = sink.as_ref().is_some_and(|s| s.exclusive_active);
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            device_rate = if want_excl { source_rate } else { 48_000 };
                            exclusive_active = want_excl;
                        }
                        last_dsp_gen = 0; // force DSP reconfigure for new device_rate
                        *shared.lyrics.lock() = SyncedLyrics::load_for_track(&path, "");
                        *shared.snapshot.lock() = AudioSnapshot {
                            active: true,
                            paused: shared.paused.load(Ordering::Acquire),
                            eof: false,
                            position: pos_secs,
                            duration: dur_secs,
                            sample_rate: source_rate,
                            device_rate,
                            channels: ch,
                            exclusive_active,
                            bit_exact: false,
                            codec,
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
            thread::sleep(Duration::from_millis(12));
            continue;
        };

        if shared.paused.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(12));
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
            .map_or(256, |s| s.available_write_frames().min(512));
        #[cfg(not(target_os = "macos"))]
        let want_frames = 256_usize;

        if want_frames < 64 {
            thread::sleep(Duration::from_millis(4));
            continue;
        }

        let speed = f64::from(f32::from_bits(shared.speed_bits.load(Ordering::Acquire)));
        let vol = if shared.muted.load(Ordering::Acquire) {
            0.0_f32
        } else {
            (f32::from_bits(shared.volume_bits.load(Ordering::Acquire)) / 100.0) * rg_linear
        };
        let effective_src_rate =
            ((f64::from(source_rate) * speed).round() as u32).clamp(8_000, 768_000);

        out_batch.clear();
        let mut eof_hit = false;
        for _ in 0..want_frames {
            while src_queue.len() < 64 {
                if !decode_next_chunk(dec, &mut src_queue) {
                    break;
                }
            }
            if let Some(frame) =
                resampler.next_frame(effective_src_rate, device_rate, || src_queue.pop_front())
            {
                let mut f = [frame[0] * vol, frame[1] * vol];
                if peq.is_enabled() {
                    f = peq.process_stereo(f);
                }
                if crossfeed.is_enabled() {
                    f = crossfeed.process_stereo(f);
                }
                out_batch.push([soft_limit_sample(f[0]), soft_limit_sample(f[1])]);
                pos_secs += speed / f64::from(device_rate.max(1));
            } else {
                eof_hit = true;
                break;
            }
        }

        if !out_batch.is_empty() {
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

        let mut snap = shared.snapshot.lock();
        snap.position = if dur_secs > 0.0 {
            pos_secs.min(dur_secs)
        } else {
            pos_secs
        };
        snap.device_rate = device_rate;
        snap.exclusive_active = exclusive_active;
        // The mixer applies gain and a limiter. Equal sample rates do not prove bit identity.
        snap.bit_exact = false;
        snap.paused = shared.paused.load(Ordering::Acquire);
        if eof_hit {
            snap.eof = true;
            shared.paused.store(true, Ordering::Release);
            snap.paused = true;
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
