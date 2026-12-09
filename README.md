<div align="center">

<img src="assets/brand/saker-hero-banner.png" alt="Saker — Zero-Wakeup Native Cinema Player" width="100%" />

# Saker

### Zero-wakeup 4K HDR10 cinema and bit-perfect WASAPI music player for Windows 11.
Built in pure **Rust 2024** with **Zed GPUI** and **`libmpv` (`vo=gpu-next`)**.

[![Release](https://img.shields.io/github/v/release/dyucode/Saker?style=flat-square&color=FFB547&labelColor=141822)](https://github.com/dyucode/Saker/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-1f6feb?style=flat-square&labelColor=141822)](#installation)
[![Language](https://img.shields.io/badge/Rust-2024-FFB547?style=flat-square&labelColor=141822)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-Zed%20GPUI%200.2-0E121B?style=flat-square&labelColor=141822)](https://www.gpui.rs/)
[![License](https://img.shields.io/badge/license-GPL--3.0-22C55E?style=flat-square&labelColor=141822)](LICENSE)

**100% ad-free · zero telemetry · 0.0% idle UI CPU when controls auto-hide**

[Download](https://github.com/dyucode/Saker/releases/latest) · [Why Saker](#why-saker) · [Architecture](#two-plane-zero-wakeup-architecture) · [Shortcuts](#keyboard-shortcuts) · [Building](#building-from-source) · [Design System](docs/DESIGN_SYSTEM_V1.md)

</div>

---

## Why Saker?

macOS users have long enjoyed **IINA** — a modern media player that stays out of the way. On Windows, players tend to split between dense legacy interfaces and heavy web-runtime wrappers. **Saker 1.0** brings a calm, optical-grade native player to Windows:

1. **True zero-wakeup playback** — Once the floating glass controls auto-hide after `2.5 s`, Saker stops all UI timers and parks on an async channel (`0 wakeups/sec`) while `libmpv` presents hardware-decoded `d3d11va` frames directly.
2. **Cinema & audiophile dual stage** — Lazy engine loading keeps the welcome window instant. Video files open into a borderless 4K HDR10 cinema stage; audio files (`FLAC`, `MP3`, `WAV`, `Opus`, `M4A` …) open into an immersive centered album-art stage with optional **WASAPI Exclusive** bit-perfect output.
3. **Safety-critical Rust discipline** — A single Fat-LTO native executable with zero ads and zero telemetry, guarded by a MISRA-inspired lint gate (`unwrap_used`, `expect_used`, `panic` denied; every `unsafe` block documented). See [docs/RUST_CODING_GUIDELINES.md](docs/RUST_CODING_GUIDELINES.md).

## Features

- **Minimal IINA-style welcome** — one-click *Resume* plus a clean recent-files list (local files, `\\NAS` shares and `http(s)`/`rtsp` URLs).
- **Floating obsidian-glass controls** — volume, transport, chapters/playlist drawer, subtitle/audio track & speed popover, Picture-in-Picture and fullscreen.
- **Silky seeking** — the seek thumb follows the pointer at full display refresh rate, decoder preview seeks are coalesced, and the bar never snaps back on release.
- **Picture-in-Picture** — always-on-top `480×270` mini player; drag it anywhere by the video itself, double-click to restore.
- **Stats for Nerds (`I`)** — live stream bitrate, read activity and buffer-health graphs plus codec, color, frame-drop and A-V sync telemetry.
- **Smart localization** — English by default, Simplified Chinese automatically on `zh-CN`/`zh-Hans` Windows; switch live in Preferences.
- **Built-in update check** — native WinHTTP query against GitHub Releases, no extra TLS dependencies.

## Installation

Download **`Saker-Setup-1.0.0-x64.exe`** from the [latest release](https://github.com/dyucode/Saker/releases/latest).

- Per-user install (no UAC prompt) under `%LOCALAPPDATA%\Programs\Saker`.
- Optionally registers common video/audio formats and Saker as a Windows Default App.
- Ships `LICENSE` and `THIRD_PARTY_NOTICES.md` next to the executable.

**Requirements:** Windows 10 / 11 x64 with a Direct3D 11 capable GPU.

## Two-Plane Zero-Wakeup Architecture

- **Plane A — zero-copy media swapchain:** `libmpv` `vo=gpu-next` (`libplacebo`) + `hwdec=d3d11va` + `d3d11-flip=yes` + `d3d11-output-csp=auto` HDR10 passthrough + persistent GPU shader cache, hosted in a borderless backdrop window.
- **Plane B — event-driven DirectComposition glass HUD:** Zed GPUI `0.2.2` transparent Direct3D 11 overlay, woken strictly through lock-free atomics from an MMCSS `"Playback"` real-time event thread.

## Keyboard Shortcuts

| Action | Shortcut |
| :--- | :--- |
| Play / Pause | `Space` (or click the video) |
| Move the window | Drag the title bar or press-and-drag the video |
| Fullscreen / Exit | `F` / `Enter` / double-click (`Esc` to exit) |
| Seek backward / forward | `←` / `→` (`±10 s`, hold `Shift` for `±30 s`) |
| Volume / Mute | `↑` / `↓` / mouse wheel (`±5 %`) / `M` |
| Stats for Nerds | `I` (or right-click menu) |
| Picture-in-Picture | `P` |
| Cinema HQ upscaling (Lanczos + deband) | `Q` |
| Display-resample high-refresh sync | `R` |
| WASAPI Exclusive bit-perfect audio | `E` |
| Playback speed | `[` / `]` / `Backspace` (reset to `1.0×`) |
| Frame step backward / forward | `,` / `.` |
| Cycle audio / subtitle track | `A` / `V` |
| Save screenshot (`Pictures\Saker`) | `S` |
| Open file / Open URL | `O` / `Ctrl+U` (`Ctrl+V` smart paste) |
| Preferences | `Ctrl+,` |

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

# 4. Optional: Windows installer (dist\Saker-Setup-<version>-x64.exe)
.\scripts\build-installer.ps1 -Version 1.0.0
```

## Design & Brand

Saker follows a frozen **"Darkroom Optical · Zero-Presence Cinema"** design system: an obsidian-slate surface scale with a single Cinema Amber (`#FFB547`) accent, Segoe UI Variable typography with tabular numerals, and controls that disappear the moment you stop interacting. Full specification: [docs/DESIGN_SYSTEM_V1.md](docs/DESIGN_SYSTEM_V1.md) · brand assets: [assets/brand](assets/brand/BRAND_DESIGN_SYSTEM.md).

> Screenshots and banners use only Creative Commons / public-domain media titles (e.g. Blender Foundation's *Tears of Steel*).

## License

[GPL-3.0](LICENSE) · Third-party notices & source attribution: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) · Powered by [`libmpv`](https://mpv.io/) and [Zed GPUI](https://www.gpui.rs/).
