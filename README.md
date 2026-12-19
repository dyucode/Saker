<div align="center">

<img src="assets/readme/saker-hero-banner-nb.jpg" alt="Saker — Cinema meets Hi-Fi · Pure-Rust 8K HDR & Audiophile Music Player" width="100%">

<br/>

[![Latest Release](https://img.shields.io/github/v/release/dyucode/Saker?style=for-the-badge&color=f59e0b&label=Release)](https://github.com/dyucode/Saker/releases/latest)
[![Microsoft Store](https://img.shields.io/badge/Microsoft%20Store-Free-0078d4?style=for-the-badge&logo=microsoftstore&logoColor=white)](https://apps.microsoft.com/detail/9nh790wzfmj3)
[![Downloads](https://img.shields.io/github/downloads/dyucode/Saker/total?style=for-the-badge&color=10b981&label=Downloads)](https://github.com/dyucode/Saker/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/dyucode/Saker/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/Core-Pure%20Rust-ea580c?style=for-the-badge&logo=rust&logoColor=white)](Cargo.toml)
[![License](https://img.shields.io/github/license/dyucode/Saker?style=for-the-badge&color=3b82f6)](LICENSE)

### **Saker — Cinema meets Hi-Fi.**

**A lightweight, ad-free media player powered by Rust — built for 8K60 HDR cinema, high-fidelity lossless music, touchable on-video subtitles, and local or NAS collections across Windows, Linux · Jetson, and macOS.**

<br/>

#### Choose your platform

<a href="https://apps.microsoft.com/detail/9nh790wzfmj3"><img src="assets/readme/platform-windows.svg" width="32%" alt="Saker for Windows — Stable — Get it on Microsoft Store"/></a>
<a href="https://github.com/dyucode/Saker/tree/linux"><img src="assets/readme/platform-linux.svg" width="32%" alt="Saker for Linux · NVIDIA Jetson — Stable ARM64 — Download .deb package"/></a>
<a href="https://github.com/dyucode/Saker/releases/tag/v1.5.1-macos"><img src="assets/readme/platform-macos.svg" width="32%" alt="Saker for macOS — Stable v1.5.1 — Download DMG (31 MB)"/></a>

**Windows** (this branch) · [Linux · Jetson](https://github.com/dyucode/Saker/tree/linux) · [macOS](https://github.com/dyucode/Saker/tree/macos-native) · [All Releases](https://github.com/dyucode/Saker/releases) · [Roadmap](docs/ROADMAP.md)

</div>

---

## Visual Showcase

Open a local 4K/8K movie, a mounted NAS share, or a lossless FLAC/DSD album — Saker adapts automatically between a frameless **8K HDR Darkroom Cinema** view and an **Apple Music-inspired Hi-Fi Stage**.

<div align="center">
  <a href="assets/readme/showcase-cinema-8k-nb.jpg"><img src="assets/readme/showcase-cinema-8k-nb.jpg" width="100%" alt="Saker 8K HDR Darkroom Cinema — Direct On-Video Subtitle Drag & 6-Color Picker, Smart Black-Bar Fit, HDR10 & Dolby Atmos"/></a>
  <br/>
  <sub><b>8K HDR Darkroom Cinema & Touchable Subtitles</b> — Direct on-video subtitle drag (`Alt+Drag` or floating bar) · 6 cinema subtitle colors · Smart black-bar auto-fit · Active HDR10 & Dolby Atmos badges</sub>
</div>

<br/>

<table align="center">
  <tr>
    <td width="50%" align="center">
      <a href="assets/readme/showcase-music-hifi-nb.jpg"><img src="assets/readme/showcase-music-hifi-nb.jpg" width="100%" alt="Saker Pure-Rust Hi-Fi Music Stage with WASAPI Exclusive Multi-Rate DAC, Synced Lyrics & 10-Band Spectrum"/></a>
      <br/><sub><b>Audiophile Hi-Fi Stage</b> · FLAC / DSD256 / CUE · WASAPI Exclusive Multi-Rate DAC · Synced Lyrics</sub>
    </td>
    <td width="50%" align="center">
      <a href="assets/readme/showcase-preferences-nb.jpg"><img src="assets/readme/showcase-preferences-nb.jpg" width="100%" alt="Saker Hierarchical Darkroom Preferences with Manual 10-Band 64-Bit Parametric EQ & AutoEQ"/></a>
      <br/><sub><b>Hierarchical Preferences & Manual 10-Band PEQ</b> · Live 64-bit Biquad EQ · AutoEQ · Dolby Atmos</sub>
    </td>
  </tr>
</table>

---

## Why Saker?

<div align="center">
  <img src="assets/readme/why-saker-bento.svg" alt="Why Saker — Pure-Rust Kernel, 8K60 Efficiency, Full HDR & Spatial Audio" width="100%">
</div>

* **Modern Open-Source Alternative to PotPlayer, VLC, and MPC-HC**: Built from the ground up in **Rust + Direct3D 11 + WASAPI + GPUI** (with automatic `libmpv` fallback) — delivering an IINA-grade modern darkroom interface on Windows with **zero ads, zero telemetry, and zero installer bloat**.
* **Runs Effortlessly on Low-Spec PCs & 8K Rigs Alike**: Universal `x86-64` binary with runtime AVX2/FMA SIMD dispatch. Stays under **25 MB RAM / 0.25% CPU** when idle, plays 4K/8K60 streams smoothly on integrated GPUs, and drops to **0 Hz UI wakeups** when controls fade out.
* **Built for Movie Collectors & NAS Libraries**:
  * **Full HDR & Spatial Audio**: HDR10, HLG, and Dolby Vision detection/tone-mapping, plus HDMI WASAPI Exclusive bitstream passthrough for **Dolby Atmos, TrueHD, and DTS:X**.
  * **Subtitles You Can Touch**: Drag subtitles directly on the video canvas (or `Alt+Drag` anywhere) to reposition pixel-smoothly, switch between **6 cinema subtitle colors** live, and let **Smart Black-Bar Auto-Fit** keep text (`SRT`/`ASS`) and **Blu-ray `PGS` bitmap subtitles** cleanly inside the bottom letterbox bar — plus bilingual dual subtitles.
  * **Cross-Episode Smart Series Memory**: Automatically inherits your chosen audio language, subtitle variant preference, and subtitle timing across episodes (`S01E01` → `S01E02`, `EP01` → `EP02`) while strictly avoiding commentary tracks.
  * **Fast by Design (Zero UI-Thread Stalls)**: Track/chapter queries, NAS `.cue` parsing, and mpv property writes all run asynchronously off the UI thread — so opening menus or switching episodes on 64-track 4K UHD Remuxes over NAS stays instant.
* **Built-In Audiophile Pure-Rust Music Engine**:
  * Native **FLAC, ALAC, WAV, AIFF, MP3, AAC, DSD64/128/256 (`.dsf`/`.dff`)**, and **`.cue`** sheet playback directly over lock-free **WASAPI** (Shared & Exclusive with ultrasonic-preserving **multi-sample-rate DAC negotiation**).
  * **Manual 10-Band 64-bit Parametric EQ (PEQ)** with live per-band controls, **Harman Reference** preset & **AutoEQ / EqualizerAPO `.txt`** import, **32-Tap Polyphase Kaiser-Sinc Resampler** (>100 dB stopband), **Bauer Headphone Crossfeed**, **ReplayGain 2.0**, and **Synced Bilingual `.lrc` Lyrics**.

---

## Real-World Hardware Benchmarks

<div align="center">
  <img src="assets/readme/benchmarks-comparison.svg" alt="Saker vs VLC, PotPlayer, MPC-HC, and mpv.net Hardware Benchmarks (Windows x64)" width="100%">
</div>

<br/>

<div align="center">
  <img src="assets/readme/macos/benchmarks-keynote.svg" alt="Saker for macOS — Apple Silicon M2 Pro Keynote Benchmarks" width="100%">
</div>

> Measured on real Windows x64 and Apple M2 Pro (16 GB · Liquid Retina XDR) hardware across 8K 10-bit HEVC, 70.85 GiB 4K HDR10 TrueHD Blu-ray remuxes, and lossless FLAC workloads. See [PLAYBACK-QA.md](docs/PLAYBACK-QA.md) for our reproducible pre-release test matrix.

---

## Two-Plane Pure-Rust Architecture

<div align="center">
  <img src="assets/readme/two-plane-architecture.svg" alt="Saker Two-Plane Pure-Rust Architecture" width="100%">
</div>

Video decoding & presentation (Media Foundation + Direct3D 11 DirectComposition, or `libmpv` compatibility path) run completely decoupled from the **GPUI** control plane and the lock-free **Pure-Rust WASAPI** audio thread — preventing UI interaction from ever stalling video frames or causing audio pops.

---

## Platforms at a Glance

Each platform has its own native front end and its own branch, so every build feels at home on its OS.

| | **Windows** | **Linux · NVIDIA Jetson** | **macOS** |
| :--- | :--- | :--- | :--- |
| **Status** | Stable · Microsoft Store | Stable · ARM64 `.deb` | Stable · Apple Silicon DMG |
| **Branch** | [`main`](https://github.com/dyucode/Saker/tree/main) | [`linux`](https://github.com/dyucode/Saker/tree/linux) | [`macos-native`](https://github.com/dyucode/Saker/tree/macos-native) |
| **Interface** | Rust + GPUI | Rust + GTK4 / libadwaita | Swift + AppKit |
| **Hardware decode** | D3D11VA · up to 8K60 | NVDEC (`nvv4l2decoder`) · 4K60 | VideoToolbox · up to 8K 10-bit HEVC |
| **Rendering** | D3D11 DirectComposition | NV12 dual-texture OpenGL | `AVSampleBufferDisplayLayer` / `AVFoundation` |
| **Audio** | Pure-Rust WASAPI · Atmos / DTS:X passthrough | GStreamer / PipeWire · libmpv | Pure-Rust NEON · CoreAudio AUHAL · 24-bit DoP |
| **Fallback engine** | libmpv | libmpv (RMVB, WMV, FLV, AVI…) | libmpv (subtitles, shaders, PEQ) |
| **Install** | [Microsoft Store](https://apps.microsoft.com/detail/9nh790wzfmj3) · [Installer / Portable](https://github.com/dyucode/Saker/releases/latest) | [`.deb` package](https://github.com/dyucode/Saker/releases?q=linux&expanded=true) | [Apple Silicon DMG (31 MB)](https://github.com/dyucode/Saker/releases/tag/v1.5.1-macos) |
| **CI** | [![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/ci.yml?branch=main&label=main)](https://github.com/dyucode/Saker/actions/workflows/ci.yml?query=branch%3Amain) | [![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/linux-ci.yml?branch=linux&label=linux)](https://github.com/dyucode/Saker/actions/workflows/linux-ci.yml?query=branch%3Alinux) | [![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/ci.yml?branch=macos-native&label=macos-native)](https://github.com/dyucode/Saker/actions/workflows/ci.yml?query=branch%3Amacos-native) |

---

## Installation & Quick Start

### Windows x64 (Recommended — v1.5.1)

| Package | Best For | Download |
| :--- | :--- | :--- |
| **Microsoft Store (Free)** | 1-click sandboxed install & automatic Store updates | [**Get Saker Player on Microsoft Store**](https://apps.microsoft.com/detail/9nh790wzfmj3) |
| **Windows Installer (`.exe`)** | Desktop install with Start Menu & file associations | [**Saker-Setup-1.5.1-x64.exe**](https://github.com/dyucode/Saker/releases/download/v1.5.1/Saker-Setup-1.5.1-x64.exe) |
| **Portable Archive (`.zip`)** | Zero-registry portable run from any folder or USB | [**Saker-Portable-1.5.1-x64.zip**](https://github.com/dyucode/Saker/releases/download/v1.5.1/Saker-Portable-1.5.1-x64.zip) |
| **Checksums** | SHA-256 verification | [**SHA256SUMS.txt**](https://github.com/dyucode/Saker/releases/download/v1.5.1/SHA256SUMS.txt) |

<details>
<summary><b>Keyboard Shortcuts Reference</b></summary>
<br/>
<div align="center">
  <img src="assets/readme/keyboard-shortcuts.svg" alt="Saker Keyboard Shortcuts" width="100%">
</div>
</details>

<details>
<summary><b>Build from Source (Rust Developers)</b></summary>

```powershell
git clone https://github.com/dyucode/Saker.git
cd Saker
.\scripts\fetch-libmpv.ps1 -Arch x64
cargo run --release
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for full toolchain, shader precompilation, and QA gate instructions.

</details>

### Linux · NVIDIA Jetson (ARM64)

Tested on Jetson Orin Nano Super with Ubuntu 24.04 / JetPack 7. Download the latest `saker_*_arm64.deb` from the [Linux releases](https://github.com/dyucode/Saker/releases?q=linux&expanded=true), then:

```bash
sudo apt install ./saker_*_arm64.deb
```

Source code, benchmarks, and build instructions live on the [`linux`](https://github.com/dyucode/Saker/tree/linux) branch.

### macOS · Apple Silicon (v1.5.1)

Tested on **Apple M2 Pro (macOS 13+)** with Apple Zero-Copy `AVSampleBufferDisplayLayer` (4K/8K 10-bit HEVC HDR10 + TrueHD/AC-3/EAC-3/FLAC), Pure-Rust NEON CoreAudio AUHAL + 24-bit DoP v1.1, and Direct-Manipulation On-Canvas Subtitles.

- Download the self-contained [**Saker-1.5.1-macos-arm64.dmg (31 MB)**](https://github.com/dyucode/Saker/releases/download/v1.5.1-macos/Saker-1.5.1-macos-arm64.dmg) ([Release Notes & Checksum](https://github.com/dyucode/Saker/releases/tag/v1.5.1-macos)) and drag **Saker.app** into **Applications**.
- Source code, M2 Pro benchmarks, and build instructions live on the [`macos-native`](https://github.com/dyucode/Saker/tree/macos-native) branch.

---

## FAQ & Comparison

* **How is Saker different from VLC, PotPlayer, or mpv.net?**
  * Unlike **PotPlayer** (closed-source, adware-bundled installer on some mirrors), Saker is **100% open-source GPL-3.0** with zero ads or telemetry.
  * Unlike **VLC** (dated cross-platform UI), Saker delivers a **native modern darkroom UI** inspired by IINA & Apple Music with automatic Blu-ray PGS black-bar subtitle placement and cross-episode track memory.
  * Unlike stock **mpv / mpv.net**, Saker adds a **Pure-Rust Hi-Fi audio kernel** (32-tap Kaiser-Sinc, 64-bit 10-band PEQ + AutoEQ `.txt`, Bauer Crossfeed, DSD256, bilingual `.lrc` lyrics) and Direct3D 11 DirectComposition zero-copy video.
* **Which platforms are supported?**
  * **Windows** is stable and on the Microsoft Store. **Linux on NVIDIA Jetson (ARM64)** is stable with NVDEC hardware decoding — see the [`linux`](https://github.com/dyucode/Saker/tree/linux) branch. **macOS (Apple Silicon)** is available as a signed 31 MB DMG on [`v1.5.1-macos`](https://github.com/dyucode/Saker/releases/tag/v1.5.1-macos) (source on [`macos-native`](https://github.com/dyucode/Saker/tree/macos-native)). See the [Roadmap](docs/ROADMAP.md) for what comes next.

---

<div align="center">

**If Saker earns a spot as your daily player, please consider giving it a ⭐ Star — it helps more people discover open-source Rust desktop software!**

[Report a Bug](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) · [Request a Feature](https://github.com/dyucode/Saker/issues/new?template=feature_request.yml) · [Privacy Policy](docs/PRIVACY_POLICY.md) · [GPL-3.0 License](LICENSE) · [Third-Party Notices](THIRD_PARTY_NOTICES.md)

</div>
