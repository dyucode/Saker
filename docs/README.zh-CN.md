<div align="center">

<img src="../assets/readme/saker-sunset.png" alt="Saker · 电影和音乐，接着上次的地方播。" width="100%">

# Saker 猎隼

**给自己收藏的电影和音乐，一个安静的 Windows 播放器。**<br>
Rust 与 GPUI 构建。开源、无广告、无需注册，观看记录留在本机。

[**下载 Windows x64 版**](https://github.com/dyucode/Saker/releases/latest)　·　[免安装 ZIP](https://github.com/dyucode/Saker/releases/download/v1.0.0/Saker-Portable-1.0.0-x64.zip)　·　[English](../README.md)

</div>

## 先放一部你熟悉的电影

打开硬盘或已挂载 NAS 里的电影。移开鼠标，控件淡出。想边看边做别的事，按 **P** 把画面留在桌面一角。遇到卡顿，按 **I** 就能查看解码方式、读取速度和缓冲情况。

再打开一张专辑。窗口会换成封面、曲目和时间轴。听到一半关掉，最近播放仍留在这台电脑上。

<p align="center">
  <a href="../assets/screenshots/saker-cinema-hdr.png"><img src="../assets/screenshots/saker-cinema-hdr.png" width="50%" alt="影院模式，左上角显示解码和缓冲信息"></a>
  <a href="../assets/screenshots/saker-music.png"><img src="../assets/screenshots/saker-music.png" width="46.5%" alt="音乐模式，封面、曲目信息和播放控件"></a>
</p>

**第一次用？** [v1.0.0 下载页](https://github.com/dyucode/Saker/releases/tag/v1.0.0)提供 Windows x64 安装包、便携包和校验文件。想先试试，解压 ZIP 后运行 `saker.exe`，让 `libmpv-2.dll` 和它留在同一目录即可。

## 为什么封面停在 02:29？

测试片里，第二句字幕从 01:30 一直显示到场景结束。暂停，跳到 02:29，画面却停在前一秒，字幕也消失了。顺着这一次跳转，我们找到了两个问题。旧画面还占着解码队列，长字幕又被截到了 30 秒。

修复后，在 Windows x64 测试机上，目标时间 **149.200 秒**，实际呈现 **149.208 秒**，那句字幕也回来了。8 毫秒是这次落点的误差，跳转等待时间另计。

| 开发中的功能，尚未发布 | 使用时有什么变化 |
| --- | --- |
| 记住你选的原声 | 下次打开同一文件，能唯一匹配时恢复上次确认的音轨、字幕选择、关闭状态和字幕延迟。 |
| 暂停也能找准画面 | 拖动时快速预览，松手后精确定位。 |
| 耳机断开时守住进度 | Windows 没有可用输出时，音乐等待设备，视频可以静音继续。 |

[实测范围](PLAYBACK-QA.md) · [接下来做什么](ROADMAP.md) · [Apple Silicon 原生开发分支](https://github.com/dyucode/Saker/tree/macos-native)

## 播放器是怎么工作的

Windows 版用 Media Foundation 与 D3D11 处理支持的视频，Rust 音频引擎通过 WASAPI 输出，兼容路径使用 [libmpv](https://mpv.io/)。[GPUI](https://www.gpui.rs/) 单独绘制界面。HDR 和音频直通还取决于片源、播放引擎与连接的设备。

[源码构建与参与开发](../CONTRIBUTING.md) · [持续集成](https://github.com/dyucode/Saker/actions/workflows/ci.yml) · [隐私](PRIVACY_POLICY.md) · [GPL-3.0](../LICENSE) · [第三方声明](../THIRD_PARTY_NOTICES.md)

## 帮我们找到下一个 02:29

遇到丢帧、字幕消失或音轨选错，欢迎[告诉我们出问题的那一秒](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml)。用中文写下复现步骤就好，请隐去个人路径和私人影片。

**如果 Saker 成了你愿意留下的播放器，点一颗 Star，让更多人发现它。**
