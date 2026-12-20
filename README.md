<div align="center">

<img src="assets/brand/saker-icon.png" alt="Saker" width="52" height="52">

# Saker

**Disappear into the film. Hear everything.**  
Open-source Rust media player for 8K HDR cinema and lossless audio.

**Windows** (this branch) · [Linux · Jetson](https://github.com/dyucode/Saker/tree/linux) · [macOS](https://github.com/dyucode/Saker/tree/macos-native) · [Releases](https://github.com/dyucode/Saker/releases) · [Discussions](https://github.com/dyucode/Saker/discussions) · [Roadmap](docs/ROADMAP.md)

<br/>

<img src="assets/readme/showcase-hero-darkroom.gif" alt="Saker Darkroom Interface — 560px floating controls fade out completely during playback" width="100%">

<br/><br/>

<a href="https://apps.microsoft.com/detail/9nh790wzfmj3"><img src="assets/readme/platform-windows.svg" width="32%" alt="Saker for Windows — Get on Microsoft Store"/></a>
<a href="https://github.com/dyucode/Saker/releases?q=linux&expanded=true"><img src="assets/readme/platform-linux.svg" width="32%" alt="Saker for Linux · Jetson — Download ARM64 .deb"/></a>
<a href="https://github.com/dyucode/Saker/tree/macos-native"><img src="assets/readme/platform-macos.svg" width="32%" alt="Saker for macOS — Explore Apple Silicon branch"/></a>

[Get on Microsoft Store](https://apps.microsoft.com/detail/9nh790wzfmj3) · [Windows Installer / Portable](https://github.com/dyucode/Saker/releases/latest) · [Linux ARM64 `.deb`](https://github.com/dyucode/Saker/releases?q=linux&expanded=true) · [macOS Apple Silicon](https://github.com/dyucode/Saker/tree/macos-native)

<sub>GPL-3.0 open source · No ads · No telemetry</sub>

</div>

---

## When the interface disappears.

Saker treats player controls as a guest. Its floating `560px` capsule (`#0E121BCC`) and active format indicators appear when you move the pointer — then fade out completely so the frame stays clear.

- **`0 Hz` idle UI.** Once controls fade out, GPUI suspends UI redraw timers (`< 0.25%` idle CPU, `< 25 MB` UI memory), minimizing UI rendering work during playback.
- **Active-only format badges.** Monochrome `8K HDR10`, `DOLBY VISION`, and `TRUEHD ATMOS` indicators appear only when that stream and output path are active.
- **Anti-snapback scrubbing.** Chapter-tick timeline scrubbing pins the target timestamp on release so delayed keyframe events do not jump the playhead backward.

---

## 8K. Almost effortless.

<img src="assets/readme/showcase-telemetry-8k.png" alt="Saker Playback Statistics Overlay and Measured Hardware Loads" width="100%">

<sub>Interface visualization ([media & credits](docs/SHOWCASE_CREDITS.md)). Measured results and test configurations are listed below. See [PLAYBACK-QA.md](docs/PLAYBACK-QA.md) for playback verification coverage.</sub>

- **Decoupled media & UI threads.** Hardware Direct3D 11 video presentation and the dedicated Rust audio thread run independently of the interface. Multi-track Blu-ray chapter queries, NAS `.cue` sheet parsing, and engine property updates execute asynchronously off the main thread.
- **HDR & spatial audio passthrough.** Supports HDR10, HLG, and Dolby Vision presentation with automatic Windows HDR switching, plus HDMI WASAPI Exclusive bitstream passthrough for Dolby TrueHD (Atmos) and DTS-HD MA / DTS:X on supported receivers.
- **Live playback statistics (`I`) & format fallback.** Inspect stream bitrate, NAS read throughput, buffer health, and decoder state at any time — with automatic `libmpv` compatibility fallback for legacy `RMVB`, `WMV`, `FLV`, and `AVI` files.

| Workload | Measured Result | Test Configuration & Scope |
| :--- | :--- | :--- |
| **Idle UI (controls faded)** | `0 Hz` UI timers · `< 0.25% CPU` · `< 25 MB RAM` | Windows 11 x64 · UI thread idle with controls hidden |
| **8K60 10-bit HEVC (200 Mbps)** | `0.85% CPU` · `647 MB RAM` | Windows 11 x64 desktop · `D3D11VA` hardware decoding |
| **4K HDR Remux (separate laptop test)** | `2.8% CPU` | 4-core integrated-GPU laptop · hardware decode enabled |
| **96 kHz / 24-bit Stereo FLAC** | `0.087% CPU` | Windows 11 x64 · audio-only playback on dedicated WASAPI thread |
| **4K Blu-ray Remux (66.3 Mbps over NAS)** | `24.00 fps` · `0 drops` · `4.9 W` avg board power | NVIDIA Jetson Orin Nano Super (8 GB) · `2560×1440` · `nvv4l2decoder` |

---

## Subtitles that know their place.

<img src="assets/readme/showcase-subtitles-continuity.gif" alt="Saker 2.39:1 Black-Bar Auto-Fit Subtitles, direct on-frame dragging, and S01E01 to S01E02 Series Memory" width="100%">

- **2.39:1 black-bar auto-fit.** Automatically scales and positions text (`SRT`, `ASS`) and bitmap (Blu-ray `PGS`) subtitles to fit the lower letterbox bar rather than overlapping the image.
- **Direct on-frame subtitle editor.** Drag subtitles vertically right on the video canvas with a pixel-centered guide frame and `±2%` magnetic black-bar snapping, resize `0.45×–2.00×` via 4 corner handles or `Alt + Scroll Wheel`, and switch live among 4 calibrated cinema & HDR styles (`White`, `HDR Soft`, `Gold`, `Glass Box`) plus `Bold` typography.
- **Cross-episode track memory.** Advancing from `S01E01` to `S01E02` carries over your selected audio language, Simplified/Traditional Chinese subtitle variant, and timing offset — even across reordered stream IDs — while filtering recognized commentary and audio-description tracks.

---

## Every sample accounted for.

<img src="assets/readme/showcase-hifi-signal-path.gif" alt="Saker Centered Listening Stage, synced bilingual lyrics, and Direct vs 64-Bit 10-Band Parametric EQ Audio Signal Path" width="100%">

- **Dedicated Rust audio pipeline.** Plays `FLAC`, `ALAC`, `WAV`, `AIFF`, `MP3`, `AAC`, `DSD64/128/256` (`.dsf` / `.dff`), and `.cue` album sheets on a dedicated audio thread with no video decoding active during audio-only sessions.
- **Multi-rate WASAPI Exclusive.** Bypasses the Windows system mixer and negotiates the exact source sample rate first, then ultrasonic-preserving integer/higher rates supported by your USB DAC before downsampling.
- **Direct output or 64-bit DSP.** Bit-exact output is available in WASAPI Exclusive mode when the device natively supports the source format and all sample-altering processing is bypassed. When shaping is needed, enable the live **10-band 64-bit biquad Parametric EQ** (manual per-band gain, Harman Reference target, or `AutoEQ` / `EqualizerAPO` `.txt` profiles), 32-tap Kaiser-Sinc resampler, Bauer Headphone Crossfeed (`700 Hz / 4.5 dB`), ReplayGain 2.0, and synced bilingual `.lrc` lyrics.

---

## Native on all three platforms.

<img src="assets/readme/showcase-three-platforms.png" alt="Saker native desktop interfaces on Windows 11 GPUI, Linux Jetson GTK4, and macOS Apple Silicon AppKit" width="100%">

Each edition is written natively for its operating system's windowing toolkit, audio HAL, and hardware video decoder on a dedicated branch.

| | **Windows** | **Linux · NVIDIA Jetson** | **macOS · Apple Silicon** |
| :--- | :--- | :--- | :--- |
| **Branch** | [`main`](https://github.com/dyucode/Saker/tree/main) | [`linux`](https://github.com/dyucode/Saker/tree/linux) | [`macos-native`](https://github.com/dyucode/Saker/tree/macos-native) |
| **Status** | Stable · Microsoft Store | Stable · ARM64 `.deb` | Apple Silicon Native |
| **Interface** | Rust + GPUI | Rust + GTK4 / libadwaita | Swift + AppKit |
| **Video decode** | `D3D11VA` + DirectComposition (up to 8K60) | `nvv4l2decoder` NVDEC + NV12 GLSL (4K60) | `VideoToolbox` + Metal EDR |
| **Audio output** | Rust WASAPI Exclusive Multi-Rate | GStreamer / PipeWire + `libmpv` | Rust ARM64 NEON + CoreAudio HAL |
| **Download** | [Microsoft Store](https://apps.microsoft.com/detail/9nh790wzfmj3) · [Releases](https://github.com/dyucode/Saker/releases/latest) | [ARM64 `.deb`](https://github.com/dyucode/Saker/releases?q=linux&expanded=true) · [`linux` Branch](https://github.com/dyucode/Saker/tree/linux) | [`macos-native` Branch](https://github.com/dyucode/Saker/tree/macos-native) · [Releases](https://github.com/dyucode/Saker/releases) |

---

## Install

### Windows (x64 & ARM64)

| Package | Best For | Link |
| :--- | :--- | :--- |
| **Microsoft Store** | One-click install, sandboxed MSIX & automatic updates | [Get Saker on Microsoft Store](https://apps.microsoft.com/detail/9nh790wzfmj3) |
| **Desktop Installer & Portable** | Direct `x64` & native `ARM64` `.exe` setup, portable `.zip` & SHA-256 checksums | [Latest Windows Release](https://github.com/dyucode/Saker/releases/latest) |

### Linux · NVIDIA Jetson (ARM64)

```bash
sudo apt install ./saker_*_arm64.deb
```

Download the `.deb` from [Linux Releases](https://github.com/dyucode/Saker/releases?q=linux&expanded=true), or visit the [`linux`](https://github.com/dyucode/Saker/tree/linux) branch for NVDEC benchmarks and the Jetson Bluetooth audio helper.

### macOS (Apple Silicon)

Visit the [`macos-native`](https://github.com/dyucode/Saker/tree/macos-native) branch for Apple Silicon `.dmg` releases, M2 Pro benchmarks, and source build instructions.

<details>
<summary><b>Build from source (Windows)</b></summary>

```powershell
git clone https://github.com/dyucode/Saker.git
cd Saker
.\scripts\fetch-libmpv.ps1 -Arch x64
cargo run --release
```

See [CONTRIBUTING.md](CONTRIBUTING.md) and [PLAYBACK-QA.md](docs/PLAYBACK-QA.md) for toolchain setup and verification matrices.

</details>

---

<div align="center">

[Discussions](https://github.com/dyucode/Saker/discussions) · [Report a Bug](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) · [Request a Feature](https://github.com/dyucode/Saker/issues/new?template=feature_request.yml) · [Showcase Credits](docs/SHOWCASE_CREDITS.md) · [Privacy Policy](docs/PRIVACY_POLICY.md) · [GPL-3.0 License](LICENSE) · [Third-Party Notices](THIRD_PARTY_NOTICES.md)

</div>
