<div align="center">

<img src="assets/brand/saker-icon.png" alt="Saker" width="52" height="52">

# Saker for Mac

**Built natively for Apple Silicon.**  
Swift & AppKit interface, VideoToolbox Metal EDR playback, and a Rust ARM64 NEON CoreAudio engine.

[Windows](https://github.com/dyucode/Saker) · [Linux · Jetson](https://github.com/dyucode/Saker/tree/linux) · **macOS** (this branch) · [Releases](https://github.com/dyucode/Saker/releases) · [CI & Tests](https://github.com/dyucode/Saker/actions/workflows/ci.yml?query=branch%3Amacos-native)

<br/>

<img src="assets/readme/showcase-macos-hero.png" alt="Saker for Mac — Apple Silicon Swift and AppKit window, Metal EDR HDR10 playback, and darkroom HUD" width="100%">

<sub>Interface visualization ([media & credits](docs/SHOWCASE_CREDITS.md)). Measured Apple M2 Pro benchmarks are listed below.</sub>

</div>

---

## Designed for macOS.

- **Native Swift & AppKit window.** Uses macOS window controls, multi-touch trackpad gesture scrubbing, anti-snapback timeline seeking, and active-only monochrome `HDR10` / `Dolby Vision` format badges that fade completely out of the frame when idle.
- **VideoToolbox & Metal EDR hardware playback.** Decodes 4K and 8K 10-bit HEVC in hardware via Apple's `AVSampleBufferDisplayLayer` zero-copy path and `libmpv` (`macvk` / Metal EDR), keeping NAS track probing and property updates off the main thread.
- **On-canvas subtitles & series memory.** Drag subtitles directly on the live video with magnetic 2.39:1 black-bar snapping (`⌥ Option + Pinch/Scroll` to resize). Advancing from `S01E01` to `S01E02` carries over audio language, Simplified/Traditional Chinese subtitle choice, and subtitle delay while filtering recognized commentary tracks — verified across 20-round restart persistence tests.

---

## Rust ARM64 NEON & CoreAudio HAL.

<img src="assets/readme/showcase-macos-music.png" alt="Saker for Mac Listening Stage — Rust ARM64 NEON audio core with CoreAudio HAL exclusive output and synced bilingual lyrics" width="100%">

- **Static `libsaker_core.a` audio core.** Linked directly into Swift over C-FFI for `FLAC`, `ALAC`, `WAV`, `AIFF`, `DSD64/128/256` (hardware 24-bit DoP v1.1), and `.cue` album playback on a dedicated audio thread (`0.0` UI wakeups/s when idle).
- **CoreAudio HAL exclusive mode (Hog Mode).** Switches supported external USB DACs to match lossless source sample rates and preserve ultrasonic bandwidth.
- **10-band 64-bit Parametric EQ.** Live per-band biquad control, Harman Reference target, `AutoEQ` `.txt` profile import, Bauer Crossfeed, and synced bilingual `.lrc` lyrics.

---

## Measured on Apple M2 Pro

Test configuration: **Apple M2 Pro (16 GB)** · Liquid Retina XDR display · macOS · SMB NAS streaming.

<img src="assets/readme/macos/benchmarks-keynote.svg" alt="Saker for Mac vs IINA and mpv CPU and memory usage measured on Apple M2 Pro 16 GB over SMB NAS" width="100%">

| Workload | Active Engine Path | Saker for Mac | IINA | Difference vs. IINA |
| :--- | :--- | ---: | ---: | :--- |
| **70.85 GiB 4K HDR10 TrueHD 7.1 MKV** (SMB NAS) | `AVSampleBufferDisplayLayer` | **`6.45% CPU` · `140.8 MB`** | `18.77% CPU` · `820 MB` | `65.6%` lower CPU · `82.8%` less RAM |
| **8K30 10-bit HEVC (80 Mbps) + AC-3 5.1** | `AVSampleBufferDisplayLayer` | **`15.4% CPU` · `613 MB`** | — | Hardware VideoToolbox 8K30 |
| **4K HEVC MP4** | Apple `AVFoundation` | **`3.20% CPU` · `34 MB`** | `9.95% CPU` · `629 MB` | `67.8%` lower CPU · `94.6%` less RAM |
| **NAS Lossless FLAC** | Rust NEON · CoreAudio AUHAL | **`1.65% CPU` · `40 MB` · `0.0 wake/s`** | `6.03% CPU` · `182 MB` | `72.6%` lower CPU · `78.0%` less RAM |

---

## Three native desktop editions.

<img src="assets/readme/showcase-three-platforms.png" alt="Saker native desktop interfaces across Windows 11 GPUI, Linux Jetson GTK4, and macOS Apple Silicon AppKit" width="100%">

---

## Build and test

With Xcode, Homebrew, and stable Rust installed on an Apple Silicon Mac (macOS 13.0+):

```sh
brew install mpv dylibbundler
rustup target add aarch64-apple-darwin
cargo test --manifest-path rust-core/Cargo.toml
bash scripts/build-macos.sh
swift test
```

`scripts/build-macos.sh` outputs the self-contained `.app` and `.dmg` (`~31 MB`) into `dist/`. Prebuilt packages are available on the [Releases](https://github.com/dyucode/Saker/releases) page and tested on every push via [GitHub Actions CI](.github/workflows/ci.yml).

---

<div align="center">

[Report a Bug](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) · [Showcase Credits](docs/SHOWCASE_CREDITS.md) · [GPL-3.0 License](LICENSE) · [Third-Party Notices](THIRD_PARTY_NOTICES.md)

</div>
