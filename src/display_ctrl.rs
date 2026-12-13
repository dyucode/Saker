#![allow(dead_code, clippy::unused_self, clippy::missing_const_for_fn)]

//! macOS Display Controller Skeleton (`macos-native` branch).
//!
//! Keeps the pure integer-multiple refresh-rate math (`choose_best_refresh_hz_vrr`) and leaves
//! clean hooks for native macOS `NSScreen` EDR (HDR) & `CGDisplayCopyAllDisplayModes` (`ProMotion`).

/// Pure integer-multiple refresh-rate selector (`0` OS calls; unit-tested!).
#[must_use]
pub fn choose_best_refresh_hz_vrr(
    video_fps: f64,
    current_hz: u32,
    available_hz: &[u32],
    vrr_capable: bool,
) -> Option<u32> {
    if !video_fps.is_finite() || !(15.0..=120.0).contains(&video_fps) || current_hz == 0 {
        return None;
    }
    if vrr_capable && current_hz >= 95 {
        return None;
    }

    let is_clean_multiple = |hz: u32| -> Option<f64> {
        let hz_f = f64::from(hz);
        if hz_f + 0.5 < video_fps {
            return None;
        }
        let mult = (hz_f / video_fps).round().max(1.0);
        let ideal = mult * video_fps;
        let err = (hz_f - ideal).abs();
        let ntsc_ok = (video_fps - 23.976).abs() < 0.05 && (hz == 23 || hz == 24)
            || (video_fps - 59.94).abs() < 0.08 && (hz == 59 || hz == 60)
            || (video_fps - 29.97).abs() < 0.05 && (hz == 59 || hz == 60);
        if err <= 0.35 || ntsc_ok {
            Some(err)
        } else {
            None
        }
    };

    if is_clean_multiple(current_hz).is_some() {
        return None;
    }

    let mut best: Option<(u8, u32, f64)> = None;
    for &hz in available_hz {
        if hz == current_hz || hz < 23 {
            continue;
        }
        if let Some(err) = is_clean_multiple(hz) {
            let tier = u8::from(hz < 48);
            let better = match best {
                None => true,
                Some((bt, bhz, berr)) => {
                    (tier < bt)
                        || (tier == bt
                            && (err + 0.05 < berr || ((err - berr).abs() <= 0.05 && hz > bhz)))
                }
            };
            if better {
                best = Some((tier, hz, err));
            }
        }
    }

    best.map(|(_, hz, _)| hz)
}

#[cfg(test)]
#[must_use]
pub fn choose_best_refresh_hz(
    video_fps: f64,
    current_hz: u32,
    available_hz: &[u32],
) -> Option<u32> {
    choose_best_refresh_hz_vrr(video_fps, current_hz, available_hz, false)
}

#[must_use]
pub fn is_hdr_active_for_hwnd(_ns_view_raw: isize) -> bool {
    // TODO(macos): Query `NSScreen.maximumExtendedDynamicRangeColorComponentValue > 1.0`.
    false
}

pub struct DisplayController;

impl DisplayController {
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    pub fn sync_hdr_state(&mut self, _ns_view: isize, _want_hdr_on: bool) -> bool {
        // TODO(macos): Enable `CAMetalLayer.wantsExtendedDynamicRangeContent = YES`.
        false
    }

    pub fn restore_hdr(&mut self) -> bool {
        false
    }

    pub fn sync_refresh_rate(&mut self, _ns_view: isize, _video_fps: Option<f64>) -> Option<u32> {
        // TODO(macos): Match ProMotion / external display refresh via `CGDisplaySetDisplayMode`.
        None
    }

    pub fn restore_refresh_rate(&mut self) {}

    pub fn restore_all(&mut self) {}
}

impl Default for DisplayController {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_rate_selector_prefers_integer_multiples() -> Result<(), &'static str> {
        if choose_best_refresh_hz(23.976, 60, &[24, 50, 60, 120]) != Some(120) {
            return Err("expected 120 Hz integer multiple for 23.976 fps");
        }
        if choose_best_refresh_hz(23.976, 120, &[24, 60, 120]).is_some() {
            return Err("already on 120 Hz clean multiple; should not switch");
        }
        if choose_best_refresh_hz_vrr(23.976, 120, &[24, 60, 120], true).is_some() {
            return Err("VRR >= 95 Hz should never trigger mode switch");
        }
        Ok(())
    }
}
