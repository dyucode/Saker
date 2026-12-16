# What we’re working on · 开发路线

[Stable downloads](https://github.com/dyucode/Saker/releases/latest) · [Windows development](https://github.com/dyucode/Saker/tree/main) · [Linux · Jetson development](https://github.com/dyucode/Saker/tree/linux) · [Apple Silicon development](https://github.com/dyucode/Saker/tree/macos-native)

## Now · 回到上次离开的那一秒

The Windows development branch remembers track choices and subtitle timing for the same file. We’re testing what happens when a track disappears, two tracks share a name, or the audio device changes mid-scene.

- **Playback** — verify pause, seek and resume after a full app restart and after reconnecting a network share.
- **Audio** — exercise shared output, refused exclusive requests, USB and Bluetooth changes. Check that reconnecting a device respects manual pause.
- **Subtitles** — compare text and bitmap subtitles in full screen, windowed playback and picture-in-picture.

当前优先验证完整重启、网络重连和音频设备切换。尤其关注暂停后接入耳机，以及宽银幕和小窗里字幕是否挡住时间轴。

## Next · 更多设备上的真实表现

Compare the same scenes on integrated graphics and discrete GPUs. Record time to first frame, seek error, stalls and dropped frames separately. Verify Windows ARM64 and the native Apple Silicon app on their own hardware.

用同一批片源比较核显和独显。首帧耗时、跳转误差、卡顿和丢帧分别记录。Windows ARM64 和原生 Mac 版分别验收。

## Later · 一个仓库，三个平台

Today each platform lives on its own branch (`main`, `linux`, `macos-native`). Once the shared Rust playback core is extracted and the Mac edition is stable, we plan to merge them into a single branch with `platforms/windows`, `platforms/linux` and `platforms/macos` folders on top of one `core/`.

目前三个平台分别在独立分支开发。等共享的 Rust 播放内核抽离完成、Mac 版稳定后，计划合并为单一分支：一个 `core/`，加上 `platforms/windows`、`platforms/linux`、`platforms/macos` 三个目录。

## Help us choose · 参与决定优先级

[Request a feature](https://github.com/dyucode/Saker/issues/new?template=feature_request.yml) with one real viewing or listening example. A language pair, a subtitle format or a specific device often tells us more than a long list of features.

欢迎用中文说说你在哪一步遇到了麻烦。以上是开发方向，发布日期以 [Releases](https://github.com/dyucode/Saker/releases) 为准。
