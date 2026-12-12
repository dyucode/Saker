<div align="center">

<img src="../assets/brand/saker-hero-banner.png" alt="Saker 1.0 — 零唤醒 4K HDR10 影院与 WASAPI 比特完美无损音乐播放器" width="100%" />

<br />

[![Release](https://img.shields.io/github/v/release/dyucode/Saker?style=flat-square&color=FFB547&labelColor=141822)](https://github.com/dyucode/Saker/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/ci.yml?style=flat-square&label=clippy%20strict&color=238636&labelColor=141822)](https://github.com/dyucode/Saker/actions)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-1f6feb?style=flat-square&labelColor=141822)](#下载与安装)
[![Binary](https://img.shields.io/badge/binary-6.3%20MB%20native-34D399?style=flat-square&labelColor=141822)](#性能基准与竞品对比)
[![License](https://img.shields.io/badge/license-GPL--3.0-22C55E?style=flat-square&labelColor=141822)](../LICENSE)

<h3>专为 Windows 11 打造的零唤醒 4K HDR10 影院与 WASAPI 无损音乐播放器</h3>
<p>纯 <b>Rust 2024</b> + <b>Zed GPUI</b> + <code>libmpv (vo=gpu-next)</code> 原生构建 · <b>零广告 · 零遥测 · 控制栏隐藏后 <code>0.0%</code> UI CPU 占用</b></p>

<p>
  <a href="https://github.com/dyucode/Saker/releases/download/v1.0.0/Saker-Setup-1.0.0-x64.exe"><img src="../assets/readme/cta-installer.svg" alt="下载 Windows 安装版 v1.0.0" height="60" /></a>&nbsp;&nbsp;<a href="https://github.com/dyucode/Saker/releases/download/v1.0.0/Saker-Portable-1.0.0-x64.zip"><img src="../assets/readme/cta-portable.svg" alt="下载免安装绿色版 v1.0.0" height="60" /></a>
</p>

<p>
  <a href="../README.md"><b>English</b></a> ·
  <a href="#为什么选择-saker">设计理念</a> ·
  <a href="#实机界面预览">界面预览</a> ·
  <a href="#性能基准与竞品对比">竞品对比</a> ·
  <a href="#双平面零唤醒架构">底层架构</a> ·
  <a href="#快捷键一览">快捷键</a> ·
  <a href="#从源码编译">源码编译</a>
</p>

</div>

---

## 为什么选择 Saker？

macOS 用户一直拥有极简优雅的 **IINA**；而在 Windows 平台上，播放器往往在“堆满上百个嵌套菜单的传统 Win32 界面”与“数百 MB 的 Web 壳应用”之间两极分化。**Saker 1.0** 为 Windows 带来光学暗房级的原生播放体验：

<p align="center">
  <img src="../assets/readme/why-saker-bento.svg" alt="Why Saker" width="100%" />
</p>

---

## 实机界面预览

<p align="center">
  <a href="../assets/screenshots/saker-cinema-hdr.png"><img src="../assets/readme/card-cinema-hdr.png" alt="4K HDR10 影院与实时统计曲线" width="49%" /></a>&nbsp;<a href="../assets/screenshots/saker-music.png"><img src="../assets/readme/card-music-stage.png" alt="沉浸式 WASAPI 无损音乐舞台" width="49%" /></a>
</p>
<p align="center">
  <a href="../assets/screenshots/saker-welcome.png"><img src="../assets/readme/card-welcome.png" alt="极简欢迎页与一键续播" width="49%" /></a>&nbsp;<a href="../assets/screenshots/saker-about.png"><img src="../assets/readme/card-preferences.png" alt="偏好设置、系统语言自适应与检查更新" width="49%" /></a>
</p>

- **丝滑零回弹进度拖拽**：进度圆点 `1:1` 锁定显示器原生刷新率跟手移动，解码预览自动节流合并，松手绝不往回跳。
- **任意位置拖拽窗口与画中画（`P`）**：无论在窗口视频模式还是置顶画中画模式下，按住视频画面任意位置即可平滑移动窗口；双击切换全屏或还原。
- **高密度 Stats for Nerds（`I`）**：实时绘制码率、读写活动与缓冲健康度面积图，并展示硬件解码、HDR10 色彩空间、掉帧与音画同步偏移。
- **系统语言智能识别**：简体中文 Windows 系统首次启动自动显示**简体中文**，其他语言系统默认显示 **English**，可在偏好设置（`Ctrl+,`）内即时切换。

---

## 性能基准与竞品对比

<p align="center">
  <img src="../assets/readme/benchmarks-comparison.svg" alt="Saker 1.0 竞品对比" width="100%" />
</p>

---

## 双平面零唤醒架构

<p align="center">
  <img src="../assets/readme/two-plane-architecture.svg" alt="双平面零唤醒架构" width="100%" />
</p>

---

## 下载与安装

- **标准桌面安装包（推荐）**：[`Saker-Setup-1.0.0-x64.exe`](https://github.com/dyucode/Saker/releases/download/v1.0.0/Saker-Setup-1.0.0-x64.exe) — 用户级免管理员弹窗安装，支持关联 24 种音视频格式并注册至 Windows 11 默认应用。
- **绿色免安装压缩包**：[`Saker-Portable-1.0.0-x64.zip`](https://github.com/dyucode/Saker/releases/download/v1.0.0/Saker-Portable-1.0.0-x64.zip) — 零注册表写入，解压即用。

---

## 快捷键一览

<p align="center">
  <img src="../assets/readme/keyboard-shortcuts.svg" alt="快捷键一览" width="100%" />
</p>

---

## 路线图与未来发布方向

### 已完成并经真实三端硬件验证（待分阶段正式发布）

- [x] **`v1.1` — 纯 Rust 内核、单 HWND DirectComposition 与微软商店上架**：硬件 D3D11VA 进度条悬停缩略图（`< 0.4 ms`）、纯 Rust 音视频极速通道、WASAPI IEC-61937 直通能力探测与蓝牙热插拔自愈、字幕垂直位置调节（`Alt+↑/↓` + 一键黑边位）以及 Microsoft Store MSIX 打包。
- [x] **`v1.2` — 发烧级音乐引擎与专业影院体验**：32-Tap Kaiser Sinc 重采样器、ReplayGain 2.0 + 软峰值限幅器、0 样本跨曲无缝 Gapless 与下一首队列、原生 `.cue`（UTF-8/GBK）、纯 Rust DSD64/128/256（`.dsf`/`.dff`）、64 位 10 段 PEQ + AutoEQ `.txt` 导入、Bauer 耳机声场、24 段暗房 FFT 频谱与 VU 表、双语同步歌词、`Ctrl+K` 闪电音乐库；以及自动连播下一集、`Shift+N` 跳过片头、双语双字幕（`secondary-sid`）、字幕延迟 UI、视频色彩均衡器与 `Ctrl+滚轮` GPU 缩放。
- [x] **`v1.3` — 原生 Windows ARM64（`aarch64-pc-windows-msvc`）**：手写 **ARM64 NEON** SIMD 音频 DSP、按架构自动匹配 SHA-256 更新器，已于真实 `windows-11-arm` 硬件全绿验收。
- [x] **`v1.4` — 原生 macOS Apple Silicon（M 系列芯片）**：Metal GPUI 界面、Apple `VideoToolbox` 硬件解码、`CoreAudio`、ARM64 NEON DSP 与原生 `Saker.app` / `.dmg` 安装包，已于真实 `macos-15` M 芯片全绿验收。

### 未来发布方向（`v1.5+`）

- [ ] **`v1.5` — macOS 原生 CoreAudio 纯 Rust 高保真直出 & 系统媒体中心**：为 Apple Silicon 上的 `RustAudioEngine` 接入原生 CoreAudio HAL / `AudioQueue` Bit-Perfect 输出（完整解锁 macOS 原生 PEQ / 声场 / DSD / FFT 频谱），并补齐 Windows **SMTC** 与 macOS **Now Playing / 媒体键** 锁屏封面联动。
- [ ] **`v1.6` — NAS / SMB / WebDAV 与媒体服务器直连**：内置本地 NAS（SMB/WebDAV）与 Jellyfin / Emby / Plex 零拷贝直连浏览与跨设备进度同步。
- [ ] **`v1.7` — 极客画质与着色器管线**：支持用户自定义 `mpv.conf` 与一键 GLSL 着色器预设（Anime4K / FSRCNNX / KrigBilateral）、杜比视界 Profile 5/8 色调映射增强及章节可视化缩略图条。
- [ ] **`v2.0` — 官方包管理器、代码签名与 Linux Wayland 原生版**：上线 **WinGet**、**Scoop** 与 **Homebrew Cask** 官方源，完成 Apple Developer ID 公证与 SignPath OSS Windows 签名，并推出 **Linux Wayland（Vulkan + PipeWire）** 原生版本。

---

## 从源码编译

```powershell
.\scripts\fetch-libmpv.ps1
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
.\scripts\build-installer.ps1 -Version 1.0.0
```

## 开源协议

[GPL-3.0](../LICENSE) · 第三方开源组件声明：[THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md)
