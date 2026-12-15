//! Cross-platform `RustVideoEngine` facade:
//! - **Windows (`x64` & `ARM64`)**: Full pure-Rust Media Foundation + Zero-Copy D3D11VA Flip +
//!   Optical HLSL HDR10 tone-mapping pipeline (`rust_video_win.rs`).
//! - **macOS Apple Silicon (`aarch64-apple-darwin`)**: Native `VideoToolbox` + `CoreMedia` +
//!   `CoreVideo` (`IOSurface` / Metal zero-copy) hardware decoder in
//!   [`crate::platform::videotoolbox_macos`], paired with `MpvEngine` (`vo=gpu-next` + Metal) for
//!   live compositing until direct `AVSampleBufferDisplayLayer` Metal sublayer attachment lands.

#[cfg(target_os = "windows")]
#[path = "rust_video_win.rs"]
mod platform;

#[cfg(not(target_os = "windows"))]
#[allow(dead_code, clippy::unused_self, clippy::missing_const_for_fn)]
mod platform {
    use crate::player::{ChapterItem, HotPlaybackState, MediaTrack, PlaybackSnapshot};
    use crate::rust_subtitle::ActiveSubtitleCue;
    use crate::storage::{SakerConfig, UiLang};
    use crate::video_host::WakeSignal;
    use async_channel::Sender;
    use std::sync::Arc;

    pub fn spawn_warm_d3d11_video_silicon() {}

    #[derive(Clone, Debug)]
    pub struct MpvFallbackRequest {
        pub generation: u64,
        pub path: String,
        pub position: f64,
        pub paused: bool,
    }

    pub struct RustVideoEngine {
        pub hot: Arc<HotPlaybackState>,
    }

    impl RustVideoEngine {
        #[must_use]
        pub fn supports_path(_path: &str) -> bool {
            false
        }

        #[must_use]
        pub fn can_play_pure_rust_now(_path: &str) -> bool {
            false
        }

        #[must_use]
        pub fn can_play_pure_rust_with_config(_path: &str, _hdmi_passthrough: bool) -> bool {
            false
        }

        #[must_use]
        pub fn take_mpv_fallback_request(&self) -> Option<MpvFallbackRequest> {
            None
        }

        #[must_use]
        pub fn take_mpv_fallback_path(&self) -> Option<String> {
            None
        }

        #[must_use]
        pub fn new(_video_hwnd: i64, _wake_tx: Sender<WakeSignal>, cfg: &SakerConfig) -> Self {
            Self {
                hot: Arc::new(HotPlaybackState::new_for_rust_audio(cfg)),
            }
        }

        pub fn load_file(&self, _path: &str, _start_secs: Option<f64>) {}
        pub fn stop_playback(&self) {}
        pub fn stop_for_exit(&self) {}
        pub fn toggle_pause(&self) {}
        pub fn seek_relative(&self, _delta: f64) {}
        pub fn seek_fast(&self, _seconds: f64) {}
        pub fn seek_exact(&self, _seconds: f64) {}
        pub fn set_volume(&self, _volume: f64) {}
        pub fn adjust_volume(&self, _delta: f64) {}
        pub fn toggle_mute(&self) {}
        pub fn set_speed(&self, _speed: f64) {}
        #[must_use]
        pub fn is_audio_on_null_sink(&self) -> bool {
            false
        }
        pub fn reload_audio_output(&self) {}
        pub fn toggle_hq_mode(&self) -> bool {
            false
        }
        pub fn toggle_audio_exclusive(&self) -> bool {
            false
        }
        pub fn toggle_display_resample(&self) -> bool {
            false
        }
        #[must_use]
        pub fn query_tracks(&self) -> Vec<MediaTrack> {
            Vec::new()
        }
        pub fn select_sub_track(&self, _id: i64) {}
        pub fn add_subtitle(&self, _path: &str) -> bool {
            false
        }
        pub fn add_subtitle_auto(&self, _path: &str) -> bool {
            false
        }
        pub fn cycle_subtitle(&self, _lang: UiLang) -> String {
            String::new()
        }
        pub fn adjust_sub_delay_ms(&self, _delta_ms: i64) -> f64 {
            0.0
        }
        pub fn reset_sub_delay(&self) {}
        #[must_use]
        pub fn subtitle_cue_gen(&self) -> u64 {
            0
        }
        #[must_use]
        pub fn subtitle_tracks_gen(&self) -> u64 {
            0
        }
        #[must_use]
        pub fn active_subtitle_cues(&self) -> Vec<ActiveSubtitleCue> {
            Vec::new()
        }
        pub fn adjust_audio_delay_ms(&self, _delta_ms: i64) -> f64 {
            0.0
        }
        pub fn reset_audio_delay(&self) {}
        pub fn cycle_aspect_mode(&self) -> u32 {
            0
        }
        pub fn rotate_90_cw(&self) -> u32 {
            0
        }
        pub fn cycle_ab_loop(&self) -> Option<(f64, Option<f64>)> {
            None
        }
        pub fn force_repaint(&self) {}
        #[must_use]
        pub fn query_chapters(&self) -> Vec<ChapterItem> {
            Vec::new()
        }
        pub fn select_audio_track(&self, _id: i64) {}
        pub fn cycle_audio(&self, _lang: UiLang) -> String {
            String::new()
        }
        pub fn step_frame(&self, _forward: bool) {}
        pub fn screenshot(&self, _lang: UiLang) -> String {
            String::new()
        }
        pub fn sync_snapshot(&self, _snap: &mut PlaybackSnapshot) -> bool {
            false
        }
        pub fn refresh_detailed_stats(&self, _snap: &mut PlaybackSnapshot) {}
        #[must_use]
        pub fn active_subtitle_is_bitmap(&self) -> bool {
            false
        }
        #[must_use]
        pub fn is_presenter_released(&self) -> bool {
            true
        }
        pub fn shutdown_and_wait_for_presenter(&self) -> bool {
            true
        }
        pub fn release_swapchain_bounded(&mut self) {}
    }
}

pub use platform::*;
