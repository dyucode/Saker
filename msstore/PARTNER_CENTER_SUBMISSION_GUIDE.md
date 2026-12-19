# Saker — Microsoft Store (Partner Center) Submission Guide

This document summarizes the reproducible build, packaging, and Partner Center checklist for submitting **Saker Player** (Windows x64 MSIX) to the Microsoft Store.

## 1. Pre-Submission Checklist
- Build release MSIX package from `main` with `cargo build --release` and verify zero compiler/clippy warnings.
- Confirm `Privacy Policy` points to `https://github.com/dyucode/Saker/blob/main/docs/PRIVACY_POLICY.md`.
- Confirm Store listing copy accurately reflects zero ads, zero telemetry, GPL-3.0 open-source license, and pure-Rust media playback.
- Verify Store art assets under `msstore/StoreArt/` (English screenshots, hero art, box art, poster art).

## 2. Store Listing Highlights
- **Title:** Saker Player
- **Category:** Photo & Video -> Video Players
- **Capabilities:** Local media playback, 8K60 10-bit HDR10 hardware decoding (D3D11VA + DirectComposition), Pure-Rust WASAPI lossless audio (FLAC/ALAC/WAV/DSD256, 64-bit 10-band PEQ, AutoEQ `.txt`, Bauer Crossfeed), Dolby Atmos / DTS:X passthrough, and Blu-ray PGS black-bar subtitle placement.

## 3. Verification
- Install the signed MSIX locally via `Add-AppxPackage`, launch Saker Player, verify local & SMB playback, resume history, and clean uninstall.
