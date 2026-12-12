//! Cross-platform OS System Media Transport Controls (`v1.5`):
//! - **Windows**: Native `WinRT` `SystemMediaTransportControls` (`ISystemMediaTransportControlsInterop`)
//!   bound to Saker's `HWND` for Windows 11 lock-screen / volume-flyout metadata and hardware media
//!   keys (Bluetooth headphones, multimedia keyboards).
//! - **macOS**: Native `MediaPlayer.framework` (`MPNowPlayingInfoCenter`) metadata bridge via
//!   zero-crate Objective-C runtime FFI.

use async_channel::Sender;

/// Hardware media key / OS lock-screen transport command delivered to `PlayerView`.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaControlEvent {
    Play,
    Pause,
    PlayPause,
    Next,
    Previous,
    Stop,
}

/// Snapshot pushed to the OS lock-screen / volume flyout whenever track or play state changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaMetadataUpdate {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_music: bool,
    pub is_playing: bool,
    pub has_media: bool,
    pub duration_secs: u64,
    pub position_secs: u64,
}

#[cfg(target_os = "windows")]
mod imp {
    use super::{MediaControlEvent, MediaMetadataUpdate};
    use async_channel::Sender;
    use windows::Foundation::TypedEventHandler;
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    use windows_core::{HSTRING, factory};

    pub struct PlatformMediaControls {
        smtc: SystemMediaTransportControls,
        last_meta: MediaMetadataUpdate,
    }

    impl PlatformMediaControls {
        pub fn attach(hwnd_raw: isize, tx: Sender<MediaControlEvent>) -> Option<Self> {
            if hwnd_raw == 0 {
                return None;
            }
            let interop: ISystemMediaTransportControlsInterop =
                factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()
                    .ok()?;
            // SAFETY: `hwnd_raw` is Saker's live top-level GPUI window handle on the UI STA thread.
            let smtc: SystemMediaTransportControls =
                unsafe { interop.GetForWindow(HWND(hwnd_raw as *mut std::ffi::c_void)) }.ok()?;

            let _ = smtc.SetIsEnabled(true);
            let _ = smtc.SetIsPlayEnabled(true);
            let _ = smtc.SetIsPauseEnabled(true);
            let _ = smtc.SetIsNextEnabled(true);
            let _ = smtc.SetIsPreviousEnabled(true);
            let _ = smtc.SetIsStopEnabled(true);

            let handler = TypedEventHandler::<
                SystemMediaTransportControls,
                SystemMediaTransportControlsButtonPressedEventArgs,
            >::new(move |_sender, args| {
                if let Some(a) = args.as_ref()
                    && let Ok(btn) = a.Button()
                {
                    let ev = match btn {
                        SystemMediaTransportControlsButton::Play => Some(MediaControlEvent::Play),
                        SystemMediaTransportControlsButton::Pause => Some(MediaControlEvent::Pause),
                        SystemMediaTransportControlsButton::Next => Some(MediaControlEvent::Next),
                        SystemMediaTransportControlsButton::Previous => {
                            Some(MediaControlEvent::Previous)
                        }
                        SystemMediaTransportControlsButton::Stop => Some(MediaControlEvent::Stop),
                        _ => None,
                    };
                    if let Some(e) = ev {
                        let _ = tx.try_send(e);
                    }
                }
                Ok(())
            });
            let _ = smtc.ButtonPressed(&handler);

            Some(Self {
                smtc,
                last_meta: MediaMetadataUpdate::default(),
            })
        }

        pub fn update(&mut self, meta: &MediaMetadataUpdate) {
            if self.last_meta == *meta {
                return;
            }
            let status = if !meta.has_media {
                MediaPlaybackStatus::Closed
            } else if meta.is_playing {
                MediaPlaybackStatus::Playing
            } else {
                MediaPlaybackStatus::Paused
            };
            let _ = self.smtc.SetPlaybackStatus(status);

            if meta.has_media
                && (self.last_meta.title != meta.title
                    || self.last_meta.artist != meta.artist
                    || self.last_meta.album != meta.album
                    || self.last_meta.is_music != meta.is_music
                    || !self.last_meta.has_media)
                && let Ok(updater) = self.smtc.DisplayUpdater()
            {
                let _ = updater.SetType(if meta.is_music {
                    MediaPlaybackType::Music
                } else {
                    MediaPlaybackType::Video
                });
                if meta.is_music {
                    if let Ok(mp) = updater.MusicProperties() {
                        let _ = mp.SetTitle(&HSTRING::from(&meta.title));
                        let _ = mp.SetArtist(&HSTRING::from(&meta.artist));
                        let _ = mp.SetAlbumTitle(&HSTRING::from(&meta.album));
                    }
                } else if let Ok(vp) = updater.VideoProperties() {
                    let _ = vp.SetTitle(&HSTRING::from(&meta.title));
                    let _ = vp.SetSubtitle(&HSTRING::from(&meta.artist));
                }
                let _ = updater.Update();
            }
            self.last_meta = meta.clone();
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{MediaControlEvent, MediaMetadataUpdate};
    use async_channel::Sender;
    use std::ffi::{CString, c_char, c_void};

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    #[link(name = "MediaPlayer", kind = "framework")]
    unsafe extern "C" {}

    pub struct PlatformMediaControls {
        last_meta: MediaMetadataUpdate,
    }

    impl PlatformMediaControls {
        #[allow(clippy::unnecessary_wraps)]
        pub fn attach(_hwnd_raw: isize, _tx: Sender<MediaControlEvent>) -> Option<Self> {
            Some(Self {
                last_meta: MediaMetadataUpdate::default(),
            })
        }

        pub fn update(&mut self, meta: &MediaMetadataUpdate) {
            if self.last_meta == *meta {
                return;
            }
            self.last_meta = meta.clone();
            // SAFETY: Calls standard macOS Objective-C runtime `MPNowPlayingInfoCenter.defaultCenter`
            // with NUL-terminated UTF-8 strings; gracefully no-ops if class/selector is unavailable.
            unsafe {
                let cls_center = objc_getClass(c"MPNowPlayingInfoCenter".as_ptr());
                let cls_dict = objc_getClass(c"NSMutableDictionary".as_ptr());
                let cls_str = objc_getClass(c"NSString".as_ptr());
                let cls_num = objc_getClass(c"NSNumber".as_ptr());
                if cls_center.is_null()
                    || cls_dict.is_null()
                    || cls_str.is_null()
                    || cls_num.is_null()
                {
                    return;
                }
                let msg0: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                    std::mem::transmute(objc_msgSend as *const c_void);
                let msg1_ptr: unsafe extern "C" fn(
                    *mut c_void,
                    *mut c_void,
                    *const c_char,
                ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);
                let msg1_f64: unsafe extern "C" fn(*mut c_void, *mut c_void, f64) -> *mut c_void =
                    std::mem::transmute(objc_msgSend as *const c_void);
                let msg1_obj: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                    std::mem::transmute(objc_msgSend as *const c_void);
                let msg2_obj: unsafe extern "C" fn(
                    *mut c_void,
                    *mut c_void,
                    *mut c_void,
                    *mut c_void,
                ) = std::mem::transmute(objc_msgSend as *const c_void);

                let center = msg0(cls_center, sel_registerName(c"defaultCenter".as_ptr()));
                if center.is_null() {
                    return;
                }
                let sel_set_info = sel_registerName(c"setNowPlayingInfo:".as_ptr());
                if !meta.has_media {
                    msg1_obj(center, sel_set_info, std::ptr::null_mut());
                    return;
                }
                let dict = msg0(cls_dict, sel_registerName(c"dictionary".as_ptr()));
                if dict.is_null() {
                    return;
                }
                let sel_utf8 = sel_registerName(c"stringWithUTF8String:".as_ptr());
                let sel_num_f64 = sel_registerName(c"numberWithDouble:".as_ptr());
                let sel_set_obj = sel_registerName(c"setObject:forKey:".as_ptr());

                let set_str = |key: &std::ffi::CStr, val: &str| {
                    if let Ok(c_val) = CString::new(val) {
                        let ns_k = msg1_ptr(cls_str, sel_utf8, key.as_ptr());
                        let ns_v = msg1_ptr(cls_str, sel_utf8, c_val.as_ptr());
                        if !ns_k.is_null() && !ns_v.is_null() {
                            msg2_obj(dict, sel_set_obj, ns_v, ns_k);
                        }
                    }
                };
                set_str(c"title", &meta.title);
                if !meta.artist.is_empty() {
                    set_str(c"artist", &meta.artist);
                }
                if !meta.album.is_empty() {
                    set_str(c"albumTitle", &meta.album);
                }
                let ns_rate_k = msg1_ptr(
                    cls_str,
                    sel_utf8,
                    c"MPNowPlayingInfoPropertyPlaybackRate".as_ptr(),
                );
                let ns_rate_v = msg1_f64(
                    cls_num,
                    sel_num_f64,
                    if meta.is_playing { 1.0 } else { 0.0 },
                );
                if !ns_rate_k.is_null() && !ns_rate_v.is_null() {
                    msg2_obj(dict, sel_set_obj, ns_rate_v, ns_rate_k);
                }
                msg1_obj(center, sel_set_info, dict);
            }
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod imp {
    use super::{MediaControlEvent, MediaMetadataUpdate};
    use async_channel::Sender;

    pub struct PlatformMediaControls;

    impl PlatformMediaControls {
        #[allow(clippy::unnecessary_wraps)]
        pub fn attach(_hwnd_raw: isize, _tx: Sender<MediaControlEvent>) -> Option<Self> {
            None
        }
        pub fn update(&mut self, _meta: &MediaMetadataUpdate) {}
    }
}

/// Unified OS media transport controller (`Windows SMTC` + `macOS MPNowPlayingInfoCenter`).
pub struct SystemMediaController {
    inner: Option<imp::PlatformMediaControls>,
}

impl SystemMediaController {
    #[must_use]
    pub fn attach(hwnd_raw: isize, tx: Sender<MediaControlEvent>) -> Self {
        Self {
            inner: imp::PlatformMediaControls::attach(hwnd_raw, tx),
        }
    }

    pub fn update(&mut self, meta: &MediaMetadataUpdate) {
        if let Some(ref mut inner) = self.inner {
            inner.update(meta);
        }
    }
}
