# Saker v1.0.0 — Frozen Design System & Visual Architecture Archive

> **Document Status**: **FROZEN (`v1.0.0` Baseline)**
> **Product Identity**: **Saker** — Zero-Wakeup, Zero-Copy 4K HDR10 & Lossless Music Native Player
> **Core Stack**: Pure Rust 2024 · Zed GPUI `0.2.2` (Direct3D 11 / DirectComposition) · `libmpv` (`vo=gpu-next` + `d3d11va`) · Windows WASAPI
> **Design Language**: **Darkroom Optical · Zero-Presence Cinema**

---

## 1. Core Design Philosophy (Three Immutable Laws)

1. **Zero-Presence During Playback (`0.0%` UI CPU)**:
   - The player frame belongs exclusively to the filmmaker and musician. After `2.5s` of pointer inactivity, all window chrome and controls recede completely, parking the UI loop on an event channel (`0` timer wakeups/sec) so Windows DWM promotes video directly to Hardware MPO scanout.
2. **Darkroom Optical Restraint (Single Warm Accent)**:
   - All surfaces live on an ultra-low-luminance obsidian-slate axis (`#080A0F` → `#1A2030`) calibrated to prevent pupil constriction and dark-room glare on OLED/Mini-LED HDR monitors.
   - **`#FFB547` (Cinema Amber)** is the **sole** chromatic brand & progress accent across the entire product. Never introduce secondary user-selectable accent themes, neon gradients, or decorative badges.
3. **Zero-Bloat Functional Precision**:
   - Every visible control must earn its pixel budget. Advanced diagnostics (`Stats for Nerds`) and engineering toggles live one intentional gesture away (`Right-Click`, `I`, `Ctrl+,`), keeping primary views calm and self-explanatory.

---

## 2. Frozen Color Token Specification (`src/ui.rs`)

All hexadecimal and RGBA constants in [`src/ui.rs`](../src/ui.rs) are locked 1:1 to the table below. Any UI addition must consume these tokens rather than ad-hoc hex literals.

| Semantic Token | Hex / 8-Digit RGBA | `src/ui.rs` Constant | Contrast / Optical Role |
| :--- | :--- | :--- | :--- |
| **`canvas.void`** | `#080A0F` | `CANVAS_VOID = 0x080A0F` | Deepest darkroom base canvas, Music Mode gradient floor, window root background |
| **`surface.obsidian`** | `#0E121B` | `SURFACE_OBSIDIAN = 0x0E121B` | Welcome lower gradient, modal card body, brand squircle fill, segmented track well |
| **`surface.slate`** | `#141822` | `SURFACE_SLATE = 0x141822` | Welcome upper gradient, preference toggle cards, About metadata table |
| **`surface.resume`** | `#1A2030` | `SURFACE_RESUME = 0x1A2030` | Welcome "Resume Playback" highlight pill, hover state on preference rows, album cover placeholder |
| **`surface.resumeHover`** | `#1F2738` | `SURFACE_RESUME_HOVER = 0x1F2738` | Active hover elevation for the Welcome Resume capsule |
| **`border.hairline`** | `#2A3040` | `BORDER_HAIRLINE = 0x2A3040` | `1px` crisp structural border on solid cards and modals |
| **`glass.obsidian`** | `#0E121BCC` (`80%` α) | `GLASS_OBSIDIAN = 0x0E12_1BCC` | Floating Video OSC capsule, right Chapters/Playlist drawer, OSD pill, seek hover tooltip |
| **`glass.border`** | `#FFFFFF1F` (`12%` α) | `GLASS_BORDER = 0xFFFF_FF1F` | `1px` specular inner hairline on floating obsidian glass surfaces |
| **`accent.amber`** | **`#FFB547`** | `ACCENT_AMBER = 0xFFB547` | Saker falcon-play mark, active seekbar fill, active toggle switches, active mode icons (`10.9:1` AAA vs `#0E121B`) |
| **`accent.ink`** | `#1F1300` | `ACCENT_INK = 0x1F1300` | High-contrast dark ink on solid `#FFB547` primary buttons (`11.4:1` AAA contrast) |
| **`text.primary`** | `#F8FAFC` | `TEXT_PRIMARY = 0xF8FAFC` | Primary titles, active timecodes, song title, modal headers (`18.6:1` AAA vs `#080A0F`) |
| **`text.secondary`** | `#CBD5E1` | `TEXT_SECONDARY = 0xCBD5E1` | Secondary action buttons, context menu glyphs, inactive speed pills |
| **`text.list`** | `#E2E8F0` | `TEXT_LIST = 0xE2E8F0` | Recent playback filenames, playlist/chapter rows, `Stats for Nerds` live telemetry values |
| **`text.muted`** | `#8B949E` | `TEXT_MUTED = 0x8B949E` | Remaining timecodes (`-04:55`), Artist · Album subtitle, shortcut hints, metadata labels (`6.1:1` AA+) |

### Semantic Status & Telemetry Micro-Palette (Restricted Scope)
- **Window Close Hover**: `#C42B1C` (standard Windows 11 caption close red — used *exclusively* on `win-close-btn` hover).
- **Update Verified**: `#34D399` (emerald text in About update status `✓ Up to date`) & `#FCA5A5` (soft coral text on offline error).
- **`Stats for Nerds` Area Strips Only**:
  - `Stream Bitrate` two-tone strip: Base `#2B6CB0` + Crest `#5EC2B7` on `#090D14` well.
  - `Buffer Health` two-tone strip: Base `#E59856` + Crest `#DCE68B` on `#090D14` well.

---

## 3. Frozen Typography System ("Font Scheme A" — Zero Bundled Fonts)

Saker invokes native OS variable & CJK fonts via DirectWrite without bundling proprietary `.ttf`/`.ttc` files:

- **Display Font (`saker_display_font`)**:
  - Primary: `"Segoe UI Variable Display"` (`FontWeight::SEMIBOLD`, OpenType `"tnum" = 1`)
  - CJK Fallbacks: `"Noto Sans SC"` → `"Microsoft YaHei UI"`
  - Usage: Welcome `Saker` brand wordmark (`26px` / `22px` compact), Music Mode track title (`19px` → `28px` responsive), About hero title (`20px`).
- **UI & Timecode Font (`saker_ui_font`)**:
  - Primary: `"Segoe UI Variable Text"` (`FontWeight::NORMAL` / `MEDIUM`, OpenType `"tnum" = 1`)
  - CJK Fallbacks: `"Noto Sans SC"` → `"Microsoft YaHei UI"`
  - Mandatory `tnum` Rule: Every live timestamp (`00:42:18`, `-01:14:05`), percentage, and recent duration **must** inherit `"tnum" = 1` so digits never jitter horizontally during playback or 120Hz scrubbing.
- **Telemetry Monospace (`Stats for Nerds`)**:
  - `"Consolas"` (`11.5px`, `15.5px` line-height, `126px` right-aligned `SEMIBOLD` label column + `180px` zero-gap sparkline strip).

---

## 4. Three-Stage Window & Component Geometry

```mermaid
flowchart LR
    W["Stage 1: Welcome\n700×490 Logical\n(Min 460×270)"] -->|"Open Video / URL"| V["Stage 2: Zero-Copy Video\n1180×680 Logical\n(Fullscreen / 480×270 PiP)"]
    W -->|"Open Audio (MP3/FLAC/WAV…)"| M["Stage 3: Immersive Music\n900×560 Logical\n(Scales 460×270 -> 4K)"]
    V -->|"← Back / Load Error"| W
    M -->|"← Back"| W
```

### Stage 1 — IINA-Minimal Welcome Window (`700×490` Default, `460×270` Minimum)
- **Top Chrome (`36px`)**: Frameless drag strip (`5px` top resize inset) + right Win11 caption cluster (`⚙` `36×36`, `—` `44×36`, `□` `44×36`, `✕` `44×36`).
- **Brand Hero Row**:
  - Left: `72×72` (`58×58` compact) `#0E121B` squircle (`18px` radius, `1px` `#FFFFFF22` border, subtle shadow) housing `46×46` `#FFB547` Saker mark + `Saker` Display Semibold wordmark + clickable `1.0.0` version pill (opens `About & Updates`).
  - Right: Pill action buttons (`h: 34px`, `rounded: 999px`, `#FFFFFF14` fill → `#FFFFFF24` hover) for **`Open…`** and **`Open URL…`**.
- **Resume & History Stack**:
  - Top-most unfinished item renders as a dedicated **`SURFACE_RESUME` (`#1A2030`)** capsule (`h: 40px`, `rounded: 10px`, `#FFB547` history icon + `Resume` tag + filename + tabular timestamp).
  - Remaining recent items render in a clean borderless vertical list (`h: 34px`, `rounded: 8px`, subtle `#FFFFFF0F` hover row + inline `✕` remove button). No heavy cards, grids, or decorative dividers.

### Stage 2 — Zero-Copy Video Cinema Stage (`1180×680` Default) & Picture-in-Picture (`480×270`)
- **Top Gradient Header (`h: 88px` gradient, `36px` interactive bar)**:
  - Left `←` Back button (`30×30`, `.occlude()`) → `5px`-inset `WindowControlArea::Drag` title & active chapter suffix → right PiP `Restore` amber pill (when in PiP) + Win11 caption buttons (`.occlude()`).
  - In PiP (`480×270`), `⚙`, `—`, and `□` hide automatically so the compact header displays only `←`, title, `Restore`, and `✕`.
- **Floating Obsidian Glass OSC (`video-osc-capsule`)**:
  - Max width `560px` (`win_w - 28px`, clamped `280..560px`; `win_w - 24px` in PiP), `rounded: 16px`, `bg: GLASS_OBSIDIAN`, `border: 1px GLASS_BORDER`, `pb: 20px` (`12px` in PiP), `.occlude()`.
  - **Row 1 (Transport & Side Clusters)**:
    - Left cluster (`150px` / `112px` narrow): Mute toggle (`34×34`) + direct click-and-drag Volume Track (`4px` → `6px` active, white fill + `10px` thumb).
    - Center transport: `-10s` Rewind (`34×34`) · Previous · Circular Play/Pause (`40×40`, `#FFFFFF22` fill) · Next · `+10s` Forward (`34×34`). (In PiP, collapses cleanly to Previous · Play/Pause · Next).
    - Right cluster (`150px` / `112px` narrow): Tracks/Speed popover (`CC/Audio`), Chapters/Playlist Drawer (`☰`), Picture-in-Picture (`P`), Fullscreen (`F`).
  - **Row 2 (Precision Scrubber)**:
    - `56px` current time (`#FFFFFFE6`, `tnum`) · `20px` hit-height `#FFB547` seek track (`4px` idle → `6px` hover/drag + `12px` white thumb + `2px` `#000000B3` chapter ticks + floating glass timestamp/chapter preview tooltip) · `56px` remaining time (`#8B949E`, `tnum`).
- **Minimal Right-Click Context Menu (`228px`)**:
  - Strictly limited to high-frequency playback actions: `Play/Pause (Space)`, `Open File… (O)`, `Open URL… (Ctrl+U)`, `Picture in Picture (P)` (video only), separator, and `Stats for Nerds (I)`. Preferences and About are **never** duplicated here.
- **Optical `Stats for Nerds` Overlay (`504px`, Draggable)**:
  - High-density YouTube-inspired layout (`#101319DF`, `rounded: 6px`, `1px` `#FFFFFF1A` border, inline `[X]` close on Row 1, zero separate titlebar).
  - Rows: `Media / Engine`, `Viewport / Frames`, `Current / Optimal Res`, `Volume / Audio`, `Codecs`, `Color`, **`Stream Bitrate`** (`45 × 4.0px = 180px` zero-gap two-tone area chart), **`Read Activity`** (`180px` pulse chart), **`Buffer Health`** (`180px` two-tone area chart), `System / Sync`, `Date` (local `GMT±HHMM`).

### Stage 3 — Responsive Centered Immersive Music Stage (`900×560` → `4K 2560×1392`)
- **Background**: `165°` darkroom linear gradient from `#161824` to `#080A0F` (`vid=no` — `0%` video GPU load).
- **Top Bar (`36px`)**: Always mounted in the DOM (never unmounted on idle; dims to `0.42` opacity when playing idle in windowed mode, `0.0` in fullscreen) so single-clicking `←` or `— □ ✕` from an unfocused state always registers on click 1.
- **Continuous Responsive Column (`MusicLayout::compute`)**:
  - Controlled by `expand_t ∈ [0.0, 1.0]` across `900×560` → `2560×1392`:
    - Centered column width `col_w`: `324px` (standard) → `472px` (4K maximized); clamps to `236px` in mini-player (`460×270`, hiding cover art cleanly when `art_max < 68px`).
    - Square Album Cover (`art_max`): `232px` (standard) → `400px` (4K maximized), `16px → 22px` corner radius, subtle `0.94×` scale-down when paused.
    - Typography: Track Title (`22px → 28px` Display Semibold), `Artist · Album` (`13.5px → 16px` muted).
    - Symmetric Controls: `elapsed | #FFB547 seek track | -remaining` → `Shuffle · Prev · Solid White Play Circle (48px → 58px, #080A0F icon) · Next · Repeat` → `Vol Low | White/85% volume track | Vol High`.
  - **Bottom Technical Spec Line**: Subtle centered audiophile readout (`MP3 · 32-bit Float / 44.1 kHz · WASAPI Shared` or `FLAC · 24-bit / 96.0 kHz · WASAPI Exclusive`), `11.5px → 13px`, `#8B949ECC`. No "Up Next" clutter on the stage.

---

## 5. Frozen Interaction Physics & Localization Rules

| Subsystem | Frozen v1.0.0 Specification |
| :--- | :--- |
| **Seekbar Scrubbing** | Visual thumb & timecode update at 1:1 display refresh (`120Hz/240Hz`). Intermediate `libmpv` preview seeks coalesce to `28ms` (~35Hz) via zero-heap-allocation 32-byte stack `CStr` buffers (`absolute+keyframes` for video, `absolute+exact` for audio). |
| **Anti-Snap-Back Guard** | On `MouseUp`, `finish_seek_drag` pins `snapshot.position` & `hot.position_bits` to `target`, dispatches `seek_exact(target)`, and activates `settle_seek_position` (`<= 750ms`) so stale pre-drag or preceding GOP keyframe `OBS_TIME_POS` events never snap the thumb backward. |
| **PiP Window Dragging** | In `is_pip`, `video-hit-surface` (`5px` resize inset) exposes `WindowControlArea::Drag` (`HTCAPTION`); single-press drags the window natively anywhere on the video canvas, double-click exits PiP. Entering PiP from Fullscreen exits GPUI fullscreen (`32ms` style settle) before applying `480×270` `HWND_TOPMOST`. |
| **Global Pointer Capture** | Window-level `DispatchPhase::Capture` listeners (`gpui::canvas` + `window.on_mouse_event`) guarantee continuous seekbar, volume, and `Stats for Nerds` dragging even across `.occlude()` foreground capsules. |
| **Modal & Thread Safety** | All modals (`Settings`, `Open URL`) inset their backdrop to `top: 36px` so Win11 caption controls remain reachable. Native file dialogs (`rfd` STA COM) and `ShellExecuteW` URL launches run strictly on dedicated OS threads; async UI updates route exclusively through non-panicking `update_view_safe` (`cx.update_window`). |
| **System Language Default** | `SakerConfig.language == None` queries the OS locale and defaults to **English** across international locales while supporting localized UI strings when configured. |

---

## 6. Intellectual Property, Brand & Open-Source Compliance Rules

1. **Product Naming**: Always identify the software as **`Saker`** with the descriptor **`Native Cinema Player`** / **`Zero-Wakeup Native Cinema Player`** (Trademark Class 9 downloadable media player software) to maintain clear separation from physical hand-tool brands and developer build tools.
2. **Original Visual Assets**: Retain Saker's original 2D `#FFB547` two-notch falcon-play vector mark on `#0E121B` obsidian. Never draw macOS traffic-light window controls (`● ● ●`) on Windows or Linux views (and conversely, never draw Windows `←` back-arrows on native macOS AppKit windows), mpv's purple circle logo, or third-party app icons.
3. **Public Screenshot & Banner Media Policy**: Every screenshot, release GIF, hero banner, and prototype in the repository or GitHub Releases **must only display first-party original Saker showcase artwork (documented in [`SHOWCASE_CREDITS.md`](SHOWCASE_CREDITS.md)), Creative Commons (CC-BY) Open Movies, or Public Domain recordings** (e.g., Blender Foundation's *Tears of Steel*, *Cosmos Laundromat*, *Sintel*, or Public Domain classical FLAC masters) — **never** commercial Hollywood movie filenames or copyrighted pop album covers.
4. **Binary Distribution Bundle**: Every installer (`Saker-Setup-x.y.z-x64.exe`) and portable archive shipping `libmpv-2.dll` must include both [`LICENSE`](../LICENSE) (`GPL-3.0`) and [`THIRD_PARTY_NOTICES.md`](../THIRD_PARTY_NOTICES.md) (covering `libmpv` Complete Corresponding Source links, Zed `gpui` `Apache-2.0` notice, and `Lucide`/`Feather` `ISC`/`MIT` icon notices), and **must never bundle proprietary OS font files**.
