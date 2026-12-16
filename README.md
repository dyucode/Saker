<div align="center">

<img src="https://raw.githubusercontent.com/dyucode/Saker/main/assets/readme/saker-sunset.png" alt="Saker — Your movies. Your music. Right where you left off." width="100%">

# Saker for Mac

**A native Apple Silicon player in development.**<br>
Swift and AppKit for the window. Rust and CoreAudio for music. libmpv for video.

[Windows](https://github.com/dyucode/Saker) · [Linux · Jetson](https://github.com/dyucode/Saker/tree/linux) · **macOS** (this branch) · [Builds and tests](https://github.com/dyucode/Saker/actions/workflows/ci.yml?query=branch%3Amacos-native) · [简体中文](docs/README.zh-CN.md)

</div>

## Pick up where you left off

Reopen a film with the same soundtrack, subtitles and delay when the track labels uniquely match. With no CoreAudio device available, the native music engine waits for output. An exclusive indicator requires an actual hardware lock.

This branch targets **Apple Silicon and macOS 13 or later**. A DMG attached to a successful workflow is a development artifact. Check the [release page](https://github.com/dyucode/Saker/releases) for public downloads.

## Build and check

With Xcode, Homebrew and stable Rust installed, run these commands on an Apple Silicon Mac.

~~~sh
brew install mpv dylibbundler
rustup target add aarch64-apple-darwin
cargo test --manifest-path rust-core/Cargo.toml
bash scripts/build-macos.sh
swift test
~~~

The build script puts the app and disk image in `dist/`. See [the workflow](.github/workflows/ci.yml) for the media fixtures used by integration tests.

## Test with your setup

Try changing tracks while paused, closing a film and reopening it. For music, compare built-in speakers with your usual audio interface. [Report a problem](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) with your Mac model, macOS version and the timestamp where it happened. Omit private filenames and addresses.

[GPL-3.0](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
