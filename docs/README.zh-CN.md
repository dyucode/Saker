<div align="center">

<img src="https://raw.githubusercontent.com/dyucode/Saker/main/assets/readme/saker-sunset.png" alt="Saker 猎隼" width="100%">

# Saker 猎隼 · Mac 原生版

**为 Apple Silicon 开发的影音播放器。**<br>
Swift 和 AppKit 构建界面，Rust 与 CoreAudio 处理音乐，libmpv 播放视频。

[Windows](https://github.com/dyucode/Saker/blob/main/docs/README.zh-CN.md) · [Linux · Jetson](https://github.com/dyucode/Saker/tree/linux) · **macOS**（当前分支） · [构建与测试](https://github.com/dyucode/Saker/actions/workflows/ci.yml?query=branch%3Amacos-native) · [English](../README.md)

</div>

## 接着上次的地方播

重新打开一部电影，能唯一匹配轨道时，恢复上次的原声、字幕选择和字幕延迟。没有可用音频输出时，原生音乐引擎会等待设备。取得硬件独占权限后才显示独占状态。

本分支面向 **Apple Silicon 与 macOS 13 及以上版本**。工作流生成的 DMG 供开发测试，公开下载以[发布页](https://github.com/dyucode/Saker/releases)为准。

## 本地构建

在安装了 Xcode、Homebrew 与稳定版 Rust 的 Apple Silicon Mac 上执行以下命令。

~~~sh
brew install mpv dylibbundler
rustup target add aarch64-apple-darwin
cargo test --manifest-path rust-core/Cargo.toml
bash scripts/build-macos.sh
swift test
~~~

应用与磁盘镜像位于 `dist/`。集成测试使用的样片生成方式见[工作流](../.github/workflows/ci.yml)。

## 欢迎试用反馈

试试暂停时换轨、关闭影片再打开，或在内置扬声器和常用音频设备之间切换。[反馈问题时](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml)请写明 Mac 型号、系统版本和出问题的时间点，隐去私人文件名与地址。

[开源协议](../LICENSE) · [第三方声明](../THIRD_PARTY_NOTICES.md)
