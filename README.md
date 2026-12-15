<div align="center">

<img src="assets/readme/saker-hero-banner.svg" alt="Saker — Pure-Rust 8K HDR Cinema & Audiophile Music Player" width="100%">

<br/>

[![Latest Release](https://img.shields.io/github/v/release/dyucode/Saker?style=for-the-badge&color=f59e0b&label=Release)](https://github.com/dyucode/Saker/releases/latest)
[![Microsoft Store](https://img.shields.io/badge/Microsoft%20Store-Free-0078d4?style=for-the-badge&logo=microsoftstore&logoColor=white)](https://apps.microsoft.com/detail/9nh790wzfmj3)
[![Downloads](https://img.shields.io/github/downloads/dyucode/Saker/total?style=for-the-badge&color=10b981&label=Downloads)](https://github.com/dyucode/Saker/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/dyucode/Saker/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/Core-Pure%20Rust-ea580c?style=for-the-badge&logo=rust&logoColor=white)](Cargo.toml)
[![License](https://img.shields.io/github/license/dyucode/Saker?style=for-the-badge&color=3b82f6)](LICENSE)

### **The Open-Source Pure-Rust 8K HDR Video & Hi-Fi Lossless Music Player**

**Ultra-lightweight on 4-core PCs · 8K60 Hardware Decode · HDR10 / HLG / Dolby Vision · Dolby Atmos & DTS:X Passthrough · Zero Ads · Zero Telemetry**

<br/>

<a href="https://apps.microsoft.com/detail/9nh790wzfmj3"><img src="assets/readme/cta-msstore-en.svg" height="46" alt="Get it from Microsoft Store"/></a>
&nbsp;&nbsp;
<a href="https://github.com/dyucode/Saker/releases/download/v1.5.1/Saker-Setup-1.5.1-x64.exe"><img src="assets/readme/cta-installer.svg" height="46" alt="Download Windows x64 Installer"/></a>
&nbsp;&nbsp;
<a href="https://github.com/dyucode/Saker/releases/download/v1.5.1/Saker-Portable-1.5.1-x64.zip"><img src="assets/readme/cta-portable.svg" height="46" alt="Download Portable ZIP"/></a>

[All Releases & Checksums](https://github.com/dyucode/Saker/releases/latest) · [简体中文说明](docs/README.zh-CN.md) · [Playback QA Matrix](docs/PLAYBACK-QA.md) · [Roadmap](docs/ROADMAP.md) · [Apple Silicon Branch](https://github.com/dyucode/Saker/tree/macos-native)

</div>

---

## Visual Showcase

Open a local 4K/8K movie, a mounted NAS share, or a lossless FLAC/DSD album — Saker adapts automatically between a frameless **8K HDR Darkroom Cinema** view and an **Apple Music-inspired Hi-Fi Stage**.

<div align="center">
  <a href="assets/readme/showcase-cinema-8k.png"><img src="assets/readme/showcase-cinema-8k.png" width="100%" alt="Saker 8K HDR Cinema Mode — Edge-to-Edge Transparent OSC, Active White HDR10/Dolby Atmos Badges & Smart Black-Bar Subtitles"/></a>
  <br/>
  <sub><b>8K HDR Darkroom Cinema</b> — Edge-to-edge transparent progress bar · Clean white hardware-active HDR10 / Dolby Atmos badges · Smart black-bar subtitle auto-fit</sub>
</div>

<br/>

<table align="center">
  <tr>
    <td width="50%" align="center">
      <a href="assets/readme/showcase-music-hifi.png"><img src="assets/readme/showcase-music-hifi.png" width="100%" alt="Saker Pure-Rust Hi-Fi Music Stage with WASAPI Exclusive, 10-Band PEQ & Synced Lyrics"/></a>
      <br/><sub><b>Pure-Rust Hi-Fi Music Stage</b> · FLAC / DSD / 10-Band PEQ / Synced LRC</sub>
    </td>
    <td width="50%" align="center">
      <a href="assets/readme/showcase-preferences.png"><img src="assets/readme/showcase-preferences.png" width="100%" alt="Saker Hierarchical Preferences for 8K HDR, Dolby Atmos Passthrough & Cross-Episode Memory"/></a>
      <br/><sub><b>Hierarchical Preferences</b> · Pure-Rust D3D11 / Atmos / Cross-Episode Memory</sub>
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
  * **Smart Black-Bar Subtitle Auto-Fit**: Automatically scales and places both text (`SRT`/`ASS`) and **Blu-ray `PGS` bitmap subtitles** into the bottom letterbox bar so dialogue stays off faces.
  * **Cross-Episode Smart Series Memory**: Automatically inherits your chosen audio language, Simplified/Traditional subtitle preference, and subtitle timing across episodes (`S01E01` → `S01E02`, `第01集` → `第02集`) while strictly avoiding commentary tracks.
  * **Settled Paused Seek**: Scrubbing or jumping while paused lands accurately on the target frame (`149.208 s` for a `149.200 s` request) and preserves long Matroska subtitles without truncation.
* **Built-In Audiophile Pure-Rust Music Engine**:
  * Native **FLAC, ALAC, WAV, AIFF, MP3, AAC, DSD64/128/256 (`.dsf`/`.dff`)**, and **`.cue`** sheet playback directly over lock-free **WASAPI** (Shared & Exclusive).
  * **32-Tap Polyphase Kaiser-Sinc Resampler** (>100 dB stopband, 1:1 bit-exact bypass when sample rates match), **64-bit 10-Band Parametric EQ (PEQ)** with **AutoEQ / EqualizerAPO `.txt`** import, **Bauer Headphone Crossfeed**, **ReplayGain 2.0**, and **Synced Bilingual `.lrc` Lyrics**.

---

## Real-World Hardware Benchmarks

<div align="center">
  <img src="assets/readme/benchmarks-comparison.svg" alt="Saker vs VLC, PotPlayer, MPC-HC, and mpv.net Hardware Benchmarks" width="100%">
</div>

> Measured on real Windows x64 hardware across 8K60 10-bit 200 Mbps HEVC, low-spec 4-core CPU playback, and 96 kHz / 24-bit FLAC workloads. See [PLAYBACK-QA.md](docs/PLAYBACK-QA.md) for our reproducible pre-release test matrix.

---

## Two-Plane Pure-Rust Architecture

<div align="center">
  <img src="assets/readme/two-plane-architecture.svg" alt="Saker Two-Plane Pure-Rust Architecture" width="100%">
</div>

Video decoding & presentation (Media Foundation + Direct3D 11 DirectComposition, or `libmpv` compatibility path) run completely decoupled from the **GPUI** control plane and the lock-free **Pure-Rust WASAPI** audio thread — preventing UI interaction from ever stalling video frames or causing audio pops.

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

---

## FAQ & Comparison

* **How is Saker different from VLC, PotPlayer, or mpv.net?**
  * Unlike **PotPlayer** (closed-source, adware-bundled installer on some mirrors), Saker is **100% open-source GPL-3.0** with zero ads or telemetry.
  * Unlike **VLC** (dated cross-platform UI), Saker delivers a **native modern darkroom UI** inspired by IINA & Apple Music with automatic Blu-ray PGS black-bar subtitle placement and cross-episode track memory.
  * Unlike stock **mpv / mpv.net**, Saker adds a **Pure-Rust Hi-Fi audio kernel** (32-tap Kaiser-Sinc, 64-bit 10-band PEQ + AutoEQ `.txt`, Bauer Crossfeed, DSD256, bilingual `.lrc` lyrics) and Direct3D 11 DirectComposition zero-copy video.
* **What about macOS (Apple Silicon) & Windows ARM64?**
  * Both are under active development — follow the native Swift/AppKit + Pure-Rust NEON macOS branch at [`macos-native`](https://github.com/dyucode/Saker/tree/macos-native) and our [Roadmap](docs/ROADMAP.md).

---

<div align="center">

**If Saker earns a spot as your daily player, please consider giving it a ⭐ Star — it helps more people discover open-source Rust desktop software!**

[Report a Bug](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) · [Request a Feature](https://github.com/dyucode/Saker/issues/new?template=feature_request.yml) · [Privacy Policy](docs/PRIVACY_POLICY.md) · [GPL-3.0 License](LICENSE) · [Third-Party Notices](THIRD_PARTY_NOTICES.md)

</div>
