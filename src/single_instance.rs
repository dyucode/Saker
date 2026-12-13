#![allow(dead_code, clippy::missing_const_for_fn)]

//! macOS Single-Instance / Finder Open-With Integration Skeleton (`macos-native` branch).
//!
//! TODO(macos): Wire `NSApplicationDelegate::application(_:open:)` to forward files opened from
//! Finder directly into the active Saker window.

use async_channel::Sender;

#[must_use]
pub fn try_forward_to_running_instance(_arg: Option<&str>) -> bool {
    false
}

pub fn spawn_listener(_tx: Sender<String>) {}
