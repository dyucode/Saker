<div align="center">

<img src="https://raw.githubusercontent.com/dyucode/Saker/main/assets/readme/saker-sunset.png" alt="Saker for Linux and NVIDIA Jetson" width="100%">

# Saker for Linux · Jetson

**Smooth 4K playback on an 8 GB, 5 W edge board.**<br>
Rust and GTK4 for the window. NVDEC for video. libmpv for everything else.

[Windows](https://github.com/dyucode/Saker) · **Linux · Jetson** (this branch) · [macOS](https://github.com/dyucode/Saker/tree/macos-native) · [Linux releases](https://github.com/dyucode/Saker/releases?q=linux&expanded=true) · [简体中文](docs/README.zh-CN.md)

[![linux-ci](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/linux-ci.yml?branch=linux&style=for-the-badge&label=linux%20CI)](https://github.com/dyucode/Saker/actions/workflows/linux-ci.yml?query=branch%3Alinux)
[![Platform](https://img.shields.io/badge/Platform-ARM64%20%C2%B7%20Jetson%20Orin-76b900?style=for-the-badge&logo=nvidia&logoColor=white)](#tested-hardware)
[![UI](https://img.shields.io/badge/UI-GTK4%20%2B%20libadwaita-4a86cf?style=for-the-badge&logo=gnome&logoColor=white)](saker-linux/src/main.rs)
[![License](https://img.shields.io/github/license/dyucode/Saker?style=for-the-badge&color=3b82f6)](LICENSE)

</div>

## Install

Download the latest `saker_*_arm64.deb` from the [Linux releases](https://github.com/dyucode/Saker/releases?q=linux&expanded=true), then:

```bash
sudo apt install ./saker_*_arm64.deb
```

Saker appears in the app grid and opens video files from the file manager, including `.rmvb`, `.wmv` and `.flv`.

## What you get

- **Hardware decoding on Jetson.** H.265/HEVC (8- and 10-bit), H.264, AV1 and VP9 go through the Jetson NVDEC block via GStreamer `nvv4l2decoder`, then the VIC scaler, then an NV12 OpenGL renderer. The CPU stays near idle.
- **4K Blu-ray remuxes from a NAS.** PGS subtitle tracks no longer stall the pipeline. Network shares get 1 MiB reads and a 32 MiB / 5 s buffer.
- **Plays the old stuff too.** RMVB, RM, WMV, FLV, AVI, MPEG and VOB go straight to the built-in libmpv engine. If GStreamer ever fails on a file, Saker switches to libmpv and keeps playing.
- **Feels like a GNOME app.** One dark header bar, a pure-black canvas, Stats for Nerds (`I`) floating over the picture, native subtitle overlay, track menus and resume-where-you-left-off.

## Tested hardware

Jetson Orin Nano Super 8 GB · Ubuntu 24.04 · JetPack 7 · 2560×1440 display.

| Clip | Decoder | Result |
|---|---|---|
| 4K60 HEVC 8-bit | NVDEC | ~9.5% total CPU, no dropped frames |
| 4K60 HEVC 10-bit (Main 10) | NVDEC | ~10.5% total CPU, no dropped frames |
| 4K Blu-ray remux, 66 Mbps, over AFP | NVDEC + NV12 renderer | 24.00 fps locked, 0 dropped, 4.9 W board power |

Other ARM64 or x86-64 Linux machines run the libmpv engine. It works, but it hasn't been benchmarked yet.

## Bluetooth on Jetson

JetPack ships with the Intel AX200 Bluetooth driver blocked and Bluetooth audio turned off. To pair headphones or speakers:

```bash
sudo bash scripts/fix-jetson-bluetooth.sh
```

The change survives reboots. Afterwards, pair from **Settings → Bluetooth**.

## Build from source

```bash
sudo apt install libgtk-4-dev libadwaita-1-dev libmpv2 \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
cargo run --release --manifest-path saker-linux/Cargo.toml
bash packaging/debian/build-deb.sh   # writes dist/saker_<version>_arm64.deb
```

Needs Rust 1.88 or later. Every push to this branch is built and packaged on a GitHub ARM64 runner. See [linux-ci.yml](.github/workflows/linux-ci.yml).

## Layout

```text
saker-linux/        Rust crate: GTK4 UI, NVDEC engine, libmpv engine
packaging/debian/   .deb build script, desktop entry, icons
scripts/            Jetson helpers (Bluetooth)
```

## Report a problem

[Open an issue](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml). Include your board, JetPack version, the file's codec and resolution, and what Stats for Nerds (`I`) shows.

[GPL-3.0](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
