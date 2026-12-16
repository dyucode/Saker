use crate::gst_nvdec::GstNvdecEngine;
use crate::mpv_gl::{BasicState, MpvGlEngine, MpvTelemetry, TrackInfo};
use crate::storage::is_audio_path;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::Arc;

fn is_legacy_mpv_preferred(path: &str) -> bool {
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rmvb" | "rm" | "wmv" | "asf" | "flv" | "f4v" | "vob" | "mpg" | "mpeg" | "avi" | "3gp" | "dat" | "ogv" | "divx"
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActiveBackend {
    GstNvdec,
    Mpv,
}

/// Dual-engine Linux/Jetson playback controller:
/// - On Jetson Orin (when `nvv4l2decoder` + `nvvidconv` are present and hwdec is ON),
///   routes video playback through `GstNvdecEngine` for 4K60 hardware NVDEC decoding.
/// - Routes audio-only files, software-decode mode, or non-Jetson Linux through `MpvGlEngine`.
pub struct PlayerEngine {
    mpv: MpvGlEngine,
    gst: Option<GstNvdecEngine>,
    gst_gl_ready: Cell<bool>,
    active: Cell<ActiveBackend>,
    hwdec_enabled: Cell<bool>,
    last_loaded: RefCell<Option<(String, Option<f64>)>>,
}

impl PlayerEngine {
    pub fn new(hwdec_enabled: bool, initial_volume: f64, sub_scale: f64) -> Result<Self, String> {
        let mpv = MpvGlEngine::new(hwdec_enabled, initial_volume, sub_scale)?;
        let gst = if GstNvdecEngine::is_jetson_available() {
            match GstNvdecEngine::new(initial_volume) {
                Ok(g) => {
                    eprintln!("[saker] Jetson NVDEC hardware engine enabled (GStreamer nvv4l2decoder)");
                    Some(g)
                }
                Err(e) => {
                    eprintln!("[saker] Jetson NVDEC init failed, falling back to libmpv: {e}");
                    None
                }
            }
        } else {
            None
        };

        Ok(Self {
            mpv,
            gst,
            gst_gl_ready: Cell::new(false),
            active: Cell::new(ActiveBackend::Mpv),
            hwdec_enabled: Cell::new(hwdec_enabled),
            last_loaded: RefCell::new(None),
        })
    }

    pub fn is_using_nvdec(&self) -> bool {
        self.active.get() == ActiveBackend::GstNvdec
            && self.gst.is_some()
            && self.gst_gl_ready.get()
    }

    pub fn init_gl_render_context<F>(&self, on_frame_ready: F) -> Result<(), String>
    where
        F: Fn() + Send + Sync + 'static,
    {
        let cb: Arc<dyn Fn() + Send + Sync> = Arc::new(on_frame_ready);
        let cb_mpv = Arc::clone(&cb);
        self.mpv.init_gl_render_context(move || cb_mpv())?;
        if let Some(ref gst) = self.gst {
            let cb_gst = Arc::clone(&cb);
            match gst.init_gl_resources(move || cb_gst()) {
                Ok(()) => self.gst_gl_ready.set(true),
                Err(e) => {
                    eprintln!("[saker] GstNvdecEngine GL init failed, using libmpv: {e}");
                    self.gst_gl_ready.set(false);
                    self.active.set(ActiveBackend::Mpv);
                }
            }
        }
        Ok(())
    }

    pub fn render_into_current_fbo(&self, width: i32, height: i32) {
        if self.active.get() == ActiveBackend::GstNvdec
            && let Some(ref gst) = self.gst
        {
            gst.render_into_current_fbo(width, height);
        } else {
            self.mpv.render_into_current_fbo(width, height);
        }
    }

    pub fn free_gl_render_context(&self) {
        self.gst_gl_ready.set(false);
        if let Some(ref gst) = self.gst {
            gst.free_gl_resources();
        }
        self.mpv.free_gl_render_context();
    }

    #[allow(dead_code)]
    pub fn shutdown_core(&self) {
        if let Some(ref gst) = self.gst {
            gst.stop();
        }
        self.mpv.shutdown_core();
    }

    pub fn drain_events(&self) {
        self.mpv.drain_events();
        if let Some(ref gst) = self.gst {
            gst.drain_events();
            if self.active.get() == ActiveBackend::GstNvdec && gst.take_fatal_error() {
                if let Some((path, start_secs)) = self.last_loaded.borrow().clone() {
                    eprintln!("[saker] GStreamer NVDEC error on '{path}', auto-falling back to libmpv");
                    gst.stop();
                    self.active.set(ActiveBackend::Mpv);
                    self.mpv.load_file(&path, start_secs);
                }
            }
        }
    }

    pub fn load_file(&self, path: &str, start_secs: Option<f64>) {
        *self.last_loaded.borrow_mut() = Some((path.to_string(), start_secs));
        let use_gst = self.gst.is_some()
            && self.gst_gl_ready.get()
            && self.hwdec_enabled.get()
            && !is_audio_path(path)
            && !is_legacy_mpv_preferred(path);
        if use_gst && let Some(ref gst) = self.gst {
            self.mpv.stop();
            self.active.set(ActiveBackend::GstNvdec);
            gst.load_file(path, start_secs);
        } else {
            if let Some(ref gst) = self.gst {
                gst.stop();
            }
            self.active.set(ActiveBackend::Mpv);
            self.mpv.load_file(path, start_secs);
        }
    }

    pub fn stop(&self) {
        if let Some(ref gst) = self.gst {
            gst.stop();
        }
        self.mpv.stop();
    }

    pub fn toggle_pause(&self) {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.toggle_pause();
        } else {
            self.mpv.toggle_pause();
        }
    }

    pub fn seek_absolute(&self, secs: f64) {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.seek_absolute(secs);
        } else {
            self.mpv.seek_absolute(secs);
        }
    }

    pub fn seek_relative(&self, delta: f64) {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.seek_relative(delta);
        } else {
            self.mpv.seek_relative(delta);
        }
    }

    pub fn set_volume(&self, vol: f64) {
        self.mpv.set_volume(vol);
        if let Some(ref gst) = self.gst {
            gst.set_volume(vol);
        }
    }

    pub fn set_mute(&self, muted: bool) {
        self.mpv.set_mute(muted);
        if let Some(ref gst) = self.gst {
            gst.set_mute(muted);
        }
    }

    pub fn set_speed(&self, speed: f64) {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.set_speed(speed);
        } else {
            self.mpv.set_speed(speed);
        }
    }

    pub fn set_hwdec(&self, enabled: bool) {
        self.hwdec_enabled.set(enabled);
        self.mpv.set_hwdec(enabled);
    }

    pub fn set_sub_scale(&self, scale: f64) {
        self.mpv.set_sub_scale(scale);
    }

    pub fn apply_auto_letterbox_sub(&self, win_w: f32, win_h: f32, vid_w: i64, vid_h: i64) {
        if !self.is_using_nvdec() {
            self.mpv.apply_auto_letterbox_sub(win_w, win_h, vid_w, vid_h);
        }
    }

    pub fn select_audio_track(&self, id: i64) {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.select_audio_track(id);
        } else {
            self.mpv.select_audio_track(id);
        }
    }

    pub fn select_sub_track(&self, id: i64) {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.select_sub_track(id);
        } else {
            self.mpv.select_sub_track(id);
        }
    }

    pub fn add_subtitle(&self, path: &str) {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.add_subtitle(path);
        } else {
            self.mpv.add_subtitle(path);
        }
    }

    pub fn query_tracks(&self) -> (Vec<TrackInfo>, Vec<TrackInfo>) {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.query_tracks()
        } else {
            self.mpv.query_tracks()
        }
    }

    pub fn current_subtitle_text(&self, pos_secs: f64) -> String {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.current_subtitle_text(pos_secs)
        } else {
            String::new()
        }
    }

    pub fn poll_basic(&self) -> BasicState {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.poll_basic()
        } else {
            self.mpv.poll_basic()
        }
    }

    pub fn poll_full_telemetry(&self) -> MpvTelemetry {
        if self.is_using_nvdec()
            && let Some(ref gst) = self.gst
        {
            gst.poll_full_telemetry()
        } else {
            self.mpv.poll_full_telemetry()
        }
    }
}
