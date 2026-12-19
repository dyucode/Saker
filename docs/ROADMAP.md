# Roadmap

[Stable downloads](https://github.com/dyucode/Saker/releases) · [Windows (`main`)](https://github.com/dyucode/Saker/tree/main) · [Linux · Jetson (`linux`)](https://github.com/dyucode/Saker/tree/linux) · [macOS · Apple Silicon (`macos-native`)](https://github.com/dyucode/Saker/tree/macos-native)

## Now · Pick Up Exactly Where You Left Off

- Full-restart resume accuracy across local storage and SMB/NAS shares.
- Seamless audio device hot-plug transitions (headphones, Bluetooth, USB DAC Exclusive & DoP v1.1).
- Crisp subtitle legibility across 16:9, 2.39:1 letterbox, fullscreen, and floating PiP windows.

## Next · Hardware Profiling & Polish

- Side-by-side profiling across integrated GPUs, discrete GPUs, NVIDIA Jetson, and Apple Silicon (time-to-first-frame, seek accuracy, CPU/RAM footprint, and idle wakeups).
- Windows ARM64 packaging and continuous macOS Apple Silicon zero-copy pipeline refinements.

## Later · Unified Multi-Platform Repository

Today each platform lives on its own native branch (`main`, `linux`, `macos-native`). Once the shared Rust playback core is extracted across all three stable editions, we plan to unify them into a single branch (`core/` + `platforms/windows`, `platforms/linux`, `platforms/macos`).

## Help Us Prioritize

Open a [feature request](https://github.com/dyucode/Saker/issues/new?template=feature_request.yml) or [bug report](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml) with your OS, hardware, and media details. Release dates follow [GitHub Releases](https://github.com/dyucode/Saker/releases).
