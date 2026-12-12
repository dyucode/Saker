<div align="center">

<img src="assets/brand/saker-hero-banner.png" alt="Saker 1.0 — Zero-Wakeup 4K HDR10 Cinema & Bit-Perfect WASAPI Music Player" width="100%" />

<br />

[![Release](https://img.shields.io/github/v/release/dyucode/Saker?style=flat-square&color=FFB547&labelColor=141822)](https://github.com/dyucode/Saker/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/ci.yml?style=flat-square&label=clippy%20strict&color=238636&labelColor=141822)](https://github.com/dyucode/Saker/actions)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-1f6feb?style=flat-square&labelColor=141822)](#installation)
[![Binary](https://img.shields.io/badge/binary-6.3%20MB%20native-34D399?style=flat-square&labelColor=141822)](#benchmarks--competitor-comparison)
[![License](https://img.shields.io/badge/license-GPL--3.0-22C55E?style=flat-square&labelColor=141822)](LICENSE)

<h3>Zero-wakeup 4K HDR10 cinema and bit-perfect WASAPI music player for Windows 11.</h3>
<p>Crafted in pure <b>Rust 2024</b> with <b>Zed GPUI</b> and <code>libmpv (vo=gpu-next)</code> · <b>100% ad-free · zero telemetry · <code>0.0%</code> idle UI CPU</b></p>

<p>
  <a href="https://github.com/dyucode/Saker/releases/download/v1.0.0/Saker-Setup-1.0.0-x64.exe"><img src="assets/readme/cta-installer.svg" alt="Download Windows Installer v1.0.0" height="60" /></a>&nbsp;&nbsp;<a href="https://github.com/dyucode/Saker/releases/download/v1.0.0/Saker-Portable-1.0.0-x64.zip"><img src="assets/readme/cta-portable.svg" alt="Download Portable Archive v1.0.0" height="60" /></a>
</p>

<p>
  <a href="#why-saker">Why Saker</a> ·
  <a href="#product-showcase">Showcase</a> ·
  <a href="#benchmarks--competitor-comparison">Benchmarks</a> ·
  <a href="#two-plane-zero-wakeup-architecture">Architecture</a> ·
  <a href="#keyboard-shortcuts">Shortcuts</a> ·
  <a href="#roadmap">Roadmap</a> ·
  <a href="#building-from-source">Building</a> ·
  <a href="docs/README.zh-CN.md"><b>简体中文</b></a>
</p>

</div>

---

## Why Saker?

macOS users have long enjoyed **IINA** — a modern media player that disappears behind your media. On Windows, players have traditionally split between dense legacy Win32 interfaces with hundreds of nested dialogs, heavy `.NET` / XAML shells, or 250 MB+ web wrappers. **Saker 1.0** brings a calm, optical-grade native player to Windows:

<p align="center">
  <img src="assets/readme/why-saker-bento.svg" alt="Why Saker — 0 Wakeups/sec, Cinema & Hi-Fi Dual Stage, 6.3 MB Safety-Critical Rust" width="100%" />
</p>

---

## Product Showcase

<p align="center">
  <a href="assets/screenshots/saker-cinema-hdr.png"><img src="assets/readme/card-cinema-hdr.png" alt="4K HDR10 Cinema & Stats for Nerds" width="49%" /></a>&nbsp;<a href="assets/screenshots/saker-music.png"><img src="assets/readme/card-music-stage.png" alt="Immersive WASAPI Lossless Music Stage" width="49%" /></a>
</p>
<p align="center">
  <a href="assets/screenshots/saker-welcome.png"><img src="assets/readme/card-welcome.png" alt="Minimal Welcome & Instant Resume" width="49%" /></a>&nbsp;<a href="assets/screenshots/saker-about.png"><img src="assets/readme/card-preferences.png" alt="Preferences, Localization & Native Updater" width="49%" /></a>
</p>

> [!TIP]
> **Click any showcase card above** to inspect the raw full-resolution `v1.0.0` Windows 11 HiDPI capture. Every screenshot is captured live from `saker.exe` using Creative Commons / Public Domain media (*Tears of Steel* [CC-BY] & Chopin *Nocturne Op. 9 No. 2*).

### Key Capabilities

- **Silky zero-snapback timeline** — 1:1 pointer-locked scrub thumb at full display refresh rate, coalesced decoder preview seeks, and zero backward jump on release.
- **Drag-anywhere window & Picture-in-Picture (`P`)** — move the player or the always-on-top `480×270` PiP mini window smoothly from any video canvas pixel; double-click to toggle fullscreen or restore PiP.
- **High-density Stats for Nerds (`I`)** — real-time stream bitrate, disk/network read activity, and buffer-health area graphs alongside codec, `bt.2020 / pq` HDR10 state, frame drops, and A-V sync offset.
- **OS-aware localization** — defaults to **English** worldwide and **Simplified Chinese** automatically on `zh-CN` / `zh-Hans` Windows systems, with instant live switching in Preferences (`Ctrl+,`).

---

## Benchmarks & Competitor Comparison

*Measured on Windows 11 24H2 during 4K60 10-bit HEVC HDR10 playback:*

<p align="center">
  <img src="assets/readme/benchmarks-comparison.svg" alt="Saker 1.0 vs IINA, Screenbox, mpv.net, and VLC / PotPlayer" width="100%" />
</p>

---

## Two-Plane Zero-Wakeup Architecture

<p align="center">
  <img src="assets/readme/two-plane-architecture.svg" alt="Saker Two-Plane Zero-Wakeup Architecture Diagram" width="100%" />
</p>

- **Plane A (`SakerVideoBackdrop`)**: Hosts `libmpv` `vo=gpu-next` (`libplacebo`) with `hwdec=d3d11va`, `d3d11-flip=yes`, `d3d11-output-csp=auto` HDR10 passthrough, and a persistent GPU shader cache under `%LOCALAPPDATA%\Saker\gpu-cache`.
- **Plane B (`Zed GPUI` DirectComposition Overlay)**: Renders translucent obsidian-glass controls, live telemetry area charts, and `tabular-nums` typography at full monitor refresh rate when active, then drops completely to `0 Hz` (`0 wakeups/sec`) once hidden—preserving Windows Hardware Independent Flip / MPO in fullscreen.

---

## Installation

<p align="center">
  <a href="https://github.com/dyucode/Saker/releases/download/v1.0.0/Saker-Setup-1.0.0-x64.exe"><img src="assets/readme/cta-installer.svg" alt="Download Windows Installer v1.0.0" height="58" /></a>&nbsp;&nbsp;<a href="https://github.com/dyucode/Saker/releases/download/v1.0.0/Saker-Portable-1.0.0-x64.zip"><img src="assets/readme/cta-portable.svg" alt="Download Portable Archive v1.0.0" height="58" /></a>
</p>

- **Standard Desktop Install (`Saker-Setup-1.0.0-x64.exe`)** — Per-user setup under `%LOCALAPPDATA%\Programs\Saker` (no UAC prompt required). Optionally registers 24 video/audio formats and integrates with Windows 11 Default Apps.
- **Portable Archive (`Saker-Portable-1.0.0-x64.zip`)** — Zero registry writes; extract and run `saker.exe` anywhere alongside `libmpv-2.dll`.
- **Verify Checksums** — Compare against [`SHA256SUMS.txt`](https://github.com/dyucode/Saker/releases/download/v1.0.0/SHA256SUMS.txt) on [GitHub Releases](https://github.com/dyucode/Saker/releases/latest):
  ```powershell
  Get-FileHash .\Saker-Setup-1.0.0-x64.exe -Algorithm SHA256
  ```

**System Requirements:** Windows 10 (1809+) or Windows 11 (64-bit x64) with a Direct3D 11 compatible GPU.

---

## Keyboard Shortcuts

<p align="center">
  <img src="assets/readme/keyboard-shortcuts.svg" alt="Saker Keyboard Shortcuts" width="100%" />
</p>

---

## Roadmap

### Shipped & Staged Milestones (Verified on Real x64, Windows ARM64 & Apple Silicon Hardware)

- [x] **`v1.1` — Pure-Rust Core, Single-HWND DirectComposition & Microsoft Store**: Hardware D3D11VA seekbar hover thumbnails (`< 0.4 ms`), Pure-Rust audio/video fast-lane, WASAPI IEC-61937 bitstream capability probing & Bluetooth hot-plug self-healing, subtitle vertical position (`Alt+↑/↓` + black-bar preset), and Microsoft Store MSIX packaging.
- [x] **`v1.2` — Audiophile Music Suite & Pro Cinema Controls**: 32-tap Kaiser-Windowed Sinc resampler, ReplayGain 2.0 + soft peak limiter, 0-sample cross-track Gapless + Play-Next Queue, native `.cue` (UTF-8/GBK), Pure-Rust DSD64/128/256 (`.dsf`/`.dff`), 64-bit 10-band PEQ + AutoEQ `.txt`, Bauer Crossfeed, 24-band Darkroom FFT Spectrum & VU, bilingual synced lyrics, `Ctrl+K` Lightning Library; plus Auto-Next Episode, `Shift+N` Skip Intro, bilingual dual subtitles (`secondary-sid`), subtitle delay UI, Video Color EQ, and `Ctrl+Wheel` GPU zoom.
- [x] **`v1.3` — Native Windows ARM64 (`aarch64-pc-windows-msvc`)**: Hand-tuned **ARM64 NEON** SIMD for Kaiser Sinc, WSOLA speed, and bulk gain; arch-aware SHA-256 updater; verified on real `windows-11-arm` silicon.
- [x] **`v1.4` — Native macOS Apple Silicon (`aarch64-apple-darwin`)**: Metal GPUI UI, Apple `VideoToolbox` hardware decode, `CoreAudio`, ARM64 NEON DSP, and native `Saker.app` + `.dmg` bundle; verified on real `macos-15` M-series silicon.

### Future Release Direction (`v1.5+`)

- [ ] **`v1.5` — Native macOS CoreAudio Pure-Rust Hi-Fi & System Media Integration**: Direct CoreAudio HAL / `AudioQueue` bit-perfect output for `RustAudioEngine` on Apple Silicon (enabling full PEQ, Crossfeed, DSD & FFT Spectrum natively on macOS), plus Windows **SMTC** and macOS **Now Playing / Media Keys** lock-screen artwork.
- [ ] **`v1.6` — NAS / SMB / WebDAV & Media Server Integration**: Built-in zero-copy library browser and instant playback for local NAS (SMB/WebDAV) and Jellyfin / Emby / Plex media servers with cross-device resume sync.
- [ ] **`v1.7` — Power-User Video & Shader Pipeline**: Drop-in `mpv.conf` & one-click GLSL shader presets (Anime4K / FSRCNNX / KrigBilateral), enhanced Dolby Vision Profile 5/8 tone-mapping, and visual chapter thumbnail strip.
- [ ] **`v2.0` — Official Package Managers, Code Signing & Linux Wayland**: Automated **WinGet**, **Scoop**, and **Homebrew Cask** distribution, Apple Developer ID notarization + SignPath OSS Windows signing, and a native **Linux Wayland (Vulkan + PipeWire)** port.

---

## Building from Source

```powershell
# 1. Fetch libmpv-2.dll (win-x64)
.\scripts\fetch-libmpv.ps1

# 2. Strict static analysis & unit tests (MISRA-inspired lint gate: zero warnings permitted)
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

# 3. Build Fat-LTO native release binary (target\release\saker.exe)
cargo build --release

# 4. Package Windows Installer + Portable ZIP + SHA256SUMS (dist\)
.\scripts\build-installer.ps1 -Version 1.0.0
```

## Design & Engineering Specifications

- **Frozen Design System (`v1.0`)**: [docs/DESIGN_SYSTEM_V1.md](docs/DESIGN_SYSTEM_V1.md) — *"Darkroom Optical · Zero-Presence Cinema"* (`#080A0F` → `#141822` obsidian scale, `#FFB547` Cinema Amber accent, Segoe UI Variable `tabular-nums`).
- **Brand & Icon Guidelines**: [assets/brand/BRAND_DESIGN_SYSTEM.md](assets/brand/BRAND_DESIGN_SYSTEM.md)
- **Rust Coding & Safety Guidelines**: [docs/RUST_CODING_GUIDELINES.md](docs/RUST_CODING_GUIDELINES.md)

## License

[GPL-3.0](LICENSE) · Third-party notices & source attribution: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) · Powered by [`libmpv`](https://mpv.io/) and [Zed GPUI](https://www.gpui.rs/).
