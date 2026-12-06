<div align="center">

# VeloMPV

### Blazingly fast, GPU-accelerated native video player built with **Rust**, **Zed GPUI**, and **`libmpv`**

[![Language](https://img.shields.io/badge/Language-Rust%202024-F97316?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-Zed%20GPUI%200.2-6366F1?style=flat-square)](https://www.gpui.rs/)
[![Engine](https://img.shields.io/badge/Engine-libmpv-8B5CF6?style=flat-square)](https://mpv.io/)
[![Binary](https://img.shields.io/badge/Binary-~6.4%20MB%20Native-10B981?style=flat-square)](#)
[![License](https://img.shields.io/badge/License-GPL--3.0-22C55E?style=flat-square)](LICENSE)

**~6.4 MB native binary · ~85 MB idle RAM · Zero Electron / Zero WebView / Zero .NET runtime · 120fps GPU UI**

</div>

---

## Preview

<div align="center">
  <img src="assets/welcome.png" alt="VeloMPV Welcome Screen" width="49%" />
  <img src="assets/playback.png" alt="VeloMPV 60fps Playback with Floating Glass OSC" width="49%" />
</div>

---

## Performance-First Architecture

Built from scratch in **pure Rust** on top of Zed's GPU-accelerated **GPUI** framework and dynamic `libmpv` FFI (`libloading`):

- **Zero Runtime Bloat**: Compiles to a single ~6.4 MB native DirectX 11 binary (~85 MB idle RSS — nearly 4× leaner than managed/WebView desktop players).
- **Lock-Free Frame Handoff**: Dedicated `mpv-event` and `mpv-render` background threads decode hardware-accelerated frames (`hwdec=auto-copy`) and hand off pre-built `Arc<RenderImage>` buffers directly to GPUI's DirectX 11 sprite atlas — keeping the UI thread completely non-blocking at up to 120fps with automatic VRAM eviction (`drop_image`).
- **Immersive Borderless Dark Chrome**: Custom transparent drag-to-move titlebar, live resolution & FPS badge, floating glass OSC with auto-hide, instant click-to-seek timeline, drag-and-drop media/subtitles, and full keyboard shortcuts.

---

## Quick Start

```powershell
# 1. Fetch latest libmpv-2.dll
.\scripts\fetch-libmpv.ps1

# 2. Build optimized release binary
cargo build --release

# 3. Copy libmpv-2.dll beside the executable (or run via run.bat)
Copy-Item native\win-x64\libmpv-2.dll target\release\libmpv-2.dll -Force
.\run.bat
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
