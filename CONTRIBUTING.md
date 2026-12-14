# Contributing to Saker

A timestamp can be as useful as a patch. Reports and pull requests in English or Chinese are welcome.

## Report a playback problem

1. [Search the existing issues](https://github.com/dyucode/Saker/issues) for the same symptom.
2. [Describe the shortest reproduction](https://github.com/dyucode/Saker/issues/new?template=bug_report.yml). Include the version or commit, OS, and whether the file is local or on a network share.
3. Press **I** during playback and note the codec, renderer and output. For seeking, give the requested time and where the picture actually stopped. For audio, identify the output type and whether the device changed.

Please redact file paths, server addresses and personal details. Share only material you have permission to redistribute. A synthetic clip is ideal.

## Build on Windows x64

Use stable Rust with the Windows MSVC toolchain, Visual Studio C++ Build Tools, the Windows SDK, Git and Windows tar. Run PowerShell at the repository root.

~~~powershell
.\scripts\fetch-libmpv.ps1 -Arch x64
$env:GPUI_FXC_PATH = & .\scripts\ensure-fxc.ps1
cargo build --release
Copy-Item .\native\win-x64\libmpv-2.dll .\target\release\
~~~

Run the development build with a separate playback history in a fresh PowerShell window.

~~~powershell
$env:SAKER_NO_SINGLE_INSTANCE = "1"
$env:SAKER_DATA_DIR = Join-Path $env:TEMP ("Saker-dev-" + [guid]::NewGuid())
.\target\release\saker.exe
~~~

## Before a pull request

~~~powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test -- --test-threads=1
~~~

Target `main` for Windows. Use [macos-native](https://github.com/dyucode/Saker/tree/macos-native) for the Swift/AppKit player. Keep changes focused. Add a regression test when possible and include before/after screenshots for UI changes.

Describe the hardware you actually tested, any skipped cases and the first observed failure. [Playback verification](docs/PLAYBACK-QA.md) explains how to run the additional local checks.
