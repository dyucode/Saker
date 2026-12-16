<div align="center">

<img src="https://raw.githubusercontent.com/dyucode/Saker/main/assets/readme/saker-sunset.png" alt="Saker Linux · Jetson 版" width="100%">

# Saker Linux · Jetson 版

**8 GB 内存、5 W 功耗的边缘计算板，也能流畅播放 4K。**<br>
界面用 Rust + GTK4，视频走 NVDEC 硬解，其余格式交给 libmpv。

[Windows](https://github.com/dyucode/Saker/blob/main/docs/README.zh-CN.md) · **Linux · Jetson**（当前分支） · [macOS](https://github.com/dyucode/Saker/tree/macos-native) · [Linux 版本下载](https://github.com/dyucode/Saker/releases?q=linux&expanded=true) · [English](../README.md)

</div>

## 安装

从 [Linux 版本页](https://github.com/dyucode/Saker/releases?q=linux&expanded=true) 下载最新的 `saker_*_arm64.deb`，然后执行：

```bash
sudo apt install ./saker_*_arm64.deb
```

装好后在应用列表里就能找到 Saker，文件管理器里双击视频（包括 `.rmvb`、`.wmv`、`.flv`）即可用它打开。

## 特点

- **Jetson 硬件解码**：H.265/HEVC（8/10-bit）、H.264、AV1、VP9 通过 GStreamer `nvv4l2decoder` 走 NVDEC 硬解，再经 VIC 硬件缩放和 NV12 OpenGL 渲染，CPU 几乎空闲。
- **NAS 上的 4K 蓝光原盘**：PGS 位图字幕不再卡死管线；网络共享使用 1 MiB 预读和 32 MiB / 5 秒缓冲。
- **老格式照样能放**：RMVB、RM、WMV、FLV、AVI、MPEG、VOB 直接交给内置 libmpv；GStreamer 遇到解不了的文件会自动切到 libmpv 继续播放。
- **原生 GNOME 体验**：单层深色标题栏、纯黑画布、悬浮 Stats for Nerds（`I` 键）、原生字幕层、音轨/字幕菜单和断点续播。

## 实机测试

Jetson Orin Nano Super 8 GB · Ubuntu 24.04 · JetPack 7 · 2560×1440 显示器。

| 片源 | 解码 | 结果 |
|---|---|---|
| 4K60 HEVC 8-bit | NVDEC | 整机 CPU 约 9.5%，零丢帧 |
| 4K60 HEVC 10-bit（Main 10） | NVDEC | 整机 CPU 约 10.5%，零丢帧 |
| 4K 蓝光原盘 66 Mbps，经 AFP 网络共享 | NVDEC + NV12 渲染 | 稳定 24.00 fps，0 丢帧，整板 4.9 W |

其他 ARM64 / x86-64 Linux 机器会使用 libmpv 引擎，可以正常运行，但还没有做过性能测试。

## Jetson 蓝牙

JetPack 默认屏蔽了 Intel AX200 蓝牙驱动，也关闭了蓝牙音频。要连接蓝牙耳机或音箱：

```bash
sudo bash scripts/fix-jetson-bluetooth.sh
```

重启后依然有效，之后在 **设置 → 蓝牙** 里配对即可。

## 从源码构建

```bash
sudo apt install libgtk-4-dev libadwaita-1-dev libmpv2 \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
cargo run --release --manifest-path saker-linux/Cargo.toml
bash packaging/debian/build-deb.sh   # 生成 dist/saker_<版本>_arm64.deb
```

需要 Rust 1.88 及以上。每次推送到本分支都会在 GitHub ARM64 runner 上自动编译并打包，见 [linux-ci.yml](../.github/workflows/linux-ci.yml)。

## 反馈问题

[提交 Issue](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml)，请附上板子型号、JetPack 版本、片源编码和分辨率，以及 Stats for Nerds（`I` 键）里显示的信息。

[GPL-3.0](../LICENSE) · [第三方声明](../THIRD_PARTY_NOTICES.md)
