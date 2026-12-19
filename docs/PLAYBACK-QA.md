# Playback Verification Matrix

| Scope | Verified on Dev Hardware | Ongoing Release Checks |
| :--- | :--- | :--- |
| **Signal.mkv** | D3D11 presentation, exact paused seek, long subtitles, 20-round bidirectional track switching, 20-round reload & history persistence | Full app restart, live speaker clock verification, malformed stream recovery |
| **Night.flac** | Position preservation with no device attached, 2.3s retry cadence | Shared, Exclusive & fallback transitions across Bluetooth and USB DACs |
| **UHD60.mp4** | 4K60 HEVC video-only presentation & monotonic clock advance | Extended endurance drop-frame & power profiling |
| **NAS / SMB** | 4K60 & 70.85 GiB 4K HDR10 TrueHD MKV seeking (< 100 ms target tolerance) | Network drop recovery, external AVR & multi-display handoff |
| **Subtitles & UI** | Text & bitmap (PGS) black-bar placement, direct-manipulation on-canvas editor | 16:9, 2.39:1 letterbox, fullscreen, PiP, ASS & PGS matrix |
| **Platforms** | Windows x64, Linux NVIDIA Jetson ARM64, macOS Apple Silicon (M2 Pro) | Clean-machine installer, `.deb`, and signed 31 MB `.dmg` verification |
