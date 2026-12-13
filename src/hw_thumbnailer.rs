#![allow(dead_code, clippy::unused_self, clippy::missing_const_for_fn)]

//! macOS Hardware Thumbnailer Skeleton (`macos-native` branch).
//!
//! TODO(macos): Implement hardware keyframe thumbnails via `AVAssetImageGenerator` / `VideoToolbox`.

use gpui::RenderImage;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};

pub struct D3d11HwThumbContext;

impl D3d11HwThumbContext {
    #[must_use]
    pub fn create() -> Option<Self> {
        None
    }

    pub fn clear_session(&mut self) {}

    #[must_use]
    pub fn load_video(&mut self, _path: &str) -> bool {
        false
    }

    #[must_use]
    pub fn capture_at(
        &mut self,
        _target_t: f64,
        _current_gen: u64,
        _active_gen: &AtomicU64,
        _shutdown: &AtomicBool,
    ) -> Option<Arc<RenderImage>> {
        None
    }
}
