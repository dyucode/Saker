<div align="center">

<img src="assets/brand/saker-hero-banner.png" alt="Saker — Zero-Wakeup Native Cinema Player" width="100%" />

# Saker

### Zero-Wakeup, Zero-Copy 4K HDR Native Cinema Player built with **Rust**, **Zed GPUI**, and **`libmpv` (`vo=gpu-next`)**

[![Language](https://img.shields.io/badge/Language-Rust%202024-FFB547?style=flat-square&logo=rust&logoColor=1F1300)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-Zed%20GPUI%200.2-0E121B?style=flat-square)](https://www.gpui.rs/)
[![Engine](https://img.shields.io/badge/Engine-libmpv%20gpu--next-141822?style=flat-square)](https://mpv.io/)
[![Binary](https://img.shields.io/badge/Binary-~5.5%20MB%20Native-34D399?style=flat-square)](#)
[![License](https://img.shields.io/badge/License-GPL--3.0-22C55E?style=flat-square)](LICENSE)

**100% Ad-Free · Zero Telemetry · 0.0% UI CPU in Immersive MPO Mode · True 4K HDR10 Zero-Copy**

</div>

---

## Performance-First Architecture

- **True Zero-Copy GPU Pipeline**: Native `libmpv` `vo=gpu-next` (`libplacebo`) + `hwdec=d3d11va` + `d3d11-flip=yes` + native HDR10 passthrough (`d3d11-output-csp=auto`) + persistent GPU shader cache.
- **0-Wakeups/sec Hardware MPO Pass-Through**: When overlays auto-hide after `2.4s`, Saker shrinks GPUI's DWM region to `1×1 px` (preserving Taskbar & keyboard focus) and parks its async UI task on `async_channel::recv().await` — zero timers, zero repaints, allowing Windows DWM to promote video straight to Hardware MPO direct scanout.
- **Lock-Free & MMCSS Real-Time Scheduling**: Hot playback state uses lock-free atomics; event thread registers with Windows MMCSS (`Playback`) and enables `video-sync=display-resample` for jitter-free high-refresh-rate cadence.
- **MISRA-Equivalent Rust Quality Gate**: Strict `Cargo.toml` `[lints]` (`unwrap_used = "deny"`, `expect_used = "deny"`, `undocumented_unsafe_blocks = "deny"`, `clippy::perf = "deny"`). See [docs/RUST_CODING_GUIDELINES.md](docs/RUST_CODING_GUIDELINES.md) and [docs/DESIGN_SYSTEM_V1.md](docs/DESIGN_SYSTEM_V1.md).

---

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Space` | Play / Pause |
| `←` / `→` | Fast Keyframe Seek `-5s` / `+5s` (`Shift` for `±30s`) |
| `↑` / `↓` or Wheel | Volume `±5%` (up to 150%) |
| `M` | Mute / Unmute |
| `I` | Toggle Optical `Stats for Nerds` |
| `P` | Toggle Picture-in-Picture (Always-on-Top) |
| `F` / `Enter` / Double-Click | Fullscreen (`Esc` to exit) |
| `Q` | Toggle `Fast Zero-Copy` ↔ `Cinema HQ` |
| `R` | Toggle `display-resample` ↔ `audio` sync |
| `E` | Toggle `WASAPI Exclusive` bit-perfect audio |
| `[` / `]` / `Backspace` | Decrease / Increase / Reset Speed |
| `,` / `.` | Previous / Next Frame |
| `A` / `V` | Cycle Audio / Subtitle Track |
| `S` | Save Screenshot (`Pictures\Saker`) |
| `O` / `Ctrl+V` | Open Local File / Play Clipboard URL |

---

## Build & Static Analysis

```powershell
# 1. Fetch libmpv-2.dll
.\scripts\fetch-libmpv.ps1

# 2. Run MISRA-equivalent Rust static analysis gate (zero warnings allowed)
cargo clippy --all-targets -- -D warnings

# 3. Build ultra-slim Release binary (target\release\saker.exe)
cargo build --release
```

## License

GPL-3.0 ([LICENSE](LICENSE)) · Third-Party Notices & Source Attribution ([THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)) · Powered by [`libmpv`](https://mpv.io/)
