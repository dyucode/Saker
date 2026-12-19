<div align="center">

<img src="assets/brand/saker-icon.png" alt="Saker" width="52" height="52">

# Saker for Linux · Jetson

**4K Blu-ray Remux at 4.9 W average board power.**  
Rust + GTK4 / libadwaita media player built for NVIDIA Jetson Orin NVDEC and Linux ARM64.

[Windows](https://github.com/dyucode/Saker) · **Linux · Jetson** (this branch) · [macOS](https://github.com/dyucode/Saker/tree/macos-native) · [Download ARM64 `.deb`](https://github.com/dyucode/Saker/releases?q=linux&expanded=true)

<br/>

<img src="assets/readme/showcase-linux-hero.png" alt="Saker for Linux on NVIDIA Jetson Orin — GNOME GTK4 AdwHeaderBar, Stats for Nerds overlay, and 4.9 W average board power on 4K Blu-ray Remux" width="100%">

<sub>Interface visualization ([media & credits](docs/SHOWCASE_CREDITS.md)). Measured Jetson Orin Nano Super telemetry is listed below.</sub>

</div>

---

## Install

Download the latest `saker_*_arm64.deb` from [Linux Releases](https://github.com/dyucode/Saker/releases?q=linux&expanded=true), then install with `apt`:

```bash
sudo apt install ./saker_*_arm64.deb
```

Saker registers in the GNOME application grid and opens local or NAS video and audio files directly from your file manager — including `.mkv`, `.mp4`, `.rmvb`, `.wmv`, `.flv`, `.avi`, and `.flac`.

---

## Engineered for Jetson Orin.

- **Hardware-accelerated NVDEC + NV12 GLSL upload.** H.265/HEVC (8-bit and Main 10), H.264, AV1, and VP9 decode on NVIDIA's NVDEC hardware block via GStreamer `nvv4l2decoder`, scale via hardware VIC (`nvvidconv`), and upload as dual NV12 planes (`GL_R8` + `GL_RG8`, 1.5 bytes/pixel vs. 4.0 bytes/pixel for RGBA8 at equal resolution — **62.5% less texture upload data per frame**) with an on-GPU BT.709 / BT.2020 GLSL color shader.
- **Smooth 4K Blu-ray remuxes over NAS.** High-bitrate network streams use 1 MiB read blocks and a 32 MiB / 5 s queue while draining Blu-ray PGS bitmap subtitle tracks cleanly to avoid PGS-related `playbin3` pipeline stalls.
- **Automatic `libmpv` compatibility engine.** Legacy formats (`RMVB`, `RM`, `WMV`, `FLV`, `AVI`, `MPEG`, `VOB`) and audio files route automatically to the built-in `libmpv` OpenGL/EGL engine, with runtime fallback for edge-case streams.
- **Native GNOME dark interface.** Uses a single dark `AdwHeaderBar` (`ForceDark`), `#000000` playback canvas, floating `Stats for Nerds` overlay (`I`), HiDPI black-bar subtitles, track/speed popovers, and automatic position resume.

---

## Measured on NVIDIA Jetson Orin Nano Super

Test configuration: **NVIDIA Jetson Orin Nano Super (8 GB)** · Ubuntu 24.04 · JetPack 7 · `2560×1440` display · total board power sampled via `tegrastats`.

| Workload | Active Pipeline | Measured Result |
| :--- | :--- | :--- |
| **4K60 HEVC 8-bit** | `nvv4l2decoder` (NVDEC) + NV12 GLSL | `~9.5%` total CPU · `0` dropped frames |
| **4K60 HEVC 10-bit (Main 10)** | `nvv4l2decoder` (NVDEC) + BT.2020 GLSL | `~10.5%` total CPU · `0` dropped frames |
| **4K Blu-ray Remux (66.3 Mbps over AFP NAS)** | `nvv4l2decoder` + 32 MiB NAS buffer | `24.00 fps` locked · `0` dropped · **`4.9 W` average board power** (`4.87 W` mean) |

Other ARM64 and x86-64 Linux desktops run out of the box on the built-in `libmpv` engine.

---

## Three native desktop editions.

<img src="assets/readme/showcase-three-platforms.png" alt="Saker native desktop interfaces across Windows 11 GPUI, Linux Jetson GTK4, and macOS Apple Silicon AppKit" width="100%">

---

## Jetson Bluetooth audio helper

JetPack disables A2DP Bluetooth audio and blocks Intel AX200 `btusb` in favor of `btrtlusb` by default. To enable persistent Bluetooth headphone/speaker pairing across reboots:

```bash
sudo bash scripts/fix-jetson-bluetooth.sh
```

Then pair from **Settings → Bluetooth**.

---

## Build from source

```bash
sudo apt install libgtk-4-dev libadwaita-1-dev libmpv2 \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
cargo run --release --manifest-path saker-linux/Cargo.toml
bash packaging/debian/build-deb.sh   # outputs dist/saker_<version>_arm64.deb
```

Requires Rust 1.88 or later. Every commit is built and packaged on GitHub's ARM64 runner ([`linux-ci.yml`](.github/workflows/linux-ci.yml)).

---

<div align="center">

[Report a Bug](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) · [Showcase Credits](docs/SHOWCASE_CREDITS.md) · [GPL-3.0 License](LICENSE) · [Third-Party Notices](THIRD_PARTY_NOTICES.md)

</div>
