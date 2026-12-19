# Saker — Brand & Product Design System (`v1.0.0` Frozen Index)

> **Brand Positioning**: **Saker** — Zero-Wakeup, Zero-Copy 4K/8K HDR10 & Lossless Music Native Player built with **Rust**, native OS UI, and hardware zero-copy media pipelines.
> **Design Philosophy**: **Darkroom Optical · Zero-Presence Cinema** — `0.0%` idle UI overhead during playback, razor-sharp optical precision when interacting.
> **Full Frozen Architecture & UI Spec**: See [**`docs/DESIGN_SYSTEM_V1.md`**](../../docs/DESIGN_SYSTEM_V1.md).

---

## 1. Brand Asset Inventory (`assets/brand/`)

| File | Spec | Purpose |
| :--- | :--- | :--- |
| `saker-icon.png` | `1024×1024` Transparent PNG | Primary flagship app icon (`#FFB547` falcon-play mark on `#0E121B` squircle) |
| `saker-icon.ico` | Multi-size Windows ICO (`16–256px`) | Application executable icon (`saker.rc` ID `1`) & Inno Setup installer icon |
| `saker-mark-amber.png` | `512×512` Transparent PNG | Standalone `#FFB547` Cinema Amber falcon mark (embedded in `src/ui.rs` Welcome & About) |
| `saker-mark-mono.png` | `512×512` Transparent PNG | Monochrome white mark (dark-mode documentation & press kit) |
| `saker-mark-mono-32.png` | `32×32` Transparent PNG | Compact monochrome mark |
| `saker-file.png` / `.ico` | `512×512` PNG + Multi-size ICO | Windows Explorer associated media file icon (`saker.rc` ID `2`, 24 formats) |
| `saker-installer-sidebar.bmp` | `164×314` BMP | Inno Setup `WizardImageFile` sidebar (`installer/Saker.iss`) |
| `saker-installer-small.bmp` | `55×55` BMP | Inno Setup `WizardSmallImageFile` header (`installer/Saker.iss`) |
| `saker-hero-banner.png` | `1280×720` PNG | GitHub `README.md` Hero Banner (Win11 Darkroom chrome + CC-BY *Tears of Steel* title) |
| `saker-github-social-1280x640.png` | `1280×640` PNG | GitHub Repository Social Preview (`Settings → Social preview`) |

---

## 2. Locked Color Tokens (1:1 Synced with `src/ui.rs`)

| Token | Hex / RGBA | Rust Constant (`src/ui.rs`) | Usage |
| :--- | :--- | :--- | :--- |
| `canvas.void` | `#080A0F` | `CANVAS_VOID = 0x080A0F` | Darkroom base canvas, Music Mode gradient floor |
| `surface.obsidian` | `#0E121B` | `SURFACE_OBSIDIAN = 0x0E121B` | Squircle icon base, modal body, segmented control well |
| `surface.slate` | `#141822` | `SURFACE_SLATE = 0x141822` | Welcome top gradient, preference rows, About metadata table |
| `surface.resume` | `#1A2030` | `SURFACE_RESUME = 0x1A2030` | Welcome Resume capsule, preference row hover |
| `surface.resumeHover` | `#1F2738` | `SURFACE_RESUME_HOVER = 0x1F2738` | Welcome Resume capsule hover |
| `border.hairline` | `#2A3040` | `BORDER_HAIRLINE = 0x2A3040` | `1px` structural hairline on solid cards & modals |
| `glass.obsidian` | `#0E121BCC` | `GLASS_OBSIDIAN = 0x0E12_1BCC` | Floating Video OSC capsule, right drawer, OSD pill, seek tooltip |
| `glass.border` | `#FFFFFF1F` | `GLASS_BORDER = 0xFFFF_FF1F` | `1px` specular hairline on floating obsidian glass |
| `accent.amber` | **`#FFB547`** | `ACCENT_AMBER = 0xFFB547` | Sole chromatic accent: Saker mark, active seekbar, active toggles |
| `accent.ink` | `#1F1300` | `ACCENT_INK = 0x1F1300` | High-contrast dark ink on `#FFB547` primary buttons |
| `text.primary` | `#F8FAFC` | `TEXT_PRIMARY = 0xF8FAFC` | Titles, filenames, active timecode |
| `text.secondary` | `#CBD5E1` | `TEXT_SECONDARY = 0xCBD5E1` | Secondary buttons & menu icons |
| `text.list` | `#E2E8F0` | `TEXT_LIST = 0xE2E8F0` | History/playlist rows & `Stats for Nerds` values |
| `text.muted` | `#8B949E` | `TEXT_MUTED = 0x8B949E` | Remaining time, Artist · Album, shortcut hints, labels |

---

## 3. Resource & Installer Wiring

- **Windows Resource Script (`saker.rc`)**:
  ```rc
  #define RT_MANIFEST 24
  1 ICON "assets/brand/saker-icon.ico"
  2 ICON "assets/brand/saker-file.ico"
  1 RT_MANIFEST "saker.manifest"
  ```
- **Inno Setup Installer (`installer/Saker.iss`)**:
  Packages `saker.exe`, `libmpv-2.dll`, `LICENSE` (`GPL-3.0`), and `THIRD_PARTY_NOTICES.md` with `saker-icon.ico` and Darkroom Optical wizard bitmaps.

---

## 4. IP & Open-Source Compliance Summary

- **Trademark Distinctiveness**: `Saker` (paired with *Native Cinema Player*) has zero conflict with existing desktop video/music player trademarks.
- **Zero Font Redistribution**: Invokes OS-installed `Segoe UI Variable Display/Text`, `Noto Sans SC`, `Microsoft YaHei UI`, and `Consolas` with OpenType `tnum` — zero `.ttf`/`.ttc` files bundled.
- **Showcase Media Provenance**: Banners, motion loops, and screenshots display original project-generated Saker showcase artwork (documented in [`docs/SHOWCASE_CREDITS.md`](../../docs/SHOWCASE_CREDITS.md)), CC-BY Blender Open Movies (*Tears of Steel*, *Cosmos Laundromat*), or Public Domain audio.
- **Complete Attribution**: Full `libmpv` (`GPL-3.0`), Zed `gpui` (`Apache-2.0`), and `Lucide`/`Feather` (`ISC`/`MIT`) notices are shipped in [`THIRD_PARTY_NOTICES.md`](../../THIRD_PARTY_NOTICES.md).
