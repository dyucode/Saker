<div align="center">

<img src="https://raw.githubusercontent.com/dyucode/Saker/main/assets/readme/keynote-macos.png" alt="Saker for Mac — Native to Apple Silicon. Swift & AppKit, Rust NEON CoreAudio, VideoToolbox." width="100%">

<br/>

[Windows](https://github.com/dyucode/Saker) · [Linux · Jetson](https://github.com/dyucode/Saker/tree/linux) · **macOS** (this branch) · [Builds & Tests](https://github.com/dyucode/Saker/actions/workflows/ci.yml?query=branch%3Amacos-native)

<sub>Open-source GPL-3.0 · Apple Silicon · macOS 13+ · Swift + AppKit + Pure-Rust NEON Core</sub>

</div>

---

## Designed for Apple Silicon.

- **True native AppKit window.** No Electron, no cross-platform chrome — native macOS window controls, trackpad gestures, frosted HUD, and Retina icon craft.
- **Pure-Rust ARM64 NEON audio core.** Static `libsaker_core.a` linked directly into Swift for CoreAudio HAL DAC Exclusive (Hog Mode), ultrasonic-preserving auto sample-rate switching, 10-band 64-bit PEQ + AutoEQ import, DSD256, and `.cue` album sheets.
- **VideoToolbox & Metal EDR.** Hardware-accelerated video via `libmpv` (`macvk` / Metal EDR) with asynchronous property writes and off-main-thread NAS track queries.
- **Pick up where you left off.** Cross-episode track, subtitle, and delay inheritance across series (`S01E01` → `S01E02`) while avoiding commentary tracks — verified across 20-round restart persistence tests.

---

## Build and test

With Xcode, Homebrew, and stable Rust installed on an Apple Silicon Mac (macOS 13+):

```sh
brew install mpv dylibbundler
rustup target add aarch64-apple-darwin
cargo test --manifest-path rust-core/Cargo.toml
bash scripts/build-macos.sh
swift test
```

The build script writes the self-contained `.app` and `.dmg` into `dist/`. Check the [Releases](https://github.com/dyucode/Saker/releases) page for public downloads, or the [CI workflow](.github/workflows/ci.yml) for development builds.

---

<div align="center">

[Report a Bug](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) · [GPL-3.0 License](LICENSE) · [Third-Party Notices](THIRD_PARTY_NOTICES.md)

</div>
