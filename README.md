<div align="center">

<img src="assets/readme/keynote-hero.png" alt="Saker — Built for the darkroom. Open-source Rust media player for 8K HDR cinema and lossless audio." width="100%">

<br/>

**Windows** (this branch) · [Linux · Jetson](https://github.com/dyucode/Saker/tree/linux) · [macOS](https://github.com/dyucode/Saker/tree/macos-native) · [All Releases](https://github.com/dyucode/Saker/releases) · [Roadmap](docs/ROADMAP.md)

<sub>Open-source GPL-3.0 · Pure-Rust core · Zero ads · Zero telemetry</sub>

<br/>

<a href="https://apps.microsoft.com/detail/9nh790wzfmj3"><img src="assets/readme/platform-windows.svg" width="32%" alt="Saker for Windows — Stable x64 / ARM64 — Get on Microsoft Store"/></a>
<a href="https://github.com/dyucode/Saker/tree/linux"><img src="assets/readme/platform-linux.svg" width="32%" alt="Saker for Linux · Jetson — Stable ARM64 — Download .deb"/></a>
<a href="https://github.com/dyucode/Saker/tree/macos-native"><img src="assets/readme/platform-macos.svg" width="32%" alt="Saker for macOS — Apple Silicon Native — Explore macOS branch"/></a>

</div>

---

## Cinema, uninterrupted.

<img src="assets/readme/keynote-cinema.png" alt="Saker Cinema & Touchable Subtitles — Smart black-bar auto-fit, direct drag-to-reposition and 6-color text subtitles" width="100%">

- **8K60 Hardware Pipeline.** Direct3D 11 DirectComposition and D3D11VA decoding for 10-bit HEVC and AV1 — staying under 1% CPU on discrete GPUs and running smoothly on 4-core integrated laptops.
- **Full HDR & Spatial Audio.** Native HDR10, HLG, and Dolby Vision tone-mapping, plus HDMI WASAPI Exclusive bitstream passthrough for Dolby TrueHD (Atmos) and DTS-HD MA / DTS:X.
- **Subtitles You Can Touch.** Smart black-bar auto-fit keeps SRT, ASS, and Blu-ray PGS subtitles out of the frame. Grab subtitles directly on the video (or `Alt+Drag` anywhere) to adjust height, and switch between six cinema text colors live.
- **Cross-Episode Memory.** Moving from `S01E01` to `S01E02` automatically inherits your audio language, Simplified/Traditional subtitle choice, and subtitle timing — while strictly avoiding commentary tracks.

---

## Reference sound. Built in.

<img src="assets/readme/keynote-music.png" alt="Saker Pure-Rust Hi-Fi Stage — WASAPI Exclusive Multi-Rate DAC, 10-Band 64-Bit Parametric EQ and synced lyrics" width="100%">

- **Pure-Rust Lossless Engine.** Native FLAC, ALAC, WAV, AIFF, MP3, AAC, DSD64/128/256 (`.dsf`/`.dff`), and `.cue` album sheets — running on a lock-free audio thread decoupled from the UI.
- **Multi-Rate WASAPI Exclusive.** Automatically negotiates the exact source sample rate first, then the lowest hardware rate above the source to preserve ultrasonic bandwidth on USB DACs before ever downsampling.
- **10-Band 64-Bit Parametric EQ.** Adjust every band live in Preferences, switch to the Harman Reference curve, or import AutoEQ / EqualizerAPO `.txt` headphone profiles — paired with a 32-tap Kaiser-Sinc resampler, Bauer Crossfeed, ReplayGain 2.0, and synced bilingual `.lrc` lyrics.

---

## Fast by design.

- **Two-plane architecture.** Video presentation and lock-free audio never wait on the GPUI interface; when controls fade out, the UI drops to 0 Hz idle.
- **Zero UI-thread stalls.** Multi-track/chapter queries, NAS `.cue` parsing, and mpv property writes run asynchronously off the main thread — keeping 64-track 4K UHD Remuxes over NAS instantaneous.
- **Automatic compatibility fallback.** Built-in `libmpv` handles RMVB, WMV, FLV, AVI, and edge-case streams seamlessly.

| Workload | Saker | Notes |
| :--- | :--- | :--- |
| **Idle UI** | `< 0.25% CPU` · `< 25 MB RAM` | 0 Hz wakeups when controls fade out |
| **8K60 10-bit HEVC (200 Mbps)** | `0.85% CPU` · `647 MB RAM` | D3D11VA hardware decode, Windows x64 |
| **4K HDR Remux on 4-core iGPU** | `2.8% CPU` | Auto-scales across dGPU, iGPU & software |
| **96 kHz / 24-bit FLAC** | `0.087% CPU` | Pure-Rust lock-free WASAPI thread |
| **4K Blu-ray Remux on Jetson Orin** | `24.00 fps` · `0 drops` · `4.9 W` | `nvv4l2decoder` + NV12 dual-texture OpenGL |

---

## Three platforms. One standard.

Each platform is built with its own native toolkit on a dedicated branch.

| | **Windows** | **Linux · NVIDIA Jetson** | **macOS** |
| :--- | :--- | :--- | :--- |
| **Branch** | [`main`](https://github.com/dyucode/Saker/tree/main) | [`linux`](https://github.com/dyucode/Saker/tree/linux) | [`macos-native`](https://github.com/dyucode/Saker/tree/macos-native) |
| **Status** | Stable · Microsoft Store | Stable · ARM64 `.deb` | Apple Silicon Native |
| **Interface** | Rust + GPUI | Rust + GTK4 / libadwaita | Swift + AppKit |
| **Hardware decode** | D3D11VA (up to 8K60) | NVDEC `nvv4l2decoder` (4K60) | VideoToolbox |
| **Audio** | Pure-Rust WASAPI Exclusive | GStreamer / PipeWire · libmpv | Rust NEON + CoreAudio HAL |
| **Download** | [Microsoft Store](https://apps.microsoft.com/detail/9nh790wzfmj3) · [Releases](https://github.com/dyucode/Saker/releases/latest) | [`.deb` package](https://github.com/dyucode/Saker/releases?q=linux&expanded=true) | [`.dmg` / Branch](https://github.com/dyucode/Saker/tree/macos-native) |

---

## Install

### Windows

| Package | Best For | Link |
| :--- | :--- | :--- |
| **Microsoft Store** | One-click install & automatic updates | [Get Saker on Microsoft Store](https://apps.microsoft.com/detail/9nh790wzfmj3) |
| **Desktop Installer / Portable** | Direct `.exe` installer, portable `.zip` & SHA-256 checksums | [Latest Windows Release](https://github.com/dyucode/Saker/releases/latest) |

### Linux · NVIDIA Jetson (ARM64)

```bash
sudo apt install ./saker_*_arm64.deb
```

Download the latest `.deb` from [Linux Releases](https://github.com/dyucode/Saker/releases?q=linux&expanded=true), or see the [`linux`](https://github.com/dyucode/Saker/tree/linux) branch for build instructions and Jetson Bluetooth setup.

### macOS (Apple Silicon)

See the [`macos-native`](https://github.com/dyucode/Saker/tree/macos-native) branch for native Apple Silicon builds and source instructions.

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

[Report a Bug](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) · [Request a Feature](https://github.com/dyucode/Saker/issues/new?template=feature_request.yml) · [Privacy Policy](docs/PRIVACY_POLICY.md) · [GPL-3.0 License](LICENSE) · [Third-Party Notices](THIRD_PARTY_NOTICES.md)

</div>
