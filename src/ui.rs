use crate::player::{MpvEngine, PlaybackSnapshot, RenderedFrame};
use gpui::{
    App, Bounds, Context, Corners, Element, ElementId, Entity, ExternalPaths, FocusHandle,
    Focusable, GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, KeyDownEvent,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Render,
    RenderImage, ScrollWheelEvent, SharedString, StatefulInteractiveElement, Styled, Window,
    WindowControlArea, div, point, px, rgb, rgba, size,
};
use gpui::prelude::FluentBuilder;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SUB_EXTS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "lrc"];

/// High-performance GPUI Element that paints the latest libmpv BGRA frame via the GPU Sprite Atlas
/// and immediately evicts the previous texture to keep VRAM flat.
struct VideoCanvas {
    engine: Arc<MpvEngine>,
    frame: Option<Arc<RenderedFrame>>,
}

impl IntoElement for VideoCanvas {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for VideoCanvas {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("velo-video-canvas".into()))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let scale = window.scale_factor();
        let w = (f32::from(bounds.size.width) * scale).round() as u32;
        let h = (f32::from(bounds.size.height) * scale).round() as u32;
        if w >= 160 && h >= 90 {
            self.engine.set_render_size(w, h);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(frame) = self.frame.as_ref() else {
            return;
        };

        let last_image: Entity<Option<Arc<RenderImage>>> = window.use_state(cx, |_, _| None);

        // Compute aspect-fit bounds inside container
        let cw = f32::from(bounds.size.width);
        let ch = f32::from(bounds.size.height);
        let fw = frame.width as f32;
        let fh = frame.height as f32;
        let scale = if fw > 0.0 && fh > 0.0 {
            (cw / fw).min(ch / fh)
        } else {
            1.0
        };
        let dw = (fw * scale).max(0.0);
        let dh = (fh * scale).max(0.0);
        let dest = Bounds::new(
            point(
                bounds.origin.x + px((cw - dw) * 0.5),
                bounds.origin.y + px((ch - dh) * 0.5),
            ),
            size(px(dw), px(dh)),
        );

        let prev = last_image.update(cx, |slot, _| {
            let changed = slot
                .as_ref()
                .map(|cur| !Arc::ptr_eq(cur, &frame.image))
                .unwrap_or(true);
            if changed {
                slot.replace(frame.image.clone())
            } else {
                None
            }
        });

        let _ = window.paint_image(dest, Corners::default(), frame.image.clone(), 0, false);

        if let Some(old) = prev {
            cx.drop_image(old, Some(window));
        }
    }
}

pub struct PlayerView {
    engine: Option<Arc<MpvEngine>>,
    init_error: Option<String>,
    focus_handle: FocusHandle,
    snapshot: PlaybackSnapshot,
    osd_message: Option<(String, Instant)>,
    last_activity: Instant,
    osc_hovered: bool,
    last_frame_seq: u64,
    last_click_time: Option<Instant>,
}

impl Focusable for PlayerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PlayerView {
    pub fn new(initial_file: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window);

        let (engine, init_error) = match MpvEngine::new() {
            Ok(eng) => {
                let eng = Arc::new(eng);
                if let Some(file) = initial_file {
                    eng.load_file(&file);
                }
                (Some(eng), None)
            }
            Err(e) => (None, Some(e)),
        };

        // 120Hz lightweight UI sync loop: only triggers GPUI redraw when a new video frame arrives or state changes
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;

                let keep_going = this.update(cx, |view, cx| {
                    let mut dirty = false;

                    if let Some(eng) = &view.engine {
                        let snap = eng.snapshot();
                        if snap.frame_seq != view.last_frame_seq
                            || (snap.position - view.snapshot.position).abs() > 0.12
                            || snap.is_paused != view.snapshot.is_paused
                            || snap.has_media != view.snapshot.has_media
                            || snap.duration != view.snapshot.duration
                            || (snap.volume - view.snapshot.volume).abs() > 0.5
                            || snap.is_muted != view.snapshot.is_muted
                            || (snap.speed - view.snapshot.speed).abs() > 0.01
                            || snap.title != view.snapshot.title
                            || snap.video_width != view.snapshot.video_width
                        {
                            view.last_frame_seq = snap.frame_seq;
                            view.snapshot = snap;
                            dirty = true;
                        }
                    }

                    if let Some((_, expires)) = &view.osd_message {
                        if Instant::now() >= *expires {
                            view.osd_message = None;
                            dirty = true;
                        }
                    }

                    // Trigger redraw once auto-hide threshold passes
                    if view.snapshot.has_media
                        && !view.snapshot.is_paused
                        && !view.osc_hovered
                        && view.last_activity.elapsed() >= Duration::from_millis(2400)
                        && view.last_activity.elapsed() < Duration::from_millis(2500)
                    {
                        dirty = true;
                    }

                    if dirty {
                        cx.notify();
                    }
                });

                if keep_going.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            engine,
            init_error,
            focus_handle,
            snapshot: PlaybackSnapshot::default(),
            osd_message: None,
            last_activity: Instant::now(),
            osc_hovered: false,
            last_frame_seq: 0,
            last_click_time: None,
        }
    }

    fn show_osd(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.osd_message = Some((msg.into(), Instant::now() + Duration::from_millis(1300)));
        self.last_activity = Instant::now();
        cx.notify();
    }

    fn open_file_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(eng) = self.engine.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(async {
                    rfd::FileDialog::new()
                        .add_filter(
                            "Media Files",
                            &[
                                "mp4", "mkv", "avi", "mov", "webm", "m4v", "ts", "m2ts", "flv",
                                "wmv", "mp3", "flac", "wav",
                            ],
                        )
                        .add_filter("All Files", &["*"])
                        .pick_file()
                })
                .await;

            if let Some(path) = picked {
                let s = path.to_string_lossy().into_owned();
                eng.load_file(&s);
                let _ = this.update(cx, |view, cx| {
                    view.last_activity = Instant::now();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn handle_drop(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let Some(eng) = self.engine.clone() else {
            return;
        };
        for path in paths.paths() {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let path_str = path.to_string_lossy();
            if SUB_EXTS.contains(&ext.as_str()) && self.snapshot.has_media {
                eng.add_subtitle(&path_str);
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.show_osd(format!("Subtitle loaded: {name}"), cx);
            } else {
                eng.load_file(&path_str);
                self.last_activity = Instant::now();
                cx.notify();
                break;
            }
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_activity = Instant::now();
        let key = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        let ctrl = event.keystroke.modifiers.control;

        if ctrl && key == "o" {
            self.open_file_dialog(cx);
            return;
        }

        let Some(eng) = self.engine.clone() else {
            return;
        };

        match key {
            "space" => {
                if self.snapshot.has_media {
                    eng.toggle_pause();
                    let next = if self.snapshot.is_paused { "Play" } else { "Pause" };
                    self.show_osd(next, cx);
                }
            }
            "left" => {
                if self.snapshot.has_media {
                    let delta = if shift { -30.0 } else { -5.0 };
                    eng.seek_relative(delta);
                    self.show_osd(format!("{}s", delta as i32), cx);
                }
            }
            "right" => {
                if self.snapshot.has_media {
                    let delta = if shift { 30.0 } else { 5.0 };
                    eng.seek_relative(delta);
                    self.show_osd(format!("+{}s", delta as i32), cx);
                }
            }
            "up" => {
                let v = (self.snapshot.volume + 5.0).clamp(0.0, 150.0);
                eng.set_volume(v);
                self.show_osd(format!("Volume {}%", v.round() as i32), cx);
            }
            "down" => {
                let v = (self.snapshot.volume - 5.0).clamp(0.0, 150.0);
                eng.set_volume(v);
                self.show_osd(format!("Volume {}%", v.round() as i32), cx);
            }
            "m" => {
                eng.toggle_mute();
                self.show_osd(if self.snapshot.is_muted { "Unmuted" } else { "Muted" }, cx);
            }
            "f" | "enter" => {
                window.toggle_fullscreen();
            }
            "escape" => {
                if window.is_fullscreen() {
                    window.toggle_fullscreen();
                }
            }
            "[" => {
                let sp = (self.snapshot.speed - 0.25).clamp(0.25, 4.0);
                eng.set_speed(sp);
                self.show_osd(format!("Speed {sp:.2}x"), cx);
            }
            "]" => {
                let sp = (self.snapshot.speed + 0.25).clamp(0.25, 4.0);
                eng.set_speed(sp);
                self.show_osd(format!("Speed {sp:.2}x"), cx);
            }
            "backspace" => {
                eng.set_speed(1.0);
                self.show_osd("Speed 1.0x", cx);
            }
            "." => {
                if self.snapshot.has_media {
                    eng.frame_step();
                    self.show_osd("Next Frame", cx);
                }
            }
            "," => {
                if self.snapshot.has_media {
                    eng.frame_back_step();
                    self.show_osd("Prev Frame", cx);
                }
            }
            "s" => {
                if self.snapshot.has_media {
                    let _ = eng.take_screenshot();
                    self.show_osd("Screenshot saved to Pictures\\VeloMPV", cx);
                }
            }
            "a" => {
                if self.snapshot.has_media {
                    eng.cycle_audio();
                    self.show_osd("Switched Audio Track", cx);
                }
            }
            "v" => {
                if self.snapshot.has_media {
                    eng.cycle_sub();
                    self.show_osd("Switched Subtitle Track", cx);
                }
            }
            "o" => self.open_file_dialog(cx),
            _ => {}
        }
    }

    fn handle_wheel(&mut self, event: &ScrollWheelEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(eng) = self.engine.clone() else {
            return;
        };
        let dy = event.delta.pixel_delta(px(20.0)).y;
        let step = if f32::from(dy) > 0.0 { 5.0 } else { -5.0 };
        let v = (self.snapshot.volume + step).clamp(0.0, 150.0);
        eng.set_volume(v);
        self.show_osd(format!("Volume {}%", v.round() as i32), cx);
    }

    fn cycle_speed(&mut self, cx: &mut Context<Self>) {
        let Some(eng) = self.engine.clone() else { return };
        let presets = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];
        let next = presets
            .iter()
            .copied()
            .find(|&p| p > self.snapshot.speed + 0.05)
            .unwrap_or(presets[0]);
        eng.set_speed(next);
        self.show_osd(format!("Speed {next:.2}x"), cx);
    }

    fn format_time(sec: f64) -> String {
        if !sec.is_finite() || sec < 0.0 {
            return "00:00".into();
        }
        let total = sec as u64;
        let h = total / 3600;
        let m = (total % 3600) / 60;
        let s = total % 60;
        if h > 0 {
            format!("{h}:{m:02}:{s:02}")
        } else {
            format!("{m:02}:{s:02}")
        }
    }
}

impl Render for PlayerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_media = self.snapshot.has_media;
        let show_chrome = !has_media
            || self.snapshot.is_paused
            || self.osc_hovered
            || self.last_activity.elapsed() < Duration::from_millis(2400);

        let progress_ratio = if self.snapshot.duration > 0.0 {
            (self.snapshot.position / self.snapshot.duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        let vol_ratio = (self.snapshot.volume / 150.0).clamp(0.0, 1.0) as f32;
        let title_display: SharedString = if self.snapshot.title.is_empty() {
            "VeloMPV".into()
        } else {
            self.snapshot.title.clone().into()
        };

        let res_badge = if self.snapshot.video_width > 0 && self.snapshot.video_height > 0 {
            let tier = if self.snapshot.video_height >= 2100 {
                "4K · "
            } else if self.snapshot.video_height >= 1060 {
                "1080p · "
            } else if self.snapshot.video_height >= 700 {
                "720p · "
            } else {
                ""
            };
            let fps_part = if self.snapshot.fps_rendered > 1.0 {
                format!(" · {:.0} fps", self.snapshot.fps_rendered)
            } else {
                String::new()
            };
            Some(format!(
                "{tier}{}×{}{fps_part}",
                self.snapshot.video_width, self.snapshot.video_height
            ))
        } else {
            None
        };

        let frame = self.engine.as_ref().and_then(|e| e.latest_frame());

        let mut root = div()
            .id("velo-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .bg(rgb(0x09090d))
            .text_color(rgb(0xf4f4f8))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_scroll_wheel(cx.listener(Self::handle_wheel))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                this.handle_drop(paths, cx);
            }))
            .on_mouse_move(cx.listener(|this, _ev: &MouseMoveEvent, _window, cx| {
                this.last_activity = Instant::now();
                cx.notify();
            }));

        // Layer 1: GPU Video Canvas
        if let Some(eng) = &self.engine {
            root = root.child(
                div()
                    .id("video-hit-area")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev: &MouseDownEvent, window, _cx| {
                            this.focus_handle.focus(window);
                            let now = Instant::now();
                            let is_double = this
                                .last_click_time
                                .map(|t| now.duration_since(t) < Duration::from_millis(320))
                                .unwrap_or(false);
                            this.last_click_time = Some(now);
                            if is_double && this.snapshot.has_media {
                                window.toggle_fullscreen();
                            }
                        }),
                    )
                    .child(VideoCanvas {
                        engine: eng.clone(),
                        frame,
                    }),
            );
        }

        // Layer 2: Welcome Screen (when no media loaded)
        if !has_media {
            let err_msg = self.init_error.clone();
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(460.0))
                            .p(px(36.0))
                            .rounded(px(20.0))
                            .bg(rgba(0x16161ee6))
                            .border_1()
                            .border_color(rgba(0xffffff24))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(16.0))
                            .child(
                                // Gradient-accent geometric icon
                                div()
                                    .w(px(64.0))
                                    .h(px(64.0))
                                    .rounded(px(16.0))
                                    .bg(rgb(0xf97316))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(28.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(0xffffff))
                                    .child("▶"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(26.0))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .child("VeloMPV"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .text_color(rgba(0xffffffa8))
                                            .child("Pure Rust · Zed GPUI 120fps · libmpv"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(12.0))
                                    .mt(px(6.0))
                                    .child(
                                        div()
                                            .id("btn-open-video")
                                            .px(px(22.0))
                                            .py(px(10.0))
                                            .rounded(px(10.0))
                                            .bg(rgb(0xf97316))
                                            .hover(|s| s.bg(rgb(0xfb923c)))
                                            .cursor_pointer()
                                            .text_size(px(13.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x0b0b0f))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_file_dialog(cx);
                                            }))
                                            .child("Open Video"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-demo-stream")
                                            .px(px(18.0))
                                            .py(px(10.0))
                                            .rounded(px(10.0))
                                            .bg(rgba(0xffffff1a))
                                            .hover(|s| s.bg(rgba(0xffffff2c)))
                                            .border_1()
                                            .border_color(rgba(0xffffff26))
                                            .cursor_pointer()
                                            .text_size(px(13.5))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(eng) = &this.engine {
                                                    eng.load_file("av://lavfi:testsrc2=duration=60:size=1280x720:rate=60");
                                                    this.show_osd("60fps Test Stream Loaded", cx);
                                                }
                                            }))
                                            .child("60fps Test Pattern"),
                                    ),
                            )
                            .child(
                                div()
                                    .mt(px(4.0))
                                    .text_size(px(11.5))
                                    .text_color(rgba(0xffffff7a))
                                    .child("Drop any video or subtitle · Space Play/Pause · F Fullscreen · O Open"),
                            )
                            .child(
                                div()
                                    .id("btn-default-apps")
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .rounded(px(8.0))
                                    .hover(|s| s.bg(rgba(0xffffff14)))
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .text_color(rgba(0xffffffa8))
                                    .on_click(cx.listener(|_, _, _, _| {
                                        #[cfg(target_os = "windows")]
                                        {
                                            let _ = std::process::Command::new("cmd")
                                                .args(["/C", "start", "", "ms-settings:defaultapps?registeredAppUser=VeloMPV"])
                                                .spawn();
                                        }
                                    }))
                                    .child("⚙ Set as Windows Default Video Player · 100% Ad-Free"),
                            )
                            .when_some(err_msg, |el, msg| {
                                el.child(
                                    div()
                                        .mt(px(8.0))
                                        .p(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(0xef444428))
                                        .text_size(px(12.0))
                                        .text_color(rgb(0xfca5a5))
                                        .child(msg),
                                )
                            }),
                    ),
            );
        }

        // Layer 3: OSD Feedback Pill
        if let Some((msg, _)) = &self.osd_message {
            root = root.child(
                div()
                    .absolute()
                    .top(px(64.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(18.0))
                            .py(px(8.0))
                            .rounded(px(20.0))
                            .bg(rgba(0x14141ce0))
                            .border_1()
                            .border_color(rgba(0xffffff28))
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(msg.clone()),
                    ),
            );
        }

        // Layer 4: Top Floating Header Bar (auto-hides during playback)
        if show_chrome {
            let mut header = div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(44.0))
                .pl(px(16.0))
                .pr(px(6.0))
                .bg(rgba(0x09090dc8))
                .border_b_1()
                .border_color(rgba(0xffffff12))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag)
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .bg(rgba(0xf9731630))
                                .border_1()
                                .border_color(rgba(0xf9731666))
                                .text_size(px(10.5))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(0xfdba74))
                                .child("GPUI"),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgba(0xffffffeb))
                                .child(title_display),
                        )
                        .when_some(res_badge, |el, badge| {
                            el.child(
                                div()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .bg(rgba(0xffffff1a))
                                    .text_size(px(11.0))
                                    .text_color(rgba(0xffffffcc))
                                    .child(badge),
                            )
                        }),
                );

            header = header.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("hdr-open")
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .hover(|s| s.bg(rgba(0xffffff1c)))
                            .cursor_pointer()
                            .text_size(px(12.0))
                            .text_color(rgba(0xffffffd0))
                            .on_click(cx.listener(|this, _, _, cx| this.open_file_dialog(cx)))
                            .child("Open"),
                    )
                    .child(
                        div()
                            .id("hdr-fs")
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .hover(|s| s.bg(rgba(0xffffff1c)))
                            .cursor_pointer()
                            .text_size(px(12.0))
                            .text_color(rgba(0xffffffd0))
                            .on_click(cx.listener(|_, _, window, _| window.toggle_fullscreen()))
                            .child("Fullscreen"),
                    )
                    .child(div().w(px(1.0)).h(px(16.0)).mx(px(4.0)).bg(rgba(0xffffff1f)))
                    .child(
                        div()
                            .id("win-min")
                            .w(px(34.0))
                            .h(px(30.0))
                            .rounded(px(6.0))
                            .hover(|s| s.bg(rgba(0xffffff1a)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.0))
                            .text_color(rgba(0xffffffcc))
                            .on_click(cx.listener(|_, _, window, _| window.minimize_window()))
                            .child("—"),
                    )
                    .child(
                        div()
                            .id("win-max")
                            .w(px(34.0))
                            .h(px(30.0))
                            .rounded(px(6.0))
                            .hover(|s| s.bg(rgba(0xffffff1a)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.0))
                            .text_color(rgba(0xffffffcc))
                            .on_click(cx.listener(|_, _, window, _| window.zoom_window()))
                            .child("□"),
                    )
                    .child(
                        div()
                            .id("win-close")
                            .w(px(34.0))
                            .h(px(30.0))
                            .rounded(px(6.0))
                            .hover(|s| s.bg(rgb(0xdc2626)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.0))
                            .text_color(rgba(0xffffffdd))
                            .on_click(cx.listener(|_, _, window, _| window.remove_window()))
                            .child("✕"),
                    ),
            );

            root = root.child(header);
        }

        // Layer 5: Floating IINA-style Dark Glass OSC (bottom center)
        if has_media && show_chrome {
            let play_glyph = if self.snapshot.is_paused { "▶" } else { "❚❚" };
            let vol_label = if self.snapshot.is_muted || self.snapshot.volume <= 0.1 {
                "Muted".to_string()
            } else {
                format!("{}%", self.snapshot.volume.round() as i32)
            };
            let speed_num = format!("{:.2}", self.snapshot.speed);
            let speed_trimmed = speed_num.trim_end_matches('0').trim_end_matches('.');
            let speed_label = format!("{speed_trimmed}x");

            let duration = self.snapshot.duration;

            root = root.child(
                div()
                    .absolute()
                    .bottom(px(24.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("floating-osc")
                            .w(px(660.0))
                            .px(px(18.0))
                            .py(px(12.0))
                            .rounded(px(16.0))
                            .bg(rgba(0x13131ad9))
                            .border_1()
                            .border_color(rgba(0xffffff26))
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                                this.osc_hovered = *hovered;
                                this.last_activity = Instant::now();
                                cx.notify();
                            }))
                            // Row 0: Interactive Timeline Bar
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .w(px(48.0))
                                            .text_size(px(11.5))
                                            .text_color(rgba(0xffffffb0))
                                            .child(Self::format_time(self.snapshot.position)),
                                    )
                                    .child(
                                        div()
                                            .id("seek-track")
                                            .flex_1()
                                            .h(px(16.0))
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                    if duration > 0.0 {
                                                        // Approximate click ratio relative to centered 660px OSC
                                                        let win_w = f32::from(window.viewport_size().width);
                                                        let track_w = 508.0_f32;
                                                        let track_left = (win_w - track_w) * 0.5;
                                                        let click_x = f32::from(ev.position.x);
                                                        let ratio = ((click_x - track_left) / track_w).clamp(0.0, 1.0) as f64;
                                                        if let Some(eng) = &this.engine {
                                                            eng.seek_absolute(duration * ratio);
                                                            this.show_osd(Self::format_time(duration * ratio), cx);
                                                        }
                                                    }
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(px(5.0))
                                                    .rounded(px(3.0))
                                                    .bg(rgba(0xffffff2a))
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(gpui::relative(progress_ratio))
                                                            .bg(rgb(0xf97316)),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w(px(48.0))
                                            .flex()
                                            .justify_end()
                                            .text_size(px(11.5))
                                            .text_color(rgba(0xffffffb0))
                                            .child(Self::format_time(self.snapshot.duration)),
                                    ),
                            )
                            // Row 1: Transport Controls
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    // Left: Mute & Volume
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .id("btn-mute")
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(7.0))
                                                    .hover(|s| s.bg(rgba(0xffffff1a)))
                                                    .cursor_pointer()
                                                    .text_size(px(12.0))
                                                    .text_color(rgba(0xffffffd8))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(eng) = &this.engine {
                                                            eng.toggle_mute();
                                                            this.show_osd(
                                                                if this.snapshot.is_muted { "Unmuted" } else { "Muted" },
                                                                cx,
                                                            );
                                                        }
                                                    }))
                                                    .child(vol_label),
                                            )
                                            .child(
                                                div()
                                                    .w(px(64.0))
                                                    .h(px(4.0))
                                                    .rounded(px(2.0))
                                                    .bg(rgba(0xffffff28))
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(gpui::relative(vol_ratio))
                                                            .bg(rgb(0xfdba74)),
                                                    ),
                                            ),
                                    )
                                    // Center: -10s / Play / +30s
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(10.0))
                                            .child(
                                                div()
                                                    .id("btn-rw")
                                                    .px(px(10.0))
                                                    .py(px(6.0))
                                                    .rounded(px(8.0))
                                                    .hover(|s| s.bg(rgba(0xffffff1c)))
                                                    .cursor_pointer()
                                                    .text_size(px(12.5))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(eng) = &this.engine {
                                                            eng.seek_relative(-10.0);
                                                            this.show_osd("-10s", cx);
                                                        }
                                                    }))
                                                    .child("-10s"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-play")
                                                    .w(px(40.0))
                                                    .h(px(40.0))
                                                    .rounded(px(20.0))
                                                    .bg(rgb(0xf4f4f8))
                                                    .hover(|s| s.bg(rgb(0xffffff)))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(14.0))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(rgb(0x0b0b0f))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(eng) = &this.engine {
                                                            eng.toggle_pause();
                                                            this.last_activity = Instant::now();
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(play_glyph),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-ff")
                                                    .px(px(10.0))
                                                    .py(px(6.0))
                                                    .rounded(px(8.0))
                                                    .hover(|s| s.bg(rgba(0xffffff1c)))
                                                    .cursor_pointer()
                                                    .text_size(px(12.5))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(eng) = &this.engine {
                                                            eng.seek_relative(30.0);
                                                            this.show_osd("+30s", cx);
                                                        }
                                                    }))
                                                    .child("+30s"),
                                            ),
                                    )
                                    // Right: Speed / Audio / Sub / Shot / FS
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .id("btn-speed")
                                                    .px(px(8.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .hover(|s| s.bg(rgba(0xffffff1c)))
                                                    .cursor_pointer()
                                                    .text_size(px(12.0))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.cycle_speed(cx);
                                                    }))
                                                    .child(speed_label),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-audio")
                                                    .px(px(8.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .hover(|s| s.bg(rgba(0xffffff1c)))
                                                    .cursor_pointer()
                                                    .text_size(px(12.0))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(eng) = &this.engine {
                                                            eng.cycle_audio();
                                                            this.show_osd("Cycled Audio Track", cx);
                                                        }
                                                    }))
                                                    .child("AUD"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-sub")
                                                    .px(px(8.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .hover(|s| s.bg(rgba(0xffffff1c)))
                                                    .cursor_pointer()
                                                    .text_size(px(12.0))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(eng) = &this.engine {
                                                            eng.cycle_sub();
                                                            this.show_osd("Cycled Subtitle Track", cx);
                                                        }
                                                    }))
                                                    .child("SUB"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-shot")
                                                    .px(px(8.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .hover(|s| s.bg(rgba(0xffffff1c)))
                                                    .cursor_pointer()
                                                    .text_size(px(12.0))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(eng) = &this.engine {
                                                            let _ = eng.take_screenshot();
                                                            this.show_osd("Screenshot saved", cx);
                                                        }
                                                    }))
                                                    .child("SHOT"),
                                            ),
                                    ),
                            ),
                    ),
            );
        }

        root
    }
}
