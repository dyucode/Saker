<div align="center">

<img src="assets/readme/saker-sunset.png" alt="Saker — Your movies. Your music. Right where you left off." width="100%">

# Saker

**An open-source Windows player for the movies and music you own.**<br>
Built with Rust and GPUI. No ads, no account, no viewing telemetry.

[**Download for Windows x64**](https://github.com/dyucode/Saker/releases/latest)　·　[Portable ZIP](https://github.com/dyucode/Saker/releases/download/v1.0.0/Saker-Portable-1.0.0-x64.zip)　·　[简体中文](docs/README.zh-CN.md)

</div>

## Try it with a film you know

Open a movie from your drive or a mounted NAS share. Move the pointer away and let the controls fade. Press **P** to keep the film in a corner while you work, or **I** to see which decoder is running and whether the buffer is keeping up.

Open an album next. The window switches to artwork, track details and a timeline. Your recent files stay on this computer.

<p align="center">
  <a href="assets/screenshots/saker-cinema-hdr.png"><img src="assets/screenshots/saker-cinema-hdr.png" width="50%" alt="Video playback with the decoder, bitrate and buffer overlay open"></a>
  <a href="assets/screenshots/saker-music.png"><img src="assets/screenshots/saker-music.png" width="46.5%" alt="Music view with album art, track details and playback controls"></a>
</p>

**First time here?** The [v1.0.0 release](https://github.com/dyucode/Saker/releases/tag/v1.0.0) includes a Windows x64 installer, a portable ZIP and checksums. To try it without installing, extract the ZIP and run `saker.exe` next to `libmpv-2.dll`.

## What happens at 02:29?

In our test film, a subtitle starts at 01:30 and stays on screen for the rest of the scene. Pause and jump to 02:29. The old player landed a second early and lost the line. That single jump exposed two problems, a decoder queue holding old frames and a 30-second cap on subtitle duration.

**On the development branch**, the frame landed at **149.208 s** for a **149.200 s** request. The subtitle was there. These are media timestamps from one Windows x64 test, not seek latency.

| On `main` · not yet released | What changes for you |
| --- | --- |
| Pick a soundtrack once | Reopening the same file restores the last confirmed audio track, subtitle choice and timing offset when the tracks can be matched uniquely. |
| Scrub a long scene | Drag for a quick preview. Release for a precise seek, even while paused. |
| Unplug your headphones | If Windows has no usable output, music waits. Video can keep playing silently. |

[Playback test matrix](docs/PLAYBACK-QA.md) · [What we’re testing next](docs/ROADMAP.md) · [Apple Silicon development](https://github.com/dyucode/Saker/tree/macos-native)

## Under the hood

The Windows player uses Media Foundation and D3D11 for supported video, a Rust audio path with WASAPI, and [libmpv](https://mpv.io/) for compatibility. [GPUI](https://www.gpui.rs/) draws the controls separately from the video. HDR and audio passthrough depend on the source, backend and connected hardware.

[Build from source](CONTRIBUTING.md) · [CI runs](https://github.com/dyucode/Saker/actions/workflows/ci.yml) · [Privacy](docs/PRIVACY_POLICY.md) · [GPL-3.0](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)

## Help us find the next 02:29

If a scene skips, a subtitle disappears or the wrong language comes back, [tell us the exact timestamp](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml). A short reproduction is enough. Keep personal paths and private media out of public issues.

**If Saker earns a spot on your desktop, a star helps more people find it.**
