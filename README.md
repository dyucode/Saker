<div align="center">

<img src="assets/readme/saker-hero-banner.svg" alt="Saker — Featherlight 8K HDR & Dolby Atmos Native Cinema Player" width="100%" />

<br />

[![Release](https://img.shields.io/github/v/release/dyucode/Saker?style=flat-square&color=FFB547&labelColor=141822)](https://github.com/dyucode/Saker/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/ci.yml?style=flat-square&label=3-platform%20CI&color=238636&labelColor=141822)](https://github.com/dyucode/Saker/actions)
[![Platforms](https://img.shields.io/badge/platforms-Win%20x64%20%C2%B7%20Win%20ARM64%20%C2%B7%20macOS%20M-1f6feb?style=flat-square&labelColor=141822)](#installation)
[![8K CPU](https://img.shields.io/badge/8K60%20200Mbps-0.85%25%20CPU-34D399?style=flat-square&labelColor=141822)](#benchmarks--competitor-comparison)
[![License](https://img.shields.io/badge/license-GPL--3.0-22C55E?style=flat-square&labelColor=141822)](LICENSE)

<h3>Pure-Rust Native Kernel · Featherlight 8K HDR &amp; Dolby Atmos Cinema Player.</h3>
<p>Engineered from the ground up on a <b>memory-safe Rust native kernel</b> &amp; <b>Zed GPUI</b> (zero GC, zero Electron/.NET bloat) · <b>Runs smoothly even on low-spec laptops</b> · <b>100% ad-free · <code>0.0%</code> idle UI CPU</b></p>

<p>
  <a href="https://github.com/dyucode/Saker/releases/latest"><img src="assets/readme/cta-installer.svg" alt="Download Latest Release" height="60" /></a>&nbsp;&nbsp;<a href="https://apps.microsoft.com/search?query=Saker+Player"><img src="assets/readme/cta-portable.svg" alt="Get from Microsoft Store" height="60" /></a>
</p>

<p>
  <a href="#why-saker">Why Saker</a> ·
  <a href="#full-cinema-hdr--spatial-audio">HDR &amp; Atmos</a> ·
  <a href="#benchmarks--competitor-comparison">Benchmarks</a> ·
  <a href="#product-showcase">Showcase</a> ·
  <a href="#two-plane-zero-wakeup-architecture">Architecture</a> ·
  <a href="#keyboard-shortcuts">Shortcuts</a> ·
  <a href="#roadmap">Roadmap</a> ·
  <a href="docs/README.zh-CN.md"><b>简体中文</b></a>
</p>

</div>

---

## Why Saker?

Modern media players shouldn't peg your CPU, eat 4 GB of RAM, or require hours of manual shader and splitter configuration just to play a high-bitrate 4K/8K movie cleanly. **Saker** is built on a **pure-Rust native kernel** (zero garbage-collection stutter, zero Electron/WebView/.NET runtime bloat, lock-free atomic media scheduling, and hand-tuned AVX2/NEON SIMD) paired with zero-wakeup GPU composition—so even thin-and-light laptops and integrated GPUs stay cool and silent:

<p align="center">
  <img src="assets/readme/why-saker-bento.svg" alt="Why Saker — Runs Smooth on Any PC, True 8K60 Master Pipeline, Full Cinema HDR & Atmos Core" width="100%" />
</p>

---

## Full Cinema HDR & Spatial Audio

Saker's media pipeline supports mainstream home-theater video and spatial audio formats out of the box—with honest, hardware-verified status badges that only appear when your display and audio hardware actively engage the mode:

- **Mainstream HDR Pipeline**
  - **HDR10 (`PQ / BT.2020`)** native OS HDR passthrough (`D3D11 Flip` / `Metal EDR`)
  - **HLG (`ARIB STD-B67`)** native optical transfer to PQ HDR10
  - **HDR10+ (`ST.2094-40`)** dynamic metadata parsing with **BT.2390 EETF** highlight roll-off
  - **Dolby Vision (Profile 5 IPTPQc2 & Profile 8 RPU)** playback and tone-mapping
- **Spatial Audio & Bit-Perfect Hi-Fi**
  - **Dolby Atmos / TrueHD**, **DTS:X / DTS-HD MA**, **E-AC-3 / AC-3** via **WASAPI Exclusive** & **IEC-61937** HDMI bitstream passthrough with automatic Bluetooth / audio-device hot-plug recovery
  - Pure-Rust **AVX2+FMA (`x86_64`)** & **NEON (`aarch64`)** audio DSP: 32-tap Kaiser-Windowed Sinc resampler (`0.087%` CPU on 96kHz/24-bit FLAC), 64-bit 10-band Parametric EQ + AutoEQ `.txt` import, Bauer Crossfeed, ReplayGain 2.0, 0-sample Gapless playback, `.cue` sheet support, and native **DSD64/128/256 (`.dsf`/`.dff`)**
- **Effortless Everyday UX**
  - **Smart Auto Black-Bar Subtitles** — automatically detects text (`SRT`/`ASS`/`VTT`) vs Blu-ray bitmap (`PGS`/`VobSub`) subtitles and scales/positions 1–2 lines cleanly inside the bottom letterbox black bar, with instant manual fine-tuning
  - **Adaptive Hardware Tiering (`Ultra` / `Balanced` / `Eco`)** + auto-threaded CPU software decode fallback so older iGPUs and low-core CPUs never stutter or fail to open a file
  - **Zero-Snapback Timeline & Picture-in-Picture (`P`)** — 1:1 pointer-locked scrubbing, hardware hover thumbnails, bilingual dual subtitles, and transparent `Stats for Nerds (I)`

---

## Benchmarks & Competitor Comparison

*Real hardware measurements on Windows 11 24H2 (including a 4-core CPU-constrained low-spec test and a real `7680×4320` 60fps 10-bit HEVC HDR10 `200.5 Mbps` master clip):*

<p align="center">
  <img src="assets/readme/benchmarks-comparison.svg" alt="Saker Benchmarks vs IINA, PotPlayer, VLC, Screenbox, and mpv.net" width="100%" />
</p>

| Workload | Saker (Rust Native) | Legacy Win32 Player | Advantage |
| :--- | :---: | :---: | :---: |
| **8K60 10-bit HEVC HDR10 (`200.5 Mbps`)** | **`0.85%` CPU · `646.7 MB` RAM** | `63.63%` CPU · `4,092.6 MB` RAM | **75× lower CPU · 6.3× less RAM** |
| **4-Core Low-Spec PC · `71 GB` 4K HDR Remux** | **`2.80%` CPU** | `20.68%` CPU | **7.4× lower CPU** |
| **96kHz / 24-bit Hi-Res FLAC (Rust SIMD)** | **`0.087%` CPU** | `~0.60%` CPU | **~7× lower CPU** |
| **Idle UI Overlay (HUD Hidden)** | **`0.0%` CPU (`0` wakeups/sec)** | `0.5% – 1.2%` CPU | **True Zero-Wakeup** |

---

## Product Showcase

<p align="center">
  <a href="assets/screenshots/saker-cinema-hdr.png"><img src="assets/readme/card-cinema-hdr.png" alt="4K/8K HDR Cinema & Stats for Nerds" width="49%" /></a>&nbsp;<a href="assets/screenshots/saker-music.png"><img src="assets/readme/card-music-stage.png" alt="Immersive WASAPI Lossless Music Stage" width="49%" /></a>
</p>
<p align="center">
  <a href="assets/screenshots/saker-welcome.png"><img src="assets/readme/card-welcome.png" alt="Minimal Welcome & Instant Resume" width="49%" /></a>&nbsp;<a href="assets/screenshots/saker-about.png"><img src="assets/readme/card-preferences.png" alt="Hierarchical Preferences & Localization" width="49%" /></a>
</p>

---

## Two-Plane Zero-Wakeup Architecture

<p align="center">
  <img src="assets/readme/two-plane-architecture.svg" alt="Saker Two-Plane Zero-Wakeup Architecture Diagram" width="100%" />
</p>

- **Plane A (Zero-Copy Media Pipeline)**: Combines a Pure-Rust fast-lane (AVX2/NEON audio & D3D11/Metal video) with `libmpv (vo=gpu-next / libplacebo)` for full 8K60 hardware decode, HDR10/HLG/HDR10+/Dolby Vision rendering, and WASAPI Exclusive / IEC-61937 bitstream output.
- **Plane B (`Zed GPUI` Transparent Overlay)**: Renders ultra-clean Netflix-style video controls and Apple Music-style Hi-Fi stage at full monitor refresh rate while active, then drops to **`0 Hz` (`0 wakeups/sec`)** once hidden—preserving Hardware Independent Flip / MPO in fullscreen.

---

## Installation

<p align="center">
  <a href="https://github.com/dyucode/Saker/releases/latest"><img src="assets/readme/cta-installer.svg" alt="Download Latest Release" height="58" /></a>&nbsp;&nbsp;<a href="https://apps.microsoft.com/search?query=Saker+Player"><img src="assets/readme/cta-portable.svg" alt="Get from Microsoft Store" height="58" /></a>
</p>

- **Windows 10 / 11 (`x64` & native `ARM64`)**: Available via **Microsoft Store** (auto-updating sandboxed MSIX), standard per-user **Setup Installer** (no UAC required), or zero-registry **Portable ZIP**.
- **macOS Apple Silicon (`M1` / `M2` / `M3` / `M4`)**: Self-contained native `Saker.app` / `.dmg` bundle (Metal GPUI + `VideoToolbox` + `CoreAudio`, zero Homebrew dependency).

---

## Keyboard Shortcuts

<p align="center">
  <img src="assets/readme/keyboard-shortcuts.svg" alt="Saker Keyboard Shortcuts" width="100%" />
</p>

---

## Roadmap

### Shipped Core Capabilities (Verified on Real x64, Windows ARM64 & Apple Silicon Hardware)

- [x] **Ultra-Light 8K60 & Low-Spec Adaptive Engine**: `384 MiB` 8K demuxer cache, `2 MiB` ping-pong I/O, 3-tier `Ultra / Balanced / Eco` GPU auto-tiering, and auto-threaded CPU software decode fallback.
- [x] **Full Mainstream Cinema HDR & Spatial Audio**: HDR10, HLG (ARIB STD-B67), HDR10+ (ST.2094-40 + BT.2390 EETF), Dolby Vision (Profile 5/8 RPU), hardware-verified monochrome format badges, and WASAPI Exclusive / IEC-61937 bitstream passthrough for Dolby Atmos / TrueHD & DTS-HD MA / DTS:X.
- [x] **Audiophile Pure-Rust Hi-Fi Engine**: AVX2+FMA & ARM64 NEON Kaiser-Sinc resampler (`0.087%` CPU), DSD64/128/256, 64-bit 10-band PEQ + AutoEQ `.txt`, Bauer Crossfeed, ReplayGain 2.0, 0-sample Gapless, `.cue` sheets, and bilingual synced lyrics.
- [x] **Smart Cinema Subtitles & 3-Platform Native Builds**: Auto black-bar fitting for both text (`SRT`/`ASS`) and Blu-ray bitmap (`PGS`/`VobSub`) subtitles with full manual override, hierarchical Settings, plus native **Windows x64**, **Windows ARM64**, and **macOS Apple Silicon** builds.

### Upcoming Direction

- [ ] **macOS Pure-Rust CoreAudio HAL & System Media Controls**: Native CoreAudio bit-perfect output for `RustAudioEngine`, plus Windows **SMTC** and macOS **Now Playing** lock-screen integration.
- [ ] **NAS / SMB / WebDAV & Media Servers**: Built-in zero-copy browser for local NAS and Jellyfin / Emby / Plex libraries with cross-device resume sync.
- [ ] **Official Package Managers & Linux Wayland**: Automated **WinGet**, **Scoop**, and **Homebrew Cask** distribution, plus a native **Linux Wayland (Vulkan + PipeWire)** port.

---

## Building from Source

```powershell
# 1. Fetch libmpv-2.dll (win-x64 / win-arm64)
.\scripts\fetch-libmpv.ps1 -Arch x64

# 2. Strict static analysis & tests (zero warnings; unwrap/expect/panic denied)
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test -- --test-threads=1

# 3. Build optimized native release binary & installer
.\scripts\build-installer.ps1 -Arch x64
```

## License

[GPL-3.0](LICENSE) · Third-party notices: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) · Powered by [`libmpv`](https://mpv.io/) and [Zed GPUI](https://www.gpui.rs/).
*Dolby, Dolby Vision, and Dolby Atmos are registered trademarks of Dolby Laboratories. DTS and DTS:X are registered trademarks of DTS, Inc. Saker is an independent open-source media player supporting standard container decoding and hardware bitstream passthrough.*
