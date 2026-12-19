<div align="center">

<img src="https://raw.githubusercontent.com/dyucode/Saker/main/assets/readme/keynote-linux.png" alt="Saker for Linux — 4K60 on 5 watts. Native Rust + GTK4 + Jetson Orin NVDEC." width="100%">

<br/>

[Windows](https://github.com/dyucode/Saker) · **Linux · Jetson** (this branch) · [macOS](https://github.com/dyucode/Saker/tree/macos-native) · [Linux Releases](https://github.com/dyucode/Saker/releases?q=linux&expanded=true)

<sub>Open-source GPL-3.0 · Rust + GTK4 / libadwaita · Jetson NVDEC + libmpv dual engine</sub>

</div>

---

## Install

Download the latest `saker_*_arm64.deb` from [Linux Releases](https://github.com/dyucode/Saker/releases?q=linux&expanded=true), then:

```bash
sudo apt install ./saker_*_arm64.deb
```

Saker registers in the GNOME app grid and opens local and NAS video files directly from the file manager, including `.mkv`, `.mp4`, `.rmvb`, `.wmv`, and `.flv`.

---

## Built for Jetson Orin.

- **Hardware NVDEC pipeline.** H.265/HEVC (8-bit and 10-bit), H.264, AV1, and VP9 decode on NVIDIA's hardware NVDEC block via GStreamer `nvv4l2decoder`, scale in hardware via VIC (`nvvidconv`), and upload as NV12 dual-textures (`GL_R8` + `GL_RG8`) with an on-GPU BT.709 / BT.2020 shader — cutting upload bandwidth by 62.5%.
- **4K Blu-ray remuxes from a NAS.** PGS bitmap subtitle tracks are safely drained without stalling `playbin3`; network shares receive 1 MiB reads and a 32 MiB / 5 s buffer.
- **Automatic `libmpv` fallback.** Legacy formats (`RMVB`, `RM`, `WMV`, `FLV`, `AVI`, `MPEG`, `VOB`) and audio files route straight to the built-in `libmpv` engine. If GStreamer ever fails on an edge-case stream, Saker switches seamlessly to `libmpv`.
- **Native GNOME darkroom interface.** One dark `AdwHeaderBar`, pure `#000000` canvas, hardware-alpha floating Stats for Nerds (`I`), native HiDPI subtitle overlay, track menus, and automatic resume.

---

## Verified hardware

Measured on **NVIDIA Jetson Orin Nano Super (8 GB)** · Ubuntu 24.04 · JetPack 7 · 2560×1440 display.

| Workload | Decoder | Result |
| :--- | :--- | :--- |
| **4K60 HEVC 8-bit** | `nvv4l2decoder` (NVDEC) | `~9.5%` total CPU · `0` dropped frames |
| **4K60 HEVC 10-bit (Main 10)** | `nvv4l2decoder` (NVDEC) | `~10.5%` total CPU · `0` dropped frames |
| **4K Blu-ray Remux (66 Mbps over AFP)** | `nvv4l2decoder` + NV12 GLSL | `24.00 fps` locked · `0` dropped · `4.9 W` board power |

Other ARM64 and x86-64 Linux desktops run cleanly on the `libmpv` engine.

---

## Jetson Bluetooth helper

JetPack ships with Intel AX200 `btusb` blocked in favor of `btrtlusb` and disables A2DP Bluetooth audio. To pair headphones or speakers persistently across reboots:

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

Requires Rust 1.88 or later. Every push is compiled and packaged on GitHub's ARM64 runner ([linux-ci.yml](.github/workflows/linux-ci.yml)).

---

<div align="center">

[Report a Bug](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) · [GPL-3.0 License](LICENSE) · [Third-Party Notices](THIRD_PARTY_NOTICES.md)

</div>
