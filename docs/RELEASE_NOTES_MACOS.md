# Saker for macOS · v1.5.1 (Apple Silicon)

**Your movies. Your music. Right where you left off.**<br>
**你的电影，你的音乐，从上次停下的地方继续。**

<p align="center">
  <img src="https://raw.githubusercontent.com/dyucode/Saker/macos-native/assets/readme/macos/cinema-playback.png" alt="Saker for macOS playing a 4K HDR10 Blu-ray Remux" width="100%">
</p>

---

## English

### Highlights

- **Apple-Native Zero-Copy MKV Fast Path (`AVSampleBufferDisplayLayer`):** Hardware VideoToolbox 4K/8K 10-bit HEVC HDR10 decoding + `AVSampleBufferAudioRenderer` (TrueHD 7.1 / AC-3 / EAC-3 / FLAC) with seamless timestamp-preserving handoff to `libmpv` for subtitles, shaders, or PEQ.
- **Direct-Manipulation On-Canvas Subtitle Editor:** Drag subtitles directly over the live video with magnetic black-bar snapping, resize with corner handles or Trackpad pinch/scroll, switch 4 cinema/HDR styles (`Cinema White`, `HDR Soft`, `Cinema Gold`, `Glass Box`), or hold `⌥ Option + Pinch/Scroll` anytime.
- **End-to-End Pure-Rust CoreAudio AUHAL + 24-bit DoP v1.1:** Hardware bit-exact 24-bit signed-integer DoP v1.1 output for USB DACs with unified underrun-safe marker phase, 0 ms gapless playback, 64-bit 10-band PEQ + AutoEQ `.txt` import, and Apple Music-style scrolling bilingual synced lyrics.
- **120 Hz Zero-Snap-Back Seekbar & Minimalist HUD:** Smooth seekbar scrubbing with unclipped root-hosted thumbnail previews, minimalist active-only HDR/HLG/Dolby Vision badges, and Stats for Nerds tucked cleanly into right-click / Settings / `⌘I`.
- **Self-Contained 31 MB Apple Silicon DMG:** Symbol-stripped and `dlopen`-verified across all 52 Mach-O binaries.

### Measured on Apple M2 Pro (16 GB · Liquid Retina XDR)

| Workload | Saker macOS | IINA |
| :--- | ---: | ---: |
| 70.85 GiB 4K HDR10 TrueHD 7.1 MKV · `AVSampleBufferDisplayLayer` | **6.45% CPU · 140.8 MB** | 18.77% CPU · 820 MB |
| 8K (`7680×4320`) 30fps 80 Mbps 10-bit HEVC + AC-3 5.1 | **15.4% CPU · 613 MB** | — |
| 4K HEVC MP4 · `AVFoundation` | **3.20% CPU · 34 MB** | 9.95% CPU · 629 MB |
| NAS FLAC · Pure-Rust NEON · CoreAudio AUHAL | **1.65% CPU · 40 MB · 0.0 wake/s** | 6.03% CPU · 182 MB |

### Requirements
- **Apple Silicon (M1 / M2 / M3 / M4)** · **macOS 13.0 or later**

---

## 简体中文

### 版本亮点

- **Apple 原生零拷贝 MKV 极速通道（`AVSampleBufferDisplayLayer`）：** 硬件 VideoToolbox 直解 4K/8K 10-bit HEVC HDR10 + `AVSampleBufferAudioRenderer`（支持 TrueHD 7.1 / AC-3 5.1 / EAC-3 / 96 kHz FLAC），遇到字幕、着色器或均衡器时在当前精确时间戳无缝切换至 `libmpv`。
- **画布直控交互式字幕：** 直接在播放中的电影画面上上下拖动字幕位置（靠近黑边黄金线自动磁吸对齐）、拖拽四角或触控板双指捏合缩放大小，内置 4 套影院/XDR 护眼字幕风格（`影院纯白` / `HDR 柔白` / `电影暖黄` / `半透明底框`）与 `PingFang SC` 字体自动编码防乱码；看片时随时可按住 `⌥ Option + 捏合/滚轮` 快捷调字号。
- **纯 Rust NEON CoreAudio AUHAL + 端到端 24-bit DoP v1.1：** 支持外接 USB DAC 硬件 24-bit 整数 DoP v1.1 直出（统一相位防奇数帧欠载失锁）、0 ms 无缝衔接播放、64 位 10 段参量均衡器 + AutoEQ `.txt` 导入、以及 Apple Music 风格双语同步滚动歌词。
- **120 Hz 防回弹进度条与极简暗室光学 UI：** 彻底消除 NAS 拖进度条回弹与粘滞，右上角仅在 HDR10 / HLG / Dolby Vision 激活时显示极简标签，极客统计收纳至右键菜单 / 设置 / `⌘I`。
- **31 MB 自包含 Apple Silicon DMG：** 剥离冗余调试符号，全部 52 个 Mach-O 二进制与 6 大核心动态库均通过 Clean-Mac `dlopen` 与全量 5 道自动化回归门禁。

### Apple M2 Pro 实机基准数据

| 测试负载 | Saker macOS | IINA |
| :--- | ---: | ---: |
| 70.85 GiB 4K HDR10 TrueHD 7.1 MKV · `AVSampleBufferDisplayLayer` | **6.45% CPU · 140.8 MB** | 18.77% CPU · 820 MB |
| 8K (`7680×4320`) 30fps 80 Mbps 10-bit HEVC + AC-3 5.1 | **15.4% CPU · 613 MB** | — |
| 4K HEVC MP4 · `AVFoundation` | **3.20% CPU · 34 MB** | 9.95% CPU · 629 MB |
| NAS FLAC · 纯 Rust NEON · CoreAudio AUHAL | **1.65% CPU · 40 MB · 0.0 wake/s** | 6.03% CPU · 182 MB |

### 系统要求
- **Apple 芯片（M1 / M2 / M3 / M4）** · **macOS 13.0 及以上**
