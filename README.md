<div align="center">

<img src="assets/readme/saker-sunset.png" alt="Saker — Your movies. Your music. Right where you left off." width="100%">

# Saker

**An open-source, Pure-Rust Windows player for 8K cinema and lossless music.**<br>
Built with Rust, Direct3D 11, WASAPI, and GPUI. Zero ads, zero accounts, zero telemetry.

[**Download v1.5.1 Installer (Windows x64)**](https://github.com/dyucode/Saker/releases/download/v1.5.1/Saker-Setup-1.5.1-x64.exe)　·　[**Portable ZIP**](https://github.com/dyucode/Saker/releases/download/v1.5.1/Saker-Portable-1.5.1-x64.zip)　·　[All Releases](https://github.com/dyucode/Saker/releases/latest)　·　[简体中文](docs/README.zh-CN.md)

</div>

## Try it with a film or album you know

Open an 8K/4K movie from your local drive or a mounted NAS share. Move the pointer away and let the controls fade cleanly. Press **P** for Picture-in-Picture while you work, or **I** for live decoder, HDR, bitrate, and buffer telemetry.

Open a lossless FLAC, AIFF, WAV, or DSD album next. Saker switches to a darkroom music stage with album artwork, synced bilingual `.lrc` lyrics, 64-bit 10-band PEQ (with AutoEQ `.txt` import), and Bauer headphone crossfeed.

<p align="center">
  <a href="assets/screenshots/saker-cinema-hdr.png"><img src="assets/screenshots/saker-cinema-hdr.png" width="50%" alt="Video playback with the decoder, bitrate and buffer overlay open"></a>
  <a href="assets/screenshots/saker-music.png"><img src="assets/screenshots/saker-music.png" width="46.5%" alt="Music view with album art, track details and playback controls"></a>
</p>

**First time here?** The [v1.5.1 Windows x64 release](https://github.com/dyucode/Saker/releases/tag/v1.5.1) includes a standard installer, a zero-registry portable ZIP, and SHA-256 checksums. Built on a universal `x86-64` baseline with runtime AVX2/FMA SIMD dispatch so both older 4-core PCs and flagship rigs run smoothly.

## What’s new in v1.5.1 (Windows x64)

| Feature | What changes for you |
| --- | --- |
| **Pure-Rust Native Kernel** | Lightweight Rust + Direct3D 11 + WASAPI core with automatic `libmpv` compatibility fallback — runs smoothly on low-spec 4-core PCs while handling 4K/8K high-bitrate streams effortlessly. |
| **Full HDR & Spatial Audio** | Supports HDR10, HLG, and Dolby Vision detection/tone-mapping plus HDMI WASAPI Exclusive passthrough for Dolby Atmos, TrueHD, and DTS:X on supported AVRs and displays. |
| **Smart Black-Bar Subtitles** | Automatically scales and positions both text (`SRT`/`ASS`) and **Blu-ray `PGS` bitmap subtitles** into the bottom letterbox bar so dialogue stays off faces. |
| **Cross-Episode Series Memory** | Reopening a file or advancing to the next episode automatically inherits your audio language, Simplified/Traditional subtitle preference, and timing offset — while avoiding commentary tracks. |
| **Settled Paused Seek (02:29 Fix)** | Scrubbing or jumping while paused lands accurately on the target frame (`149.208 s` for a `149.200 s` request) and preserves long Matroska subtitles without truncation. |
| **Hi-Fi Audio & Crash-Safe Storage** | Native FLAC/ALAC/WAV/AIFF/MP3/AAC/DSD64–256 playback with 32-tap Kaiser-Sinc resampling, headphone unplug protection, and atomic `config.json`/`history.json` writes. |

[Playback test matrix](docs/PLAYBACK-QA.md) · [Roadmap](docs/ROADMAP.md) · [Apple Silicon branch (in development)](https://github.com/dyucode/Saker/tree/macos-native)

## Under the hood

Saker separates video rendering from UI composition using Media Foundation + Direct3D 11 DirectComposition for supported video, a Pure-Rust WASAPI audio engine for lossless music, and [libmpv](https://mpv.io/) for universal format compatibility. [GPUI](https://www.gpui.rs/) renders the interface independently with zero background wakeups when controls fade out.

[Build from source](CONTRIBUTING.md) · [CI runs](https://github.com/dyucode/Saker/actions/workflows/ci.yml) · [Privacy](docs/PRIVACY_POLICY.md) · [GPL-3.0](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)

## Feedback & Bug Reports

If a scene skips, a subtitle disappears, or a specific file behaves unexpectedly, [open an issue with the timestamp and sample details](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml).

**If Saker earns a spot on your desktop, a star helps more people discover it.**
