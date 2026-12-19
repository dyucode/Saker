# Saker 1.5.1 for macOS · Apple Silicon (ARM64)

**Your movies. Your music. Right where you left off.**

<p align="center">
  <img src="https://raw.githubusercontent.com/dyucode/Saker/macos-native/assets/readme/macos/cinema-playback.png" alt="Saker for macOS — 4K HDR10 Cinema Playback" width="100%">
</p>

## Highlights

- **Apple-Native Zero-Copy MKV Fast Path (`AVSampleBufferDisplayLayer`):** Hardware VideoToolbox 4K/8K 10-bit HEVC HDR10 decoding + `AVSampleBufferAudioRenderer` (TrueHD 7.1, AC-3 5.1, EAC-3, 96 kHz FLAC), with seamless timestamp-preserving handoff to `libmpv` whenever subtitles, shaders, rotation, or PEQ are engaged.
- **Direct-Manipulation On-Canvas Subtitle Editor:** Drag subtitles directly on the live video with magnetic black-bar snapping, resize via corner handles or Trackpad pinch/scroll, switch 4 cinema/HDR styles (`Cinema White`, `HDR Soft`, `Cinema Gold`, `Glass Box`), or hold `⌥ Option + Pinch/Scroll` anytime without opening a menu.
- **End-to-End Pure-Rust CoreAudio AUHAL + 24-bit DoP v1.1:** Hardware bit-exact 24-bit signed-integer DoP v1.1 output for USB DACs with unified underrun-safe marker phase, 0 ms gapless playback, 64-bit 10-band PEQ + AutoEQ `.txt` import, Bauer Crossfeed, and scrolling synced lyrics.
- **120 Hz Zero-Snap-Back Seekbar & Minimalist Darkroom UI:** Smooth scrubbing with unclipped root-hosted thumbnail previews, active-only `HDR10` / `HLG` / `Dolby Vision` badges, and Stats for Nerds neatly tucked into right-click / Settings / `⌘I`.
- **Self-Contained 31 MB Apple Silicon DMG:** Symbol-stripped and `dlopen`-verified across all 52 Mach-O binaries.

## Measured on Apple M2 Pro (16 GB · Liquid Retina XDR)

<p align="center">
  <img src="https://raw.githubusercontent.com/dyucode/Saker/macos-native/assets/readme/macos/benchmarks-keynote.svg" alt="Saker macOS — Apple Silicon M2 Pro Keynote Benchmarks" width="100%">
</p>

| Workload | Engine Path | Saker macOS | IINA |
| :--- | :--- | ---: | ---: |
| **70.85 GiB 4K HDR10 TrueHD 7.1 MKV** (NAS) | `AVSampleBufferDisplayLayer` Zero-Copy | **6.45% CPU · 140.8 MB** | 18.77% CPU · 820 MB |
| **8K (`7680×4320`) 30fps 80 Mbps 10-bit HEVC + AC-3 5.1** | `AVSampleBufferDisplayLayer` Zero-Copy | **15.4% CPU · 613 MB** | — |
| **4K HEVC MP4** | Apple `AVFoundation` | **3.20% CPU · 34 MB** | 9.95% CPU · 629 MB |
| **NAS Lossless FLAC** | Pure-Rust NEON · CoreAudio AUHAL | **1.65% CPU · 40 MB · 0.0 wake/s** | 6.03% CPU · 182 MB |

## Install

1. Download **`Saker-1.5.1-macos-arm64.dmg` (31 MB)** from the assets below.
2. Open the disk image and drag **Saker.app** into **Applications**.
3. Requires **Apple Silicon (M1 / M2 / M3 / M4)** and **macOS 13.0 or later**.
