# Third-Party Open-Source Notices & Source Code Attribution

**Saker** is free and open-source software distributed under the **GNU General Public License v3.0 (GPL-3.0)**. See [`LICENSE`](LICENSE) for the full GPL-3.0 text.

This document preserves required copyright notices, permissive license texts, and Complete Corresponding Source references for third-party libraries and vector icon assets linked or embedded in Saker binary distributions.

---

## 1. Media Playback Engine — `libmpv` (`libmpv-2.dll`)

- **Upstream Project**: [mpv](https://mpv.io/) (`https://github.com/mpv-player/mpv`)
- **Rendering & Decoding Subsystems**: `libplacebo` (BSD-2-Clause), `FFmpeg` (LGPLv2.1+ / GPLv2+ / GPLv3), `libass` (ISC), `dav1d` (BSD-2-Clause)
- **Windows `x86_64` & `ARM64` Build Toolchain**: [`shinchiro/mpv-winbuild-cmake`](https://github.com/shinchiro/mpv-winbuild-cmake)
- **Bundled Khronos Vulkan ICD Loader (`vulkan-1.dll`)**: [KhronosGroup/Vulkan-Loader](https://github.com/KhronosGroup/Vulkan-Loader) (`Apache-2.0`, packaged via MSYS2 `clang64` / `clangarm64` for clean Windows installations without a pre-installed `System32\vulkan-1.dll`)
- **Effective Binary License**: **GNU General Public License v3.0 (GPL-3.0)** (compiled with GPL-enabled FFmpeg components)
- **Complete Corresponding Source**:
  - Upstream `mpv` source: <https://github.com/mpv-player/mpv>
  - Upstream `FFmpeg` source: <https://git.ffmpeg.org/ffmpeg.git>
  - Build scripts, CMake patches & release tags matching `libmpv-2.dll`: <https://github.com/shinchiro/mpv-winbuild-cmake/releases>

---

## 2. GPU User Interface Framework — Zed `gpui` (`0.2.2`)

- **Upstream Project**: [Zed Industries — GPUI](https://www.gpui.rs/) (`https://github.com/zed-industries/zed/tree/main/crates/gpui`)
- **Copyright**: Copyright (c) Zed Industries, Inc.
- **License**: **Apache License, Version 2.0 (`Apache-2.0`)** (one-way compatible with `GPL-3.0` per FSF & Apache Software Foundation guidelines)

```text
Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

    http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.
```

---

## 3. Embedded UI Vector Icons (`src/icons.rs`) — Lucide & Feather

Saker's brand mark (`saker-icon`, `saker-mark-amber`, `saker-file`) and Windows 11 1px caption glyphs are original artwork authored for Saker. Standard 24×24 UI stroke icons embedded in `src/icons.rs` incorporate path geometry derived from **Lucide Icons** (`ISC`) and **Feather Icons** (`MIT`):

```text
ISC License (Lucide)

Copyright (c) for portions of Lucide are held by Cole Bemis 2013-2022 as part of
Feather (MIT). All other copyright (c) for Lucide are held by Lucide Contributors 2022.

Permission to use, copy, modify, and/or distribute this software for any purpose
with or without fee is hereby granted, provided that the above copyright notice
and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH
REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT,
OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE,
DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS
ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

---

MIT License (Feather)

Copyright (c) 2013-2023 Cole Bemis

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
```

---

## 4. Direct Rust Crate Dependencies (`Cargo.toml`)

| Crate | Version | SPDX License | Upstream Repository |
| :--- | :--- | :--- | :--- |
| `gpui` | `0.2.2` | `Apache-2.0` | <https://github.com/zed-industries/zed> |
| `parking_lot` | `0.12` | `MIT OR Apache-2.0` | <https://github.com/Amanieu/parking_lot> |
| `libloading` | `0.8` | `ISC` | <https://github.com/nagisa/rust_libloading> |
| `rfd` | `0.15` | `MIT` | <https://github.com/PolyMeilex/rfd> |
| `raw-window-handle` | `0.6` | `MIT OR Apache-2.0 OR Zlib` | <https://github.com/rust-windowing/raw-window-handle> |
| `async-channel` | `2.5` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/async-channel> |
| `serde` | `1.0` | `MIT OR Apache-2.0` | <https://github.com/serde-rs/serde> |
| `serde_json` | `1.0` | `MIT OR Apache-2.0` | <https://github.com/serde-rs/json> |
| `windows-sys` | `0.59` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `embed-resource` | `3.0` | `MIT` | <https://github.com/nabijaczleweli/rust-embed-resource> |

---

## 5. System Typography Policy (Zero Font Binary Redistribution)

Saker **does not bundle, embed, extract, or redistribute any proprietary font files** (`.ttf`, `.otf`, `.ttc`, `.woff2`). At runtime, Saker references pre-installed operating-system fonts by family name (`Segoe UI Variable Display`, `Segoe UI Variable Text`, `Noto Sans SC`, `Microsoft YaHei UI`, `Consolas`) through standard OS DirectWrite APIs in full compliance with the Microsoft Windows EULA and SIL Open Font License 1.1.
