//! Cross-platform OS abstraction boundary (`src/platform/`).
//!
//! Centralizes OS-specific hardware backends (e.g., macOS `CoreAudio` HAL / `AudioToolbox`) behind
//! clean module boundaries so Windows and macOS code never leak `#[cfg]` noise into shared DSP
//! and UI modules.

#[cfg(target_os = "macos")]
pub mod coreaudio_macos;
pub mod media_controls;
#[cfg(target_os = "macos")]
pub mod videotoolbox_macos;
