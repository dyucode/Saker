<div align="center">

<img src="../assets/readme/saker-hero-banner-nb.jpg" alt="Saker 猎隼 — 让影院与 Hi-Fi 相遇 · 纯 Rust 8K HDR 与无损音乐播放器" width="100%">

<br/>

[![Latest Release](https://img.shields.io/github/v/release/dyucode/Saker?style=for-the-badge&color=f59e0b&label=%E6%9C%80%E6%96%B0%E7%89%88%E6%9C%AC)](https://github.com/dyucode/Saker/releases/latest)
[![Microsoft Store](https://img.shields.io/badge/Microsoft%20Store-%E5%85%8D%E8%B4%B9%E4%B8%8B%E8%BD%BD-0078d4?style=for-the-badge&logo=microsoftstore&logoColor=white)](https://apps.microsoft.com/detail/9nh790wzfmj3)
[![Downloads](https://img.shields.io/github/downloads/dyucode/Saker/total?style=for-the-badge&color=10b981&label=%E6%80%BB%E4%B8%8B%E8%BD%BD)](https://github.com/dyucode/Saker/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/dyucode/Saker/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/%E5%86%85%E6%A0%B8-Pure%20Rust-ea580c?style=for-the-badge&logo=rust&logoColor=white)](../Cargo.toml)
[![License](https://img.shields.io/github/license/dyucode/Saker?style=for-the-badge&color=3b82f6)](../LICENSE)

### **Saker 猎隼 — 让影院与 Hi-Fi 相遇。**

**Rust 驱动的轻量无广告影音播放器 — 专为 8K60 HDR 家庭影院、高保真无损音乐、画面直拖字幕调色，以及本地 / NAS 收藏而生（原生覆盖 Windows、Linux · Jetson 与 macOS）。**

<br/>

#### 选择你的平台

<a href="https://apps.microsoft.com/detail/9nh790wzfmj3"><img src="../assets/readme/platform-windows.svg" width="32%" alt="Saker Windows 版 — 稳定版 — 微软商店下载"/></a>
<a href="https://github.com/dyucode/Saker/tree/linux"><img src="../assets/readme/platform-linux.svg" width="32%" alt="Saker Linux · Jetson 版 — 稳定版 ARM64 — 下载 .deb"/></a>
<a href="https://github.com/dyucode/Saker/releases/tag/v1.5.1-macos"><img src="../assets/readme/platform-macos.svg" width="32%" alt="Saker macOS 版 — 稳定版 v1.5.1 — 下载 DMG (31 MB)"/></a>

**Windows**（当前分支） · [Linux · Jetson](https://github.com/dyucode/Saker/tree/linux) · [macOS](https://github.com/dyucode/Saker/tree/macos-native) · [全部版本](https://github.com/dyucode/Saker/releases) · [English README](../README.md) · [路线图](ROADMAP.md)

</div>

---

## 界面展示

打开本地 4K/8K 电影、NAS 共享片源或 FLAC/DSD 无损专辑，Saker 会在无边框 **8K HDR 暗房影院** 与 **Apple Music 风格无损音乐暗房** 之间自动切换。

<div align="center">
  <a href="../assets/readme/showcase-cinema-8k-nb.jpg"><img src="../assets/readme/showcase-cinema-8k-nb.jpg" width="100%" alt="Saker 8K HDR 暗房影院 — 画面直接拖动字幕位置、6 色实时切换与智能黑边自适应"/></a>
  <br/>
  <sub><b>8K HDR 暗房影院与触手可及的字幕</b> — 画面直接上下拖动字幕（支持 <code>Alt+拖动</code> 与悬浮调节条）· 6 种影院配色实时切换 · 智能黑边防遮挡 · HDR10 / Dolby Atmos 徽标</sub>
</div>

<br/>

<table align="center">
  <tr>
    <td width="50%" align="center">
      <a href="../assets/readme/showcase-music-hifi-nb.jpg"><img src="../assets/readme/showcase-music-hifi-nb.jpg" width="100%" alt="Saker 纯 Rust 发烧音乐暗房 — WASAPI 独占多采样率协商、同步歌词与 10 段频谱"/></a>
      <br/><sub><b>发烧级无损音乐暗房</b> · FLAC / DSD256 / CUE · WASAPI 独占多采样率 DAC · 双语同步歌词</sub>
    </td>
    <td width="50%" align="center">
      <a href="../assets/readme/showcase-preferences-nb.jpg"><img src="../assets/readme/showcase-preferences-nb.jpg" width="100%" alt="Saker 分层暗房偏好设置 — 手动 10 段 64-bit 参数均衡器与 AutoEQ"/></a>
      <br/><sub><b>分层偏好设置与手动 10 段 PEQ</b> · 实时 64-bit 逐频段调音 · AutoEQ · 全景声直通</sub>
    </td>
  </tr>
</table>

---

## 为什么选择 Saker 猎隼？

<div align="center">
  <img src="../assets/readme/why-saker-bento.svg" alt="为什么选择 Saker — 纯 Rust 内核、8K60 低占用、全套 HDR 与全景声" width="100%">
</div>

* **PotPlayer / VLC / MPC-HC 的现代开源替代品**：基于 **Rust + Direct3D 11 + WASAPI + GPUI**（兼容路径 `libmpv`）从零构建，在 Windows 上提供媲美 IINA / Apple Music 的暗房设计品质，**100% 开源无广告、无账号、无遥测**。
* **不吃配置，老电脑与 8K 主机通吃**：采用通用 `x86-64` 基线 + 运行时 AVX2/FMA SIMD 自动分派，待机 **<25 MB 内存 / <0.25% CPU**，核显 4 核电脑也能流畅看 4K/8K60，控台淡出后界面层 **0 Hz 静默**。
* **专为影迷与 NAS 收藏者打磨**：
  * **主流 HDR 与空间音频**：完整支持 HDR10 / HLG / Dolby Vision 识别与色调映射，支持 HDMI WASAPI 独占直通点亮功放/回音壁的 **Dolby Atmos / TrueHD / DTS:X**。
  * **直接在画面上拖动字幕与换色**：直接在视频画面上拖字幕（或任意位置 `Alt+拖动` / 悬浮条）实时调整高度，一键切换 **6 种影院文字字幕配色**，叠加 **智能黑边防遮挡**（SRT/ASS 与蓝光 PGS 位图字幕自动落入底部黑边）与双语双字幕。
  * **跨剧集智能记忆**：追剧切到下一集（`S01E01` → `S01E02`、`第01集` → `第02集`）自动继承原声语种、简/繁字幕偏好与字幕延迟，自动避开导演评论轨。
  * **为流畅而设计（UI 线程零阻塞）**：多音轨/章节查询、NAS `.cue` 解析与 mpv 属性写入全面后台异步化，64 轨 4K 蓝光原盘切集、开菜单依然丝滑零卡顿。
* **内置纯 Rust 发烧级无损音乐引擎**：
  * 原生支持 **FLAC / ALAC / WAV / AIFF / MP3 / AAC / DSD64–256（`.dsf`/`.dff`）** 与 **`.cue`** 分轨，经无锁 **WASAPI**（共享/独占，支持**保高频多采样率 DAC 协商**）输出。
  * 内置 **手动 10 段 64 位参数均衡器（PEQ）**（实时逐频段调节 + Harman 曲线 + AutoEQ / EqualizerAPO `.txt` 导入）、**32 抽头 Kaiser-Sinc 重采样**（>100 dB 阻带衰减）、**Bauer 耳机交叉馈送**、**ReplayGain 2.0** 与 **双语 `.lrc` 同步歌词**。

---

## 实机硬件性能基准对比

<div align="center">
  <img src="../assets/readme/benchmarks-comparison.svg" alt="Saker 与 VLC / PotPlayer / MPC-HC / mpv.net 性能对比" width="100%">
</div>

> 数据来自 Windows x64 真机同条件测试（8K60 10-bit 200 Mbps HEVC、低配 4 核 CPU、96kHz/24-bit FLAC）。完整可复现验收矩阵见 [PLAYBACK-QA.md](PLAYBACK-QA.md)。

---

## 双平面纯 Rust 架构

<div align="center">
  <img src="../assets/readme/two-plane-architecture.svg" alt="Saker 双平面纯 Rust 架构图" width="100%">
</div>

视频硬解呈现（Media Foundation + D3D11 DirectComposition，生僻格式自动回退 `libmpv`）与 **GPUI** 控制层、无锁 **WASAPI** 音频线程完全解耦——界面交互绝不拖累视频帧率，也不引发音乐爆音。

---

## 各平台一览

每个平台都有自己的原生界面和独立分支，在各自系统上都是原生体验。

| | **Windows** | **Linux · NVIDIA Jetson** | **macOS** |
| :--- | :--- | :--- | :--- |
| **状态** | 稳定版 · 微软商店 | 稳定版 · ARM64 `.deb` | 稳定版 · Apple Silicon DMG |
| **分支** | [`main`](https://github.com/dyucode/Saker/tree/main) | [`linux`](https://github.com/dyucode/Saker/tree/linux) | [`macos-native`](https://github.com/dyucode/Saker/tree/macos-native) |
| **界面** | Rust + GPUI | Rust + GTK4 / libadwaita | Swift + AppKit |
| **硬件解码** | D3D11VA · 最高 8K60 | NVDEC（`nvv4l2decoder`）· 4K60 | VideoToolbox · 最高 8K 10-bit HEVC |
| **渲染** | D3D11 DirectComposition | NV12 双纹理 OpenGL | `AVSampleBufferDisplayLayer` / `AVFoundation` |
| **音频** | 纯 Rust WASAPI · 全景声 / DTS:X 直通 | GStreamer / PipeWire · libmpv | 纯 Rust NEON · CoreAudio AUHAL · 24-bit DoP |
| **兼容引擎** | libmpv | libmpv（RMVB、WMV、FLV、AVI…） | libmpv（字幕、着色器、PEQ） |
| **安装方式** | [微软商店](https://apps.microsoft.com/detail/9nh790wzfmj3) · [安装包 / 便携版](https://github.com/dyucode/Saker/releases/latest) | [`.deb` 安装包](https://github.com/dyucode/Saker/releases?q=linux&expanded=true) | [Apple Silicon DMG（31 MB）](https://github.com/dyucode/Saker/releases/tag/v1.5.1-macos) |

---

## 下载与快速上手

### Windows x64（推荐 — v1.5.1）

| 安装包 | 适用场景 | 下载链接 |
| :--- | :--- | :--- |
| **Microsoft Store 微软商店（免费）** | 一键安全安装，微软商店自动更新 | [**前往 Microsoft Store 获取 Saker Player**](https://apps.microsoft.com/detail/9nh790wzfmj3) |
| **标准安装包（`.exe`）** | 桌面安装，自动关联常见音视频格式 | [**Saker-Setup-1.5.1-x64.exe**](https://github.com/dyucode/Saker/releases/download/v1.5.1/Saker-Setup-1.5.1-x64.exe) |
| **免安装便携版（`.zip`）** | 解压即用，零注册表残留 | [**Saker-Portable-1.5.1-x64.zip**](https://github.com/dyucode/Saker/releases/download/v1.5.1/Saker-Portable-1.5.1-x64.zip) |
| **校验文件** | SHA-256 完整性校验 | [**SHA256SUMS.txt**](https://github.com/dyucode/Saker/releases/download/v1.5.1/SHA256SUMS.txt) |

<details>
<summary><b>常用快捷键速查</b></summary>
<br/>
<div align="center">
  <img src="../assets/readme/keyboard-shortcuts.svg" alt="Saker 快捷键速查" width="100%">
</div>
</details>

<details>
<summary><b>从源码构建（开发者）</b></summary>

```powershell
git clone https://github.com/dyucode/Saker.git
cd Saker
.\scripts\fetch-libmpv.ps1 -Arch x64
cargo run --release
```

详见 [CONTRIBUTING.md](../CONTRIBUTING.md)。

</details>

### Linux · NVIDIA Jetson（ARM64）

已在 Jetson Orin Nano Super（Ubuntu 24.04 / JetPack 7）实机验证。从 [Linux 版本页](https://github.com/dyucode/Saker/releases?q=linux&expanded=true) 下载最新的 `saker_*_arm64.deb`，然后执行：

```bash
sudo apt install ./saker_*_arm64.deb
```

源码、实测数据与构建说明见 [`linux`](https://github.com/dyucode/Saker/tree/linux) 分支。

### macOS · Apple Silicon（v1.5.1）

已在 **Apple M2 Pro（macOS 13+）** 实机验证：采用 Apple 原生零拷贝 `AVSampleBufferDisplayLayer`（支持 4K/8K 10-bit HEVC HDR10 + TrueHD/AC-3/EAC-3/FLAC）、纯 Rust NEON CoreAudio AUHAL + 24-bit DoP v1.1，以及画布内直控交互式字幕。

- 直接下载自包含安装包 [**Saker-1.5.1-macos-arm64.dmg（31 MB）**](https://github.com/dyucode/Saker/releases/download/v1.5.1-macos/Saker-1.5.1-macos-arm64.dmg)（[发布说明与校验](https://github.com/dyucode/Saker/releases/tag/v1.5.1-macos)），将 **Saker.app** 拖入 **Applications** 即可使用。
- 源码、M2 Pro 基准测试数据与构建说明见 [`macos-native`](https://github.com/dyucode/Saker/tree/macos-native) 分支。

---

<div align="center">

**如果 Saker 成了你愿意长期留在桌面的播放器，点一颗 ⭐ Star 可以帮助更多人发现它！**

[提交 Bug](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) · [功能建议](https://github.com/dyucode/Saker/issues/new?template=feature_request.yml) · [隐私声明](PRIVACY_POLICY.md) · [GPL-3.0 协议](../LICENSE) · [第三方声明](../THIRD_PARTY_NOTICES.md)

</div>
