<div align="center">

<img src="../assets/readme/saker-sunset.png" alt="Saker · 电影和音乐，接着上次的地方播。" width="100%">

# Saker 猎隼

**基于纯 Rust 内核打造的轻量级 Windows 8K 影院与无损音乐播放器。**<br>
Rust + Direct3D 11 + WASAPI + GPUI 构建。不吃配置、开源、无广告、无需注册，观看记录只留在本机。

[**下载 v1.5.1 安装包 (Windows x64)**](https://github.com/dyucode/Saker/releases/download/v1.5.1/Saker-Setup-1.5.1-x64.exe)　·　[**免安装便携版 ZIP**](https://github.com/dyucode/Saker/releases/download/v1.5.1/Saker-Portable-1.5.1-x64.zip)　·　[全部版本](https://github.com/dyucode/Saker/releases/latest)　·　[English](../README.md)

</div>

## 先放一部你熟悉的电影或无损专辑

打开本地硬盘或已挂载 NAS 里的 4K/8K 电影。移开鼠标，控件干净淡出。想边看边办公，按 **P** 开启画中画；想看底层解码与缓冲状态，按 **I** 打开极客统计面板。

再打开一张 FLAC、AIFF、WAV 或 DSD 无损专辑，窗口自动切换为暗房音乐界面，支持内嵌封面、双语 `.lrc` 同步歌词、64 位 10 段参数均衡器（支持 AutoEQ `.txt` 导入）与 Bauer 耳机交叉馈送。

<p align="center">
  <a href="../assets/screenshots/saker-cinema-hdr.png"><img src="../assets/screenshots/saker-cinema-hdr.png" width="50%" alt="影院模式，左上角显示解码和缓冲信息"></a>
  <a href="../assets/screenshots/saker-music.png"><img src="../assets/screenshots/saker-music.png" width="46.5%" alt="音乐模式，封面、曲目信息和播放控件"></a>
</p>

**第一次用？** [v1.5.1 Windows x64 发布页](https://github.com/dyucode/Saker/releases/tag/v1.5.1)提供标准安装包、免安装便携 ZIP 和 SHA-256 校验文件。安装包采用通用 `x86-64` 指令基线 + 运行时 AVX2/FMA 自动分派，无论老旧低配 4 核电脑还是高性能主机都能稳定流畅运行。

## v1.5.1（Windows x64）核心特性

| 特性 | 使用时有什么变化 |
| --- | --- |
| **纯 Rust 原生内核 · 不吃配置** | Rust + D3D11 + WASAPI 轻量底层并配合 `libmpv` 自动兼容回退，低配 4 核核显依然轻快流畅，同时轻松驾驭 4K/8K 高码率片源。 |
| **主流 HDR 与全景声直通** | 全面支持 HDR10 / HLG / Dolby Vision 识别与色调映射，支持经由 HDMI WASAPI 独占直通点亮功放/回音壁的 Dolby Atmos、TrueHD 与 DTS:X。 |
| **智能黑边防遮挡字幕** | 自动适配文本字幕（`SRT`/`ASS`）与 **蓝光 `PGS` 位图字幕** 的字号与垂直位置，将双行字幕收纳进底部黑边，减少对画面人物的遮挡。 |
| **跨剧集智能偏好继承** | 重开同一文件或自动播到下一集时，智能继承上次选中的原声语种、简/繁字幕偏好（含关闭状态）与字幕延迟，自动避开导演评论轨。 |
| **暂停精确跳转（02:29 修复）** | 暂停状态下拖动与跳转精准落帧（`149.200 秒` 目标实落 `149.208 秒`），并完整保留长时段 Matroska 字幕，不再被截断。 |
| **无损音乐与原子防丢存储** | 原生支持 FLAC/ALAC/WAV/AIFF/MP3/AAC/DSD64–256 与 32 抽头 Kaiser-Sinc 重采样，拔掉耳机自动保护进度，历史记录与配置采用原子写入防损坏。 |

[实测范围](PLAYBACK-QA.md) · [路线图](ROADMAP.md) · [Apple Silicon 原生开发分支](https://github.com/dyucode/Saker/tree/macos-native)

## 底层架构

Windows 版采用双平面隔离架构：视频渲染由 Media Foundation + Direct3D 11 DirectComposition 独立驱动，无损音乐由纯 Rust WASAPI 引擎直出，生僻格式自动无缝回退 [libmpv](https://mpv.io/)，界面由 [GPUI](https://www.gpui.rs/) 独立绘制，控台淡出后界面层零多余唤醒。

[源码构建与参与开发](../CONTRIBUTING.md) · [持续集成](https://github.com/dyucode/Saker/actions/workflows/ci.yml) · [隐私](PRIVACY_POLICY.md) · [GPL-3.0](../LICENSE) · [第三方声明](../THIRD_PARTY_NOTICES.md)

## 问题反馈

如果遇到丢帧、字幕异常或特定片源问题，欢迎[提交 Issue](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) 附上时间戳与复现步骤。

**如果 Saker 成了你愿意留下的主力播放器，点一颗 Star，让更多人发现它。**
