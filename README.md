<div align="center">

<img src="assets/readme/saker-hero-banner-nb.jpg" alt="Saker — Cinema meets Hi-Fi · Apple Silicon macOS Native Edition" width="100%">

<br><br>

# Saker for macOS

**Cinema-grade 4K/8K HDR video and audiophile lossless music — engineered natively for Apple Silicon.**<br>
Swift & AppKit UI · Apple Zero-Copy `AVSampleBufferDisplayLayer` · Pure-Rust NEON CoreAudio AUHAL · Universal `libmpv` Fallback

<p>
  <img src="https://img.shields.io/badge/Apple%20Silicon-arm64-080A0F?style=for-the-badge&logo=apple&logoColor=F59E0B" alt="Apple Silicon">
  <img src="https://img.shields.io/badge/macOS-13%2B-080A0F?style=for-the-badge&logoColor=F8FAFC" alt="macOS 13+">
  <img src="https://img.shields.io/badge/Audio-Pure%20Rust%20NEON%20%C2%B7%20AUHAL-080A0F?style=for-the-badge&logo=rust&logoColor=F59E0B" alt="Pure Rust CoreAudio">
  <img src="https://img.shields.io/badge/DMG-31%20MB-080A0F?style=for-the-badge&color=F59E0B&labelColor=080A0F" alt="31 MB DMG">
</p>

[Windows](https://github.com/dyucode/Saker) · [Linux · Jetson](https://github.com/dyucode/Saker/tree/linux) · **macOS** (`macos-native`) · [Download v1.5.1 DMG](https://github.com/dyucode/Saker/releases/tag/v1.5.1-macos) · [CI Builds](https://github.com/dyucode/Saker/actions/workflows/ci.yml?query=branch%3Amacos-native)

</div>

---

## Real Hardware Showcase · Apple M2 Pro

<table>
  <tr>
    <td colspan="2" align="center">
      <img src="assets/readme/macos/cinema-playback.png" alt="Saker macOS — 4K HDR10 Blu-ray Remux via Apple Zero-Copy AVSampleBufferDisplayLayer" width="100%">
      <br><sub><b>4K HDR10 Blu-ray Remux (70.85 GiB MKV)</b> · Zero-Copy <code>AVSampleBufferDisplayLayer</code> + TrueHD 7.1 at <b>6.45% CPU</b></sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="assets/readme/macos/subtitle-editor.png" alt="Saker macOS — Frosted Subtitle Inspector & Direct On-Canvas Subtitle Editor" width="100%">
      <br><sub><b>Cinema Subtitles & On-Canvas Editor</b> · Direct drag/pinch resize · 4 HDR/Cinema styles · Blu-ray PGS</sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/readme/macos/music-audio.png" alt="Saker macOS — Pure-Rust NEON Lossless Music Stage" width="100%">
      <br><sub><b>Pure-Rust NEON Hi-Fi Stage</b> · CoreAudio AUHAL · 0ms Gapless · <b>1.65% CPU</b></sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center">
      <img src="assets/readme/macos/welcome-hub.png" alt="Saker macOS — Darkroom Optical Obsidian Welcome Hub" width="85%">
      <br><sub><b>Darkroom Optical Welcome Hub</b> · Pick up right where you left off · Built-in NAS / WebDAV / Jellyfin Browser</sub>
    </td>
  </tr>
</table>

---

## Measured on Apple M2 Pro

<p align="center">
  <img src="assets/readme/macos/benchmarks-keynote.svg" alt="Saker macOS — Apple Silicon M2 Pro Keynote Benchmarks" width="100%">
</p>

<details>
<summary><b>Raw Benchmark Data Table (M2 Pro · 16 GB · Liquid Retina XDR)</b></summary>
<br>

| Workload | Engine Path | Saker macOS | IINA | Advantage |
| :--- | :--- | ---: | ---: | :---: |
| **70.85 GiB 4K HDR10 TrueHD 7.1 MKV** (NAS) | `AVSampleBufferDisplayLayer` Zero-Copy | **6.45% CPU · 140.8 MB** | 18.77% CPU · 820 MB | **2.9× lower CPU · 5.8× less RAM** |
| **8K (`7680×4320`) 30fps 80 Mbps 10-bit HEVC + AC-3 5.1** | `AVSampleBufferDisplayLayer` Zero-Copy | **15.4% CPU · 613 MB** | — | **Hardware VideoToolbox 8K** |
| **4K HEVC MP4** | Apple `AVFoundation` | **3.20% CPU · 34 MB** | 9.95% CPU · 629 MB | **3.1× lower CPU · 18.5× less RAM** |
| **NAS Lossless FLAC** | Pure-Rust NEON · CoreAudio AUHAL | **1.65% CPU · 40 MB · 0.0 wake/s** | 6.03% CPU · 182 MB | **3.7× lower CPU · 4.5× less RAM** |

</details>

---

## Engineered for the Details

- **Apple-Native Hybrid Video Kernel**: Automatically routes compatible 4K/8K HEVC & H.264 MKV/MP4 streams through Apple's zero-copy `AVSampleBufferDisplayLayer` / `AVFoundation` hardware XDR EDR pipeline, and hands off seamlessly at the exact timestamp to `libmpv` whenever subtitles, shaders, rotation, or PEQ are requested.
- **Direct-Manipulation On-Canvas Subtitles**: Adjust subtitles directly on the live movie — drag vertically with magnetic black-bar snapping, resize via corner handles or Trackpad pinch/scroll, switch 4 cinema/HDR styles (`Cinema White`, `HDR Soft`, `Cinema Gold`, `Glass Box`), or hold `⌥ Option + Pinch/Scroll` anytime without opening a menu.
- **Pure-Rust NEON CoreAudio AUHAL Music Engine**: Zero-overhead lossless playback (`FLAC`, `ALAC`, `WAV`, `AIFF`, `APE`, `WV`, `CUE`, `DSF`/`DFF`) with **end-to-end 24-bit integer DoP v1.1** USB DAC output, **0 ms gapless** transitions, 64-bit 10-band PEQ + AutoEQ `.txt` import, Bauer Crossfeed, and scrolling synced lyrics.
- **Pick Up Where You Left Off**: Restores playback position, audio/subtitle track selection, and subtitle delay per file and across series episodes.
- **Built-In NAS & Media Server Browser**: Native macOS `/Volumes/*` SMB share, WebDAV, and Jellyfin browsing with 120 Hz zero-snap-back seekbar and off-main-thread thumbnail previews.

---

## Build & Full Regression Gate

Requires **Apple Silicon**, **macOS 13+**, Xcode Command Line Tools, Homebrew, and stable Rust:

```sh
brew install mpv dylibbundler molten-vk
rustup target add aarch64-apple-darwin

# Build self-contained arm64 Saker.app & 31 MB DMG in dist/
bash scripts/build-macos.sh

# Run all 5 automated regression gates (Static + C -Werror + Rust 18 tests + Swift 15 E2E tests + Codesign/dlopen)
bash scripts/run-full-regression.sh
```

> Optional distribution slimming: use `scripts/build-decode-only-ffmpeg.sh` to build a decode-only FFmpeg without software encoders (`libx265`/`libSvtAv1Enc`/`libvpx`).

---

<div align="center">

[GPL-3.0](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md) · [Report an issue](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml)

</div>
