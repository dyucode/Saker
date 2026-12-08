# Saker — Brand & Product Design System

> **Brand Positioning**: **Saker** (猎隼) — Zero-Wakeup Native Cinema Player built with **Pure Rust**, **Zed GPUI**, and **`libmpv`** (`vo=gpu-next`).
> **Design Philosophy**: **「暗室光学 · Zero-Presence Cinema」** — 播放时 0.0% CPU 彻底隐身，交互时如光学精密仪器般利落。

---

## 1. Asset Inventory (`assets/brand/`)

| File | Spec | Purpose |
| :--- | :--- | :--- |
| `saker-icon.png` | `1024×1024` Transparent PNG | Primary flagship app icon (macOS / Linux / Docs / Store) |
| `saker-icon.ico` | Multi-size Windows ICO (`16–256px`) | Application executable icon (`velo-mpv.rc`) & Installer icon |
| `saker-mark-amber.png` | `512×512` Transparent PNG | Standalone Cinema Amber falcon mark (Welcome Screen hero) |
| `saker-mark-mono.png` | `512×512` Transparent PNG | Monochrome white mark (Dark-mode headers / Docs) |
| `saker-mark-mono-32.png` | `32×32` Transparent PNG | Crisp titlebar & system tray mini-icon |
| `saker-file.png` / `.ico` | `512×512` PNG + Multi-size ICO | Windows Explorer file association icon (24 media formats) |
| `saker-installer-sidebar.bmp` | `164×314` BMP | Inno Setup `WizardImageFile` sidebar |
| `saker-installer-small.bmp` | `55×55` BMP | Inno Setup `WizardSmallImageFile` header |
| `saker-hero-banner.png` | `1280×720` PNG | GitHub `README.md` top Hero Banner |
| `saker-github-social-1280x640.png` | `1280×640` PNG | GitHub Repository Social Preview (Settings → Social preview) |

---

## 2. Color Tokens (Synced with `src/ui.rs`)

| Token | Hex / RGBA | Rust Constant (`src/ui.rs`) | Usage |
| :--- | :--- | :--- | :--- |
| `canvas.void` | `#080A0F` | `0x080A0F` | Fullscreen cinema void / app canvas |
| `surface.obsidian` | `#0E121B` | `0x0E121BD8` (`GLASS_BG`) | Squircle icon base, Floating Glass OSC dock |
| `surface.slate` | `#141822` | `0x141822` | File icon sheet, secondary cards |
| `border.hairline` | `#2A3040` / `rgba(255,255,255,0.14)` | `0xFFFFFF24` (`GLASS_BORDER`) | 1px crisp border on icons, HUD, OSC |
| `accent.amber` | **`#FFB547`** | `0xFFB547` (`ACCENT`) | Primary Saker mark, scrubber bar, primary CTA |
| `accent.ink` | `#1F1300` | `0x1F1300` (`ACCENT_INK`) | High-contrast dark ink on amber buttons |
| `text.primary` | `#F8FAFC` | `0xF8FAFC` | Titles, filenames, active timecode |
| `text.muted` | `#8B949E` | `0x8B949E` | Duration, shortcut hints, HUD labels |

---

## 3. Typography & Layout Rules

- **UI Sans**: `Segoe UI Variable` / `Inter` (clean geometric sans-serif; open-source / OS-native, zero font-licensing risk).
- **Technical Monospace**: `JetBrains Mono` / `Cascadia Mono` with `tabular-nums` for timecodes (`00:42:18`), resolution/FPS pills (`4K · HDR10 · 60fps`), and Optical Stats HUD (`VO: gpu-next / MPO`, `UI: 0.0% CPU`).
- **Auto-Hide Rhythm**: Chrome & OSC fade out cleanly after `2.4s` of inactivity so GPUI drops to `0.0% CPU` and hands frames directly to Windows DWM hardware MPO.

---

## 4. Quick Integration Guide

### A. Windows Executable Icon (`velo-mpv.rc`)
```rc
1 ICON "assets/brand/saker-icon.ico"
2 ICON "assets/brand/saker-file.ico"
```

### B. Inno Setup Installer (`installer/VeloMPV.iss`)
```ini
[Setup]
SetupIconFile=..\assets\brand\saker-icon.ico
WizardImageFile=..\assets\brand\saker-installer-sidebar.bmp
WizardSmallImageFile=..\assets\brand\saker-installer-small.bmp
```

### C. GitHub README Hero (`README.md`)
```markdown
<div align="center">
  <img src="assets/brand/saker-hero-banner.png" alt="Saker — Zero-Wakeup Native Cinema Player" width="100%" />
</div>
```

---

## 5. Open-Source & IP Compliance Checklist

- **Independent Brand Name**: `Saker` avoids trademark/naming collisions with `mpv`, `Infuse`, `Wix Velo`, `Veltrio`, `Swift`, and `Falcon` in the desktop video player space.
- **Upstream Attribution**: Always credit `Powered by libmpv` and retain the `GPL-3.0` / `LGPL` license notices; never reuse the official `mpv` purple circle icon.
- **Original Flat Mark**: 100% original flat 2D Saker falcon-play geometry on `#0E121B` obsidian — zero visual overlap with Infuse's orange-background white triangle.
