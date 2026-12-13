#![allow(dead_code, clippy::unused_self, clippy::missing_const_for_fn)]

//! macOS Hardware Thumbnailer Skeleton (`macos-native` branch).
//!
//! TODO(macos): Implement hardware keyframe thumbnails via `AVAssetImageGenerator` / `VideoToolbox`.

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
    pub fn capture_at(&mut self, _secs: f64, _out_w: u32, _out_h: u32) -> Option<Vec<u8>> {
        None
    }
}
