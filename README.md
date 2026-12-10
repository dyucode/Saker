<div align="center">

<img src="assets/brand/saker-hero-banner.png" alt="Saker 1.0 — Zero-Wakeup 4K HDR10 Cinema & Bit-Perfect WASAPI Music Player" width="100%" />

# Saker

### Zero-wakeup 4K HDR10 cinema and bit-perfect WASAPI music player for Windows 11.
Built in pure **Rust 2024** with **Zed GPUI** and **`libmpv` (`vo=gpu-next`)**.

[![Release](https://img.shields.io/github/v/release/dyucode/Saker?style=flat-square&color=FFB547&labelColor=141822)](https://github.com/dyucode/Saker/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/ci.yml?style=flat-square&label=clippy%20strict&color=238636&labelColor=141822)](https://github.com/dyucode/Saker/actions)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-1f6feb?style=flat-square&labelColor=141822)](#installation)
[![Binary](https://img.shields.io/badge/binary-6.3%20MB%20native-34D399?style=flat-square&labelColor=141822)](#how-saker-compares)
[![License](https://img.shields.io/badge/license-GPL--3.0-22C55E?style=flat-square&labelColor=141822)](LICENSE)

**100% ad-free · zero telemetry · `0.0%` idle UI CPU (`0 wakeups/sec`) when controls auto-hide**

[Download](#installation) · [Screenshots](#screenshots) · [Why Saker](#why-saker) · [Comparison](#how-saker-compares) · [Architecture](#two-plane-zero-wakeup-architecture) · [Shortcuts](#keyboard-shortcuts) · [Roadmap](#roadmap) · [Building](#building-from-source)

</div>

---

## Why Saker?

macOS users have long enjoyed **IINA** — a modern media player that gets out of the way. On Windows, media players have traditionally split between dense legacy Win32 interfaces with hundreds of nested menus, `.NET` / WinUI wrappers, or 250 MB+ web runtimes. **Saker 1.0** brings a calm, optical-grade native player to Windows:

1. **True zero-wakeup playback (`0.0%` idle UI CPU)** — Once the floating glass controls auto-hide after `2.5 s`, Saker stops all UI timers and parks on an async channel (`0 wakeups/sec`) while `libmpv` presents hardware-decoded `d3d11va` frames directly through a flip-model swapchain.
2. **Cinema & audiophile dual stage** — Lazy engine loading keeps the welcome window instant (`< 45 ms`). Video files launch into a borderless 4K HDR10 cinema stage; audio files (`FLAC`, `MP3`, `WAV`, `Opus`, `M4A` …) morph into an immersive centered album-art stage with `< 0.5 ms` header-only cover extraction and **WASAPI Exclusive** bit-perfect audio passthrough.
3. **Safety-critical Rust discipline** — Compiled to a single **`6.3 MB`** Fat-LTO native executable with zero ads and zero telemetry, guarded by a MISRA-inspired lint gate (`unwrap_used`, `expect_used`, and `panic` denied crate-wide; every `unsafe` FFI boundary documented). See [docs/RUST_CODING_GUIDELINES.md](docs/RUST_CODING_GUIDELINES.md).

---

## Screenshots

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/screenshots/saker-cinema-hdr.png" alt="Saker 1.0 — 4K HDR10 Cinema Stage & Stats for Nerds" width="100%" />
      <p align="center"><b>4K HDR10 Cinema &amp; Stats for Nerds (<code>I</code>)</b><br/><sub><code>vo=gpu-next</code> · <code>d3d11va</code> zero-copy · live bitrate, read &amp; buffer graphs</sub></p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/screenshots/saker-music.png" alt="Saker 1.0 — Immersive WASAPI Lossless Music Stage" width="100%" />
      <p align="center"><b>Immersive Lossless Music Stage</b><br/><sub>Centered darkroom layout · instant ID3v2/FLAC cover · WASAPI Exclusive</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/screenshots/saker-welcome.png" alt="Saker 1.0 — Minimal Welcome & Instant Resume" width="100%" />
      <p align="center"><b>Minimal Welcome &amp; One-Click Resume</b><br/><sub><code>&lt; 45 ms</code> cold start · local files, <code>\\NAS</code> shares &amp; network streams</sub></p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/screenshots/saker-about.png" alt="Saker 1.0 — Preferences, Localization & Native Updater" width="100%" />
      <p align="center"><b>Preferences, OS-Aware Localization &amp; Updater</b><br/><sub>English default (auto <code>zh-CN</code> on Simplified Chinese OS) · WinHTTP release check</sub></p>
    </td>
  </tr>
</table>

---

## Features

- **Minimal IINA-inspired welcome** — one-click *Resume* banner plus a clean recent-files history supporting local paths, `\\NAS` SMB shares, and `http(s)` / `rtsp` streams (with automatic GBK/UTF-8 legacy metadata healing).
- **Floating obsidian-glass HUD** — translucent DirectComposition controls for volume, transport, chapters/playlist drawer, subtitle/audio track & speed popover, Picture-in-Picture, and fullscreen.
- **Silky zero-snapback seeking** — pointer-locked 1:1 scrub thumb at full monitor refresh rate, coalesced decoder preview seeks, and zero backward jump on release.
- **Drag-anywhere window & Picture-in-Picture (`P`)** — drag the player or the always-on-top `480×270` PiP mini window smoothly from any video canvas pixel; double-click to toggle fullscreen or restore PiP.
- **Stats for Nerds (`I`)** — real-time stream bitrate, disk/network read activity, and buffer-health area charts alongside codec, `bt.2020 / pq` HDR telemetry, frame drops, and A-V sync offset.
- **Smart localization** — defaults to **English** worldwide and **Simplified Chinese** automatically on `zh-CN` / `zh-Hans` Windows systems, with instant live switching in Preferences (`Ctrl+,`).
- **Built-in update check** — lightweight native `winhttp.dll` check against GitHub Releases without bundling OpenSSL or WebView2.

---

## How Saker Compares

| Dimension | **Saker 1.0** | **IINA** | **Screenbox** | **mpv.net** | **VLC / PotPlayer** |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Platform** | **Windows 10 / 11 (x64)** | macOS only | Windows 10 / 11 | Windows 10 / 11 | Windows / Cross-platform |
| **UI Stack** | **Rust 2024 + Zed GPUI (D3D11)** | Swift + AppKit | C# + WinUI 3 (UWP/WinAppSDK) | C# + WinForms / WPF | C / C++ Win32 / Qt |
| **Media Engine** | **`libmpv` (`vo=gpu-next` · `libplacebo`)** | `libmpv` | `LibVLCSharp` (`libvlc`) | `libmpv` | `libvlc` / Proprietary DirectShow |
| **Idle UI CPU (HUD Hidden)** | **`0.0%` (`0 wakeups/sec`)** | Low (CoreAnimation) | Low–Moderate (XAML compositor) | Low | `0.3% – 1.2%` (timer polling) |
| **4K HDR10 & Audio Path** | **D3D11 Flip HDR10 + WASAPI Exclusive** | Metal EDR + CoreAudio | LibVLC D3D11 + WASAPI Shared | `gpu` / `gpu-next` + WASAPI | Manual renderer & audio setup |
| **Dedicated Music Stage** | **Yes (centered cover + Hi-Res badge)** | Music Mini-Window | Yes (WinUI Fluent queue) | Video window / OSC | Skinned / legacy playlist |
| **Core App Binary** | **`6.3 MB` (`saker.exe`, zero runtime)** | ~65 MB `.app` | ~85 MB MSIX + WinAppSDK | ~15 MB + `.NET` runtime | 45 – 130 MB install |
| **Best Suited For** | **Minimal, zero-overhead 4K HDR & Hi-Fi playback on Windows** | Native macOS playback | Microsoft Store / Xbox Fluent UX | Heavy `mpv.conf` & Lua scripting | Legacy DVDs, capture cards, 100+ settings |

---

## Installation

Download the latest release from [**GitHub Releases**](https://github.com/dyucode/Saker/releases/latest):

| Package | Description |
| :--- | :--- |
| **`Saker-Setup-1.0.0-x64.exe`** | **Recommended Windows Installer** — Per-user setup under `%LOCALAPPDATA%\Programs\Saker` (no UAC prompt required). Optionally registers 24 video/audio formats and Windows 11 Default Apps. |
| **`Saker-Portable-1.0.0-x64.zip`** | **Portable Archive** — Zero registry writes. Extract and run `saker.exe` directly alongside `libmpv-2.dll`. |
| **`SHA256SUMS.txt`** | Cryptographic SHA-256 checksums (`Get-FileHash .\Saker-Setup-1.0.0-x64.exe -Algorithm SHA256`). |

**System Requirements:** Windows 10 (1809+) or Windows 11 (64-bit x64) with a Direct3D 11 capable GPU.

---

## Two-Plane Zero-Wakeup Architecture

```text
Plane A · Zero-Copy Media SwapChain (0% UI Thread Involvement)
  NVMe / Stream ──▶ libmpv Demux ──▶ D3D11VA Hardware Decode ──▶ libplacebo (vo=gpu-next) ──▶ D3D11 Flip / HDR10 Passthrough

Plane B · Event-Driven DirectComposition Glass HUD (Zed GPUI 0.2.2)
  mpv Event Thread (MMCSS "Playback") ──▶ Lock-Free Atomics ──▶ Async Channel Wake ──▶ GPUI D3D11 Transparent SwapChain (0 Hz idle)
```

- **Plane A (`SakerVideoBackdrop`)**: Hosts `libmpv` `vo=gpu-next` with `hwdec=d3d11va`, `d3d11-flip=yes`, `d3d11-output-csp=auto` HDR10 passthrough, and a persistent GPU shader cache under `%LOCALAPPDATA%\Saker\gpu-cache`.
- **Plane B (`Zed GPUI` DirectComposition Overlay)**: Renders translucent glass controls, live sparklines, and typography at display refresh rate when active, then drops completely to `0 Hz` (`0 wakeups/sec`) once hidden—preserving Windows Hardware Independent Flip / MPO in fullscreen.

---

## Keyboard Shortcuts

| Action | Shortcut |
| :--- | :--- |
| Play / Pause | `Space` (or click video) |
| Move Window / PiP | Drag top bar or press-and-drag anywhere on the video canvas |
| Fullscreen / Exit | `F` / `Enter` / Double-Click (`Esc` to exit) |
| Seek Backward / Forward | `←` / `→` (`±10 s`, hold `Shift` for `±30 s`) |
| Volume / Mute | `↑` / `↓` / Mouse Wheel (`±5 %`) / `M` |
| Stats for Nerds Telemetry | `I` (or right-click context menu) |
| Picture-in-Picture | `P` |
| Cinema HQ Upscaling (EWA Lanczos + Deband) | `Q` |
| Display-Resample High-Refresh Sync | `R` |
| WASAPI Exclusive Bit-Perfect Audio | `E` |
| Playback Speed | `[` / `]` / `Backspace` (reset to `1.0×`) |
| Frame Step Backward / Forward | `,` / `.` |
| Cycle Audio / Subtitle Track | `A` / `V` |
| Save Screenshot (`Pictures\Saker`) | `S` |
| Open File / Open URL | `O` / `Ctrl+U` (`Ctrl+V` smart paste) |
| Preferences | `Ctrl+,` |

---

## Roadmap

Saker 1.0 focuses on rock-solid core playback, zero idle overhead, and minimal optical UI. Planned post-1.0 enhancements:

- [ ] **User `mpv.conf` & Custom GLSL Shaders (`v1.1`)** — Drop-in `%LOCALAPPDATA%\Saker\mpv.conf` and real-time shader presets (e.g., Anime4K / FSRCNNX) for power users coming from `mpv.net`.
- [ ] **Windows System Media Transport Controls (`SMTC`, `v1.1`)** — Hardware media key integration and Windows 11 lock-screen / volume-flyout album artwork.
- [ ] **Seekbar Thumbnail Previews (`v1.2`)** — Background hardware-accelerated hover thumbnails on the timeline without affecting main playback decode.
- [ ] **WinGet & Scoop Official Manifests (`v1.0+`)** — Automated submissions to `microsoft/winget-pkgs` and `ScoopInstaller/Extras` + OSS Authenticode signing.

---

## Building from Source

```powershell
# 1. Fetch libmpv-2.dll (win-x64)
.\scripts\fetch-libmpv.ps1

# 2. Strict static analysis & unit tests (zero warnings permitted)
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

# 3. Fat-LTO release binary (target\release\saker.exe)
cargo build --release

# 4. Build Windows Installer + Portable ZIP + SHA256SUMS (dist\)
.\scripts\build-installer.ps1 -Version 1.0.0
```

## Design & Brand

Saker follows a frozen **"Darkroom Optical · Zero-Presence Cinema"** design system: an obsidian-slate surface scale (`#080A0F` → `#141822`) with a single Cinema Amber (`#FFB547`) accent, Segoe UI Variable typography with `tabular-nums`, and controls that vanish the moment you stop interacting.

- Design System Specification: [docs/DESIGN_SYSTEM_V1.md](docs/DESIGN_SYSTEM_V1.md)
- Brand & Icon Guidelines: [assets/brand/BRAND_DESIGN_SYSTEM.md](assets/brand/BRAND_DESIGN_SYSTEM.md)
- Rust Coding & Safety Guidelines: [docs/RUST_CODING_GUIDELINES.md](docs/RUST_CODING_GUIDELINES.md)

> Screenshots and promotional materials feature only Creative Commons / public-domain works (Blender Foundation's *Tears of Steel* [CC-BY] and Chopin's *Nocturne Op. 9 No. 2*).

## License

[GPL-3.0](LICENSE) · Third-party notices & source attribution: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) · Powered by [`libmpv`](https://mpv.io/) and [Zed GPUI](https://www.gpui.rs/).
