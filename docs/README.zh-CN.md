<div align="center">

<img src="../assets/readme/saker-hero-banner.svg" alt="Saker — 不吃配置的 8K HDR 与杜比全景声原生播放器" width="100%" />

<br />

[![Release](https://img.shields.io/github/v/release/dyucode/Saker?style=flat-square&color=FFB547&labelColor=141822)](https://github.com/dyucode/Saker/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/dyucode/Saker/ci.yml?style=flat-square&label=三平台%20CI&color=238636&labelColor=141822)](https://github.com/dyucode/Saker/actions)
[![Platforms](https://img.shields.io/badge/支持平台-Win%20x64%20%C2%B7%20Win%20ARM64%20%C2%B7%20macOS%20M-1f6feb?style=flat-square&labelColor=141822)](#安装方式)
[![8K CPU](https://img.shields.io/badge/8K60%20200Mbps-0.85%25%20CPU-34D399?style=flat-square&labelColor=141822)](#实测性能对比)
[![License](https://img.shields.io/badge/开源协议-GPL--3.0-22C55E?style=flat-square&labelColor=141822)](../LICENSE)

<h3>纯 Rust 底层内核 · 不吃配置的 8K HDR 与杜比全景声原生播放器</h3>
<p>底层全栈采用 <b>纯 Rust 原生内核</b> 与 <b>Zed GPUI</b>（零 GC 卡顿、零 Electron / .NET 运行库臃肿）· <b>老电脑与轻薄本也能丝滑硬解 8K</b> · <b>100% 免费无广告 · 静默界面 <code>0.0%</code> CPU</b></p>

<p>
  <a href="https://github.com/dyucode/Saker/releases/latest"><img src="../assets/readme/cta-installer.svg" alt="下载最新版" height="60" /></a>&nbsp;&nbsp;<a href="https://apps.microsoft.com/search?query=Saker+Player"><img src="../assets/readme/cta-portable.svg" alt="从微软商店获取" height="60" /></a>
</p>

<p>
  <a href="#为什么选择-saker">为什么选择 Saker</a> ·
  <a href="#全栈影院-hdr-与全景声底层支持">HDR 与全景声</a> ·
  <a href="#实测性能对比">实测对比</a> ·
  <a href="#界面预览">界面预览</a> ·
  <a href="#双平面零唤醒架构">架构设计</a> ·
  <a href="#安装方式">安装方式</a> ·
  <a href="../README.md"><b>English</b></a>
</p>

</div>

---

## 为什么选择 Saker？

看一场 4K/8K 高码率电影，不应该让笔记本风扇起飞、吃掉 4 GB 内存，也不应该逼着用户折腾几小时的分离器和渲染器设置。**Saker** 底层采用 **纯 Rust 原生内核**（内存安全、无垃圾回收停顿、无 Electron/WebView/.NET 运行库开销，搭配无锁原子调度与手写 AVX2/NEON SIMD 汇编级加速）与零唤醒 GPU 合成，把极致画质和极低资源占用同时做到位：

<p align="center">
  <img src="../assets/readme/why-saker-bento.svg" alt="为什么选择 Saker — 不吃配置、真 8K60 管线、全栈 HDR 与全景声" width="100%" />
</p>

---

## 全栈影院 HDR 与全景声底层支持

开箱即用，无需手动配置滤镜与插件；并且只在当前显示器和音频硬件**真实开启**对应模式时弹出 Apple TV 风格纯白状态徽章，绝不虚标：

- **主流影院 HDR 全家桶**
  - **HDR10 (`PQ / BT.2020`)**：系统级原生 HDR 直出（Windows `D3D11 Flip` / macOS `Metal EDR`）
  - **HLG (`ARIB STD-B67`)**：原生广电 HLG 到 PQ HDR10 光学转换
  - **HDR10+ (`ST.2094-40`)**：逐帧动态元数据解析 + **BT.2390 EETF** 高光滚降
  - **Dolby Vision（杜比视界 Profile 5 / Profile 8 RPU）**：原生色彩矩阵与动态色调映射
- **空间音频源码直通 & 纯 Rust Hi-Fi**
  - 支持 **Dolby Atmos / TrueHD**、**DTS:X / DTS-HD MA**、**E-AC-3 / AC-3** 底层 **WASAPI 独占** 与 **IEC-61937** HDMI 源码直通，并支持蓝牙音响/功放热插拔自动恢复出声
  - 纯 Rust 手写 **AVX2+FMA / ARM64 NEON** SIMD 音频引擎：96kHz/24-bit 无损 FLAC 仅占 **0.087% CPU**；内置 64 位 10 段参数均衡器（支持 AutoEQ `.txt`）、Bauer 交叉馈送、ReplayGain 2.0、0 采样无缝切歌、`.cue` 分轨及原生 **DSD64/128/256**
- **为日常观影打磨的细节**
  - **字幕自动贴合黑边**：自动区分文本字幕（SRT/ASS）与蓝光位图字幕（PGS/VobSub），加载时自动缩放并沉入底部黑边中央不遮画面，随时支持手动微调字号与位置
  - **三档硬件自适应（Ultra / Balanced / Eco）+ 软解兜底**：老旧核显与低配轻薄本自动降负载，不支持硬解时无缝切换多线程软解，不卡顿不黑屏
  - **零回弹进度条 & 画中画（`P`）**：拖拽跟手无回跳、硬件解码悬停缩略图、双语字幕与透明极客监控面板（`I`）

---

## 实测性能对比

*基于 Windows 11 24H2 真实硬件基准测试（包含 4 核限核低配环境测试，以及 `7680×4320` 60fps 10-bit HEVC HDR10 `200.5 Mbps` 真 8K 母带实测）：*

<p align="center">
  <img src="../assets/readme/benchmarks-comparison.svg" alt="Saker 与主流播放器实测对比" width="100%" />
</p>

| 真实测试场景 | Saker（纯 Rust 原生） | 传统老牌 Win32 播放器 | 实测优势 |
| :--- | :---: | :---: | :---: |
| **8K60 10-bit HEVC HDR10（`200.5 Mbps`）** | **`0.85%` CPU · `646.7 MB` 内存** | `63.63%` CPU · `4,092.6 MB` 内存 | **CPU 省 75 倍 · 内存省 6.3 倍** |
| **低配 4 核电脑 · `71 GB` 4K HDR 蓝光原盘** | **`2.80%` CPU** | `20.68%` CPU | **CPU 省 7.4 倍** |
| **96kHz / 24-bit Hi-Res FLAC 无损音乐** | **`0.087%` CPU** | `~0.60%` CPU | **CPU 省约 7 倍** |
| **控制栏隐藏时的界面开销** | **`0.0%` CPU（`0` 次/秒唤醒）** | `0.5% – 1.2%` CPU | **真正零唤醒** |

---

## 界面预览

<p align="center">
  <a href="../assets/screenshots/saker-cinema-hdr.png"><img src="../assets/readme/card-cinema-hdr.png" alt="4K/8K HDR 影院模式" width="49%" /></a>&nbsp;<a href="../assets/screenshots/saker-music.png"><img src="../assets/readme/card-music-stage.png" alt="无损音乐舞台" width="49%" /></a>
</p>
<p align="center">
  <a href="../assets/screenshots/saker-welcome.png"><img src="../assets/readme/card-welcome.png" alt="极简启动与断点续播" width="49%" /></a>&nbsp;<a href="../assets/screenshots/saker-about.png"><img src="../assets/readme/card-preferences.png" alt="层级化设置与多语言" width="49%" /></a>
</p>

---

## 双平面零唤醒架构

<p align="center">
  <img src="../assets/readme/two-plane-architecture.svg" alt="Saker 双平面零唤醒架构图" width="100%" />
</p>

---

## 安装方式

- **Windows 10 / 11（`x64` 与原生 `ARM64`）**：支持 **Microsoft Store 微软商店**（沙盒安全安装、自动更新）、标准安装包（用户级免管理员权限）以及绿色免安装便携版。
- **macOS Apple Silicon（M1 / M2 / M3 / M4）**：提供独立打包的原生 `Saker.app` / `.dmg`（Metal GPUI + `VideoToolbox` + `CoreAudio`，内置全部解码依赖，无需安装 Homebrew）。

---

## 开源协议与声明

[GPL-3.0](../LICENSE) · 第三方组件声明：[THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) · 核心驱动：[`libmpv`](https://mpv.io/) 与 [Zed GPUI](https://www.gpui.rs/)。
*Dolby、Dolby Vision、Dolby Atmos 为 Dolby Laboratories 的注册商标；DTS、DTS:X 为 DTS, Inc. 的注册商标。Saker 为独立开源媒体播放器，支持标准封装解码与硬件源码直通。*
