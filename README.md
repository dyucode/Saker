<div align="center">

# VeloMPV

### Blazingly fast, GPU-accelerated native video player built with **Rust**, **Zed GPUI**, and **`libmpv`**

[![Language](https://img.shields.io/badge/Language-Rust%202024-F97316?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-Zed%20GPUI%200.2-6366F1?style=flat-square)](https://www.gpui.rs/)
[![Engine](https://img.shields.io/badge/Engine-libmpv-8B5CF6?style=flat-square)](https://mpv.io/)
[![Binary](https://img.shields.io/badge/Binary-~6.4%20MB%20Native-10B981?style=flat-square)](#)
[![License](https://img.shields.io/badge/License-GPL--3.0-22C55E?style=flat-square)](LICENSE)
[![Zero Ads](https://img.shields.io/badge/Ads%20%26%20Telemetry-Zero%20%E2%80%94%20Forever%20Free-10B981?style=flat-square)](#)

**100% Ad-Free · Zero Telemetry · Zero Bundled Software · ~6.4 MB Native Binary · ~79 MB Idle RAM · 120fps GPU UI**

</div>

---

## Preview

<div align="center">
  <img src="assets/welcome.png" alt="VeloMPV Welcome Screen" width="49%" />
  <img src="assets/playback.png" alt="VeloMPV 60fps Playback with Floating Glass OSC" width="49%" />
</div>

> **Pure & Respectful Software Guarantee**: **VeloMPV** contains **zero ads**, **zero pop-ups**, **zero telemetry/tracking**, and **zero bundled crapware** — 100% free and open source under GPL-3.0, forever.

---

## Performance-First Architecture

Built from scratch in **pure Rust** on top of Zed's GPU-accelerated **GPUI** framework and dynamic `libmpv` FFI (`libloading`):

- **Zero Runtime Bloat**: Compiles to a single ~6.4 MB native DirectX 11 binary (~85 MB idle RSS — nearly 4× leaner than managed/WebView desktop players).
- **Lock-Free Frame Handoff**: Dedicated `mpv-event` and `mpv-render` background threads decode hardware-accelerated frames (`hwdec=auto-copy`) and hand off pre-built `Arc<RenderImage>` buffers directly to GPUI's DirectX 11 sprite atlas — keeping the UI thread completely non-blocking at up to 120fps with automatic VRAM eviction (`drop_image`).
- **Immersive Borderless Dark Chrome**: Custom transparent drag-to-move titlebar, live resolution & FPS badge, floating glass OSC with auto-hide, instant click-to-seek timeline, drag-and-drop media/subtitles, and full keyboard shortcuts.

---

## Quick Start

### Option 1: Windows Installer (Recommended)
Download **`VeloMPV-Setup-x64.exe`** from [Releases](https://github.com/dyucode/VeloMPV/releases) — ultra-lightweight (~2 files installed: `velo-mpv.exe` + `libmpv-2.dll`), **100% ad-free**, zero runtime dependencies:
- Automatically registers **24 media formats** with Windows 11 **Default Apps** and Explorer's **Open with** menu.
- Click **"Set as Windows Default Video Player"** inside VeloMPV to set it as your system default in one click.

### Option 2: Build & Package from Source

```powershell
# 1. Fetch latest libmpv-2.dll
.\scripts\fetch-libmpv.ps1

# 2. Build optimized release binary
cargo build --release

# 3. (Optional) Build self-contained Windows Installer (dist\VeloMPV-Setup-0.1.0-x64.exe)
.\scripts\build-installer.ps1
```

---

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Space` | Play / Pause |
| `←` / `→` | Seek `-5s` / `+5s` (`Shift` for `±30s`) |
| `↑` / `↓` or Mouse Wheel | Volume `±5%` (up to 150%) |
| `M` | Mute / Unmute |
| `F` / `Enter` / Double-Click | Fullscreen (`Esc` to exit) |
| `[` / `]` / `Backspace` | Decrease / Increase / Reset Speed |
| `,` / `.` | Previous / Next Frame |
| `A` / `V` | Cycle Audio / Subtitle Track |
| `S` | Save Screenshot (`Pictures\VeloMPV`) |
| `O` / `Ctrl+O` | Open Local File |

---

## Roadmap (Extreme Performance Track)

- [x] Pure Rust + GPUI 0.2.2 + dynamic `libmpv` FFI core
- [x] Borderless dark GPU chrome, floating OSC, 60/120fps playback & VRAM eviction
- [ ] **Native `MPV_RENDER_API_TYPE_D3D11` Zero-Copy Texture Sharing** (direct GPU-to-GPU 4K 120fps HDR without CPU copy)
- [ ] **Cross-platform macOS (Metal) & Linux (Vulkan/Wayland) builds**
- [ ] **Instant Seekbar Thumbnails, Auto-Resume & Folder Playlists**
- [ ] **Built-in Anime4K / FSRCNNX GLSL Shader Presets**

## License

GPL-3.0
