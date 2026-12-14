# Playback verification · 播放验收

| 范围 | Windows x64 本地开发版 | 仍需验收 |
| --- | --- | --- |
| Signal.mkv | D3D11 呈现、暂停精确跳转、长字幕、20 轮双向切轨、20 轮重载与历史记录 | 整个应用退出重启、实际扬声器频率、异常流回滚 |
| Night.flac | 无设备时进度保持，2.3 秒覆盖一次重试 | 共享、独占与拒绝回退，蓝牙和 USB 各 10 轮，暂停后重连 |
| UHD60.mp4 | 4K HEVC 无音轨呈现与时钟推进 | 长时掉帧、功耗、低配机 |
| NAS | 可访问的 4K60 HEVC 源三次跳转，误差上限 100 ms | 断网重连、外接功放和外屏 |
| 界面 | 文本与位图避让逻辑 | 16:9、宽银幕和内嵌黑边分别测全屏、小窗、暂停、菜单、ASS 与 PGS |
| 平台 | Windows x64 开发机 | 干净安装、Windows ARM64 与 Apple Silicon 安装包 |

## Run

Run **scripts/pre-release-gate.ps1 -FixtureDir &lt;folder&gt; -RequirePlayback** from PowerShell on Windows. The script creates a separate temporary profile, prints the executable and input hashes, and retains test logs. With the strict flag, missing playback fixtures, unavailable NAS coverage or a skipped audio device check blocks the gate. Some legacy tests skip when their machine-specific samples are absent. A passing process smoke test alone cannot confirm sound or visible playback.

| Synthetic input | SHA-256 |
| --- | --- |
| Signal.mkv · 1080p24, 300 Hz stereo / 500 Hz mono, two long SRT cues | 0D2EBBB2E38BA054A112436992A9F37630216FDFF92D8F68D035BCDB2BC79ABD |
| Night.flac · 24-bit 48 kHz | 8E0A56E874A441BC6D1BA38B4799FC2B9FD5FC57A9565CE7D8D4A82A282B8C38 |
| UHD60.mp4 · HEVC 10-bit, no audio | 516A2DCCD877FCD1928E79617688CAEEEAF41B514A4E816170A81AD43A9EFAC4 |

Record the first failing run, renderer, selected source channels, actual audio endpoint, OS scaling and display mode. For each device test verify pause intent, removal, reconnect, mute and playback progress. A matching sample rate alone cannot verify exclusive mode or bit-perfect output.
