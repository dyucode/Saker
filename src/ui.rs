use crate::player::{MpvEngine, PlaybackSnapshot};
use crate::video_host::{NativeVideoHost, WakeSignal};
use async_channel::Sender;
use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ExternalPaths, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Render,
    ScrollWheelEvent, SharedString, Styled, Window, WindowControlArea, div, px, rgb, rgba,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SUB_EXTS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "lrc"];

// FluentMPV-inspired Cinema Dark tokens
const ACCENT: u32 = 0xFFB547;
const ACCENT_INK: u32 = 0x1F1300;
const GLASS_BG: u32 = 0x0E121BD8;
const STATS_BG: u32 = 0x0C1018C2;
const GLASS_BORDER: u32 = 0xFFFFFF24;

pub struct PlayerView {
    video_host: Option<Arc<NativeVideoHost>>,
    engine: Option<Arc<MpvEngine>>,
    wake_tx: Sender<WakeSignal>,
    init_error: Option<String>,
    snapshot: PlaybackSnapshot,
    focus_handle: FocusHandle,
    show_chrome: bool,
    show_stats: bool,
    last_activity: Instant,
    osd_text: Option<(String, Instant)>,
    last_click: Option<Instant>,
    is_dragging_seek: bool,
}

impl PlayerView {
    pub fn new(initial_file: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle);

        let (wake_tx, wake_rx) = async_channel::bounded::<WakeSignal>(16);

        let (video_host, engine, init_error) = match extract_win32_hwnd(window) {
            Ok(hwnd) => match NativeVideoHost::attach_to_gpui_window(hwnd, wake_tx.clone()) {
                Ok(host) => {
                    let host = Arc::new(host);
                    match MpvEngine::new(host.wid(), wake_tx.clone()) {
                        Ok(eng) => {
                            let eng = Arc::new(eng);
                            if let Some(ref file) = initial_file {
                                host.set_visible(true);
                                eng.load_file(file);
                            }
                            (Some(host), Some(eng), None)
                        }
                        Err(e) => (Some(host), None, Some(e)),
                    }
                }
                Err(e) => (None, None, Some(e)),
            },
            Err(e) => (None, None, Some(e)),
        };

        // True 0-wakeups/sec event-driven UI sync loop + Hardware MPO 1px passthrough:
        // - Immersive mode (chrome + stats + OSD hidden): parks completely on `wake_rx.recv().await`
        //   with ZERO timers, ZERO polling, ZERO GPUI repaints, and full CPU C-state sleep!
        // - Active UI mode (OSC / Stats / OSD visible): crisp 250ms seekbar/Stats updates.
        cx.spawn(async move |this, cx| {
            let mut tick_count: u64 = 0;
            loop {
                let immersive = this
                    .read_with(cx, |view, _| {
                        view.snapshot.has_media
                            && !view.snapshot.is_paused
                            && !view.show_chrome
                            && !view.show_stats
                            && view.osd_text.is_none()
                    })
                    .unwrap_or(false);

                let mut woken_by_mouse = false;
                let mut woken_by_click = false;

                if immersive {
                    // 0 timers, 0 polling — blocks until Win32 mouse/click or mpv state change!
                    match wake_rx.recv().await {
                        Ok(WakeSignal::MouseWake) => woken_by_mouse = true,
                        Ok(WakeSignal::ClickTogglePause) => {
                            woken_by_mouse = true;
                            woken_by_click = true;
                        }
                        Ok(WakeSignal::StateChanged) => {}
                        Err(_) => break,
                    }
                } else {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                }

                // Drain any coalesced signals
                while let Ok(sig) = wake_rx.try_recv() {
                    match sig {
                        WakeSignal::MouseWake => woken_by_mouse = true,
                        WakeSignal::ClickTogglePause => {
                            woken_by_mouse = true;
                            woken_by_click = true;
                        }
                        WakeSignal::StateChanged => {}
                    }
                }
                tick_count = tick_count.wrapping_add(1);

                let keep_going = this.update(cx, |view, cx| {
                    let mut changed = false;

                    if woken_by_mouse {
                        view.last_activity = Instant::now();
                        if !view.show_chrome {
                            view.show_chrome = true;
                            changed = true;
                        }
                    }
                    if woken_by_click {
                        if let Some(eng) = view.engine.as_ref() {
                            eng.toggle_pause();
                            changed = true;
                        }
                    }

                    let ui_visible = view.show_chrome
                        || view.show_stats
                        || view.osd_text.is_some()
                        || !view.snapshot.has_media
                        || view.snapshot.is_paused;

                    // 2. Lock-free hot state check first (zero allocations during immersive playback!)
                    if let Some(eng) = view.engine.as_ref() {
                        let hot_has_media = eng.hot.has_media.load(std::sync::atomic::Ordering::Relaxed);
                        let hot_paused = eng.hot.is_paused.load(std::sync::atomic::Ordering::Relaxed);

                        if hot_has_media != view.snapshot.has_media {
                            if let Some(host) = view.video_host.as_ref() {
                                host.set_visible(hot_has_media);
                            }
                            view.snapshot = eng.snapshot();
                            changed = true;
                        } else if hot_paused != view.snapshot.is_paused {
                            view.snapshot = eng.snapshot();
                            if hot_paused {
                                if let Some(host) = view.video_host.as_ref() {
                                    host.set_mpo_passthrough(false);
                                }
                            }
                            changed = true;
                        } else if ui_visible {
                            let snap = if view.show_stats && hot_has_media && (tick_count % 2 == 0) {
                                eng.refresh_detailed_stats()
                            } else {
                                eng.snapshot()
                            };
                            if (snap.position - view.snapshot.position).abs() > 0.1
                                || (snap.duration - view.snapshot.duration).abs() > 0.1
                                || snap.is_muted != view.snapshot.is_muted
                                || (snap.volume - view.snapshot.volume).abs() > 0.1
                                || (snap.speed - view.snapshot.speed).abs() > 0.01
                                || snap.video_width != view.snapshot.video_width
                                || snap.hwdec_current != view.snapshot.hwdec_current
                                || (view.show_stats && tick_count % 2 == 0)
                            {
                                changed = true;
                            }
                            view.snapshot = snap;
                        }
                    }

                    // 3. Auto-hide chrome after 2.4s of inactivity
                    if view.snapshot.has_media
                        && !view.snapshot.is_paused
                        && view.show_chrome
                        && !view.is_dragging_seek
                        && view.last_activity.elapsed() > Duration::from_millis(2400)
                    {
                        view.show_chrome = false;
                        changed = true;
                    }

                    if let Some((_, ts)) = &view.osd_text {
                        if ts.elapsed() > Duration::from_millis(1400) {
                            view.osd_text = None;
                            changed = true;
                        }
                    }

                    // 4. Toggle Hardware MPO 1px passthrough cleanly
                    let should_mpo = view.snapshot.has_media
                        && !view.snapshot.is_paused
                        && !view.show_chrome
                        && !view.show_stats
                        && view.osd_text.is_none();
                    if let Some(host) = view.video_host.as_ref() {
                        host.set_mpo_passthrough(should_mpo);
                    }

                    if changed {
                        cx.notify();
                    }
                });

                if keep_going.is_err() {
                    break;
                }
            }
        })
        .detach();

        let has_initial = initial_file.is_some();
        Self {
            video_host,
            engine,
            wake_tx,
            init_error,
            snapshot: PlaybackSnapshot {
                has_media: has_initial,
                ..Default::default()
            },
            focus_handle,
            show_chrome: true,
            show_stats: false,
            last_activity: Instant::now(),
            osd_text: None,
            last_click: None,
            is_dragging_seek: false,
        }
    }

    fn show_osd(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        if let Some(host) = self.video_host.as_ref() {
            host.set_mpo_passthrough(false);
        }
        self.osd_text = Some((msg.into(), Instant::now()));
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();
    }

    fn wake_chrome(&mut self, cx: &mut Context<Self>) {
        self.last_activity = Instant::now();
        if let Some(host) = self.video_host.as_ref() {
            host.set_mpo_passthrough(false);
        }
        if !self.show_chrome {
            self.show_chrome = true;
            let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
            cx.notify();
        }
    }

    fn open_file_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let host = self.video_host.clone();
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(async move {
                    rfd::FileDialog::new()
                        .set_title("Open Video — VeloMPV")
                        .add_filter(
                            "Video & Audio",
                            &[
                                "mp4", "mkv", "avi", "mov", "webm", "flv", "wmv", "m4v", "ts",
                                "m2ts", "mpg", "mpeg", "mp3", "flac", "wav", "aac", "ogg", "opus",
                            ],
                        )
                        .add_filter("All Files", &["*"])
                        .pick_file()
                })
                .await;

            if let Some(path) = picked {
                let path_str = path.to_string_lossy().into_owned();
                if let Some(h) = host.as_ref() {
                    h.set_visible(true);
                }
                engine.load_file(&path_str);
                let _ = this.update(cx, |view, cx| {
                    view.snapshot.has_media = true;
                    view.wake_chrome(cx);
                    if let Some(h) = view.video_host.as_ref() {
                        h.sync_now();
                    }
                });
            }
        })
        .detach();
    }

    fn handle_drop(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        for p in paths.paths() {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let s = p.to_string_lossy();
            if SUB_EXTS.contains(&ext.as_str()) {
                engine.add_subtitle(&s);
                self.show_osd(format!("Subtitle: {}", p.file_name().unwrap_or_default().to_string_lossy()), cx);
            } else {
                if let Some(host) = self.video_host.as_ref() {
                    host.set_visible(true);
                }
                engine.load_file(&s);
                self.snapshot.has_media = true;
                self.wake_chrome(cx);
                break;
            }
        }
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;
        let shift = ev.keystroke.modifiers.shift;

        match key {
            "o" if ctrl => self.open_file_dialog(cx),
            "o" => self.open_file_dialog(cx),
            "i" => {
                self.show_stats = !self.show_stats;
                if self.show_stats {
                    if let Some(host) = self.video_host.as_ref() {
                        host.set_mpo_passthrough(false);
                    }
                    if let Some(eng) = self.engine.as_ref() {
                        self.snapshot = eng.refresh_detailed_stats();
                    }
                    let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
                }
                cx.notify();
            }
            "space" => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.toggle_pause();
                    let label = if self.snapshot.is_paused { "Play" } else { "Pause" };
                    self.show_osd(label, cx);
                    self.wake_chrome(cx);
                }
            }
            "left" => {
                if let Some(eng) = self.engine.as_ref() {
                    let delta = if shift { -30.0 } else { -5.0 };
                    eng.seek_relative(delta);
                    self.show_osd(format!("{delta:+.0}s"), cx);
                    self.wake_chrome(cx);
                }
            }
            "right" => {
                if let Some(eng) = self.engine.as_ref() {
                    let delta = if shift { 30.0 } else { 5.0 };
                    eng.seek_relative(delta);
                    self.show_osd(format!("{delta:+.0}s"), cx);
                    self.wake_chrome(cx);
                }
            }
            "up" => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.adjust_volume(5.0);
                    let v = (self.snapshot.volume + 5.0).clamp(0.0, 150.0);
                    self.show_osd(format!("Volume {v:.0}%"), cx);
                }
            }
            "down" => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.adjust_volume(-5.0);
                    let v = (self.snapshot.volume - 5.0).clamp(0.0, 150.0);
                    self.show_osd(format!("Volume {v:.0}%"), cx);
                }
            }
            "m" => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.toggle_mute();
                    let label = if self.snapshot.is_muted { "Unmuted" } else { "Muted" };
                    self.show_osd(label, cx);
                }
            }
            "f" | "enter" => {
                window.toggle_fullscreen();
                if let Some(host) = self.video_host.as_ref() {
                    host.sync_now();
                }
            }
            "escape" => {
                if self.show_stats {
                    self.show_stats = false;
                    cx.notify();
                } else if window.is_fullscreen() {
                    window.toggle_fullscreen();
                    if let Some(host) = self.video_host.as_ref() {
                        host.sync_now();
                    }
                }
            }
            "[" => {
                if let Some(eng) = self.engine.as_ref() {
                    let next = (self.snapshot.speed - 0.25).clamp(0.25, 4.0);
                    eng.set_speed(next);
                    self.show_osd(format!("Speed {next:.2}x"), cx);
                }
            }
            "]" => {
                if let Some(eng) = self.engine.as_ref() {
                    let next = (self.snapshot.speed + 0.25).clamp(0.25, 4.0);
                    eng.set_speed(next);
                    self.show_osd(format!("Speed {next:.2}x"), cx);
                }
            }
            "backspace" => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.set_speed(1.0);
                    self.show_osd("Speed 1.00x", cx);
                }
            }
            "," => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.step_frame(false);
                    self.show_osd("Prev Frame", cx);
                }
            }
            "." => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.step_frame(true);
                    self.show_osd("Next Frame", cx);
                }
            }
            "a" => {
                if let Some(eng) = self.engine.as_ref() {
                    let msg = eng.cycle_audio();
                    self.show_osd(msg, cx);
                }
            }
            "v" => {
                if let Some(eng) = self.engine.as_ref() {
                    let msg = eng.cycle_subtitle();
                    self.show_osd(msg, cx);
                }
            }
            "s" => {
                if let Some(eng) = self.engine.as_ref() {
                    let msg = eng.screenshot();
                    self.show_osd(msg, cx);
                }
            }
            "q" => {
                if let Some(eng) = self.engine.as_ref() {
                    let hq = eng.toggle_hq_mode();
                    self.snapshot.hq_mode = hq;
                    self.show_osd(
                        if hq {
                            "Quality: Cinema HQ (Lanczos + Deband)"
                        } else {
                            "Quality: Fast Zero-Copy (Peak Efficiency)"
                        },
                        cx,
                    );
                }
            }
            "e" => {
                if let Some(eng) = self.engine.as_ref() {
                    let ex = eng.toggle_audio_exclusive();
                    self.snapshot.audio_exclusive = ex;
                    self.show_osd(
                        if ex {
                            "Audio: WASAPI Exclusive (Bit-Perfect)"
                        } else {
                            "Audio: WASAPI Shared"
                        },
                        cx,
                    );
                }
            }
            "r" => {
                if let Some(eng) = self.engine.as_ref() {
                    let dr = eng.toggle_display_resample();
                    self.snapshot.display_resample = dr;
                    self.show_osd(
                        if dr {
                            "Sync: Display-Resample (Zero-Jitter High-Hz)"
                        } else {
                            "Sync: Audio Clock (Standard)"
                        },
                        cx,
                    );
                }
            }
            _ => {}
        }
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let err = self.init_error.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(rgb(0x0A0B0D))
            .gap(px(16.0))
            .child(
                div()
                    .px(px(12.0))
                    .py(px(4.0))
                    .rounded(px(999.0))
                    .bg(rgba(0xFFB5471F))
                    .border_1()
                    .border_color(rgba(0xFFB54755))
                    .text_xs()
                    .text_color(rgb(ACCENT))
                    .child("Rust · Zed GPUI · libmpv vo=gpu-next Zero-Copy"),
            )
            .child(
                div()
                    .text_size(px(40.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(0xF5F7FA))
                    .child("VeloMPV"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgba(0xFFFFFF99))
                    .child("Pure zero-copy 4K HDR native player · Zero Ads · Zero Telemetry"),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .flex()
                    .gap(px(10.0))
                    .child(
                        div()
                            .id("open-btn")
                            .cursor_pointer()
                            .px(px(22.0))
                            .py(px(10.0))
                            .rounded(px(10.0))
                            .bg(rgb(ACCENT))
                            .hover(|s| s.bg(rgb(0xFFC56B)))
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(ACCENT_INK))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.open_file_dialog(cx)),
                            )
                            .child("Open Local Video (O)"),
                    ),
            )
            .child(
                div()
                    .mt(px(12.0))
                    .text_xs()
                    .text_color(rgba(0xFFFFFF66))
                    .child("Drop any video or subtitle file here · Space Play · I Stats for Nerds · F Fullscreen"),
            )
            .when_some(err, |el, msg| {
                el.child(
                    div()
                        .mt(px(12.0))
                        .px(px(14.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(rgba(0xF8717122))
                        .border_1()
                        .border_color(rgba(0xF8717166))
                        .text_xs()
                        .text_color(rgb(0xFCA5A5))
                        .child(SharedString::from(msg)),
                )
            })
    }

    fn render_stats_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snapshot;
        let dec_label = if s.is_zero_copy() {
            format!("{} · {} (Zero-Copy GPU)", s.current_vo, s.hwdec_current)
        } else if !s.hwdec_current.is_empty() {
            format!("{} · {}", s.current_vo, s.hwdec_current)
        } else {
            format!("{} · Software", s.current_vo)
        };
        let res_str = if s.video_width > 0 {
            if s.display_fps > 1.0 {
                let sync_tag = if s.display_resample { "display-resample" } else { "audio" };
                format!(
                    "{}×{} @ {:.3} fps → {:.2} Hz ({})",
                    s.video_width, s.video_height, s.fps, s.display_fps, sync_tag
                )
            } else {
                format!("{}×{} @ {:.3} fps", s.video_width, s.video_height, s.fps)
            }
        } else {
            "—".into()
        };
        let codec_str = format!(
            "{} / {}",
            if s.video_codec.is_empty() { "—" } else { &s.video_codec },
            if s.audio_codec.is_empty() { "No Audio" } else { &s.audio_codec }
        );
        let color_str = {
            let parts: Vec<&str> = [
                s.pixel_format.as_str(),
                s.color_primaries.as_str(),
                s.color_gamma.as_str(),
            ]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect();
            if parts.is_empty() {
                "—".into()
            } else if s.is_hdr() {
                format!("{} (HDR)", parts.join(" · "))
            } else {
                parts.join(" · ")
            }
        };
        let perf_str = format!("CPU {:.1}% · {:.0} MB RAM", s.cpu_percent, s.ram_mb);
        let bitrate_str = if s.video_bitrate_kbps > 0.0 {
            format!("{:.0} Kbps · Buffer {:.1}s", s.video_bitrate_kbps, s.cache_ahead_secs)
        } else {
            format!("Buffer {:.1}s", s.cache_ahead_secs)
        };
        let sync_str = format!("{} dropped · {:+.3}s A/V sync", s.dropped_frames, s.av_sync);

        let stat_row = |label: &'static str, value: String, highlight: bool| {
            div()
                .flex()
                .gap(px(12.0))
                .text_xs()
                .child(
                    div()
                        .w(px(96.0))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgba(0xFFFFFFB8))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .text_color(if highlight { rgb(ACCENT) } else { rgb(0xF0F4F8) })
                        .child(SharedString::from(value)),
                )
        };

        div()
            .id("stats-overlay")
            .absolute()
            .top(px(54.0))
            .left(px(18.0))
            .w(px(440.0))
            .px(px(16.0))
            .py(px(12.0))
            .rounded(px(12.0))
            .bg(rgba(STATS_BG))
            .border_1()
            .border_color(rgba(GLASS_BORDER))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(4.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(0xFFFFFF))
                            .child("Playback Info · VeloMPV Zero-Copy"),
                    )
                    .child(
                        div()
                            .id("close-stats-btn")
                            .cursor_pointer()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .hover(|s| s.bg(rgba(0xFFFFFF20)))
                            .text_xs()
                            .text_color(rgba(0xFFFFFFCC))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.show_stats = false;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child("✕"),
                    ),
            )
            .child(stat_row("Pipeline", dec_label, true))
            .child(stat_row("Process", perf_str, true))
            .child(stat_row("Resolution", res_str, false))
            .child(stat_row("Codecs", codec_str, false))
            .child(stat_row("Color", color_str, false))
            .child(stat_row("Bitrate", bitrate_str, false))
            .child(stat_row("Frames / Sync", sync_str, false))
    }

    fn render_top_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snapshot;
        let title = if s.title.is_empty() {
            "VeloMPV".to_string()
        } else {
            s.title.clone()
        };
        let badge = if s.video_width > 0 {
            let mut b = format!("{}p", s.video_height);
            if s.is_hdr() {
                b.push_str(" · HDR");
            }
            if s.is_zero_copy() {
                b.push_str(" · ZERO-COPY");
            }
            Some(b)
        } else {
            None
        };

        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(42.0))
            .px(px(14.0))
            .flex()
            .items_center()
            .justify_between()
            .bg(rgba(if s.has_media { 0x06080DC8 } else { 0x0A0B0D00 }))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgba(0xFFFFFFEE))
                            .truncate()
                            .child(SharedString::from(title)),
                    )
                    .when_some(badge, |el, b| {
                        el.child(
                            div()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .bg(rgba(0xFFFFFF18))
                                .text_xs()
                                .text_color(rgb(ACCENT))
                                .child(SharedString::from(b)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .when(s.has_media, |el| {
                        el.child(
                            div()
                                .id("stats-pill-btn")
                                .cursor_pointer()
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(rgba(if self.show_stats { 0xFFB54733 } else { 0xFFFFFF14 }))
                                .hover(|st| st.bg(rgba(0xFFFFFF26)))
                                .text_xs()
                                .text_color(if self.show_stats { rgb(ACCENT) } else { rgb(0xE8ECF2) })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.show_stats = !this.show_stats;
                                        if this.show_stats {
                                            if let Some(eng) = this.engine.as_ref() {
                                                this.snapshot = eng.refresh_detailed_stats();
                                            }
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child("Stats (I)"),
                        )
                    })
                    .child(
                        div()
                            .w(px(34.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                            .text_xs()
                            .text_color(rgba(0xFFFFFFDD))
                            .window_control_area(WindowControlArea::Min)
                            .child("—"),
                    )
                    .child(
                        div()
                            .w(px(34.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                            .text_xs()
                            .text_color(rgba(0xFFFFFFDD))
                            .window_control_area(WindowControlArea::Max)
                            .child(if window.is_maximized() { "❐" } else { "□" }),
                    )
                    .child(
                        div()
                            .w(px(34.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .hover(|st| st.bg(rgb(0xE81123)))
                            .text_xs()
                            .text_color(rgba(0xFFFFFFEE))
                            .window_control_area(WindowControlArea::Close)
                            .child("✕"),
                    ),
            )
    }

    fn render_bottom_osc(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snapshot;
        let pct = if s.duration > 0.1 {
            (s.position / s.duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let duration = s.duration;
        let time_label = format!("{} / {}", format_time(s.position), format_time(s.duration));
        let speed_label = format!("{:.2}x", s.speed);
        let vol_label = if s.is_muted {
            "Muted".to_string()
        } else {
            format!("Vol {:.0}%", s.volume)
        };
        let is_fs = window.is_fullscreen();

        let osc_btn = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(7.0))
                .hover(|st| st.bg(rgba(0xFFFFFF1E)))
                .text_xs()
                .text_color(rgb(0xEDF1F7))
                .child(text)
        };

        div()
            .id("bottom-osc")
            .absolute()
            .bottom(px(20.0))
            .left(px(36.0))
            .right(px(36.0))
            .px(px(18.0))
            .py(px(12.0))
            .rounded(px(14.0))
            .bg(rgba(GLASS_BG))
            .border_1()
            .border_color(rgba(GLASS_BORDER))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                // Seekbar track
                div()
                    .id("seekbar-hit")
                    .cursor_pointer()
                    .w_full()
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            this.is_dragging_seek = true;
                            let win_w = f32::from(window.viewport_size().width);
                            let track_left = 36.0 + 18.0;
                            let track_w = (win_w - track_left * 2.0).max(1.0);
                            let rel = ((f32::from(ev.position.x) - track_left) / track_w)
                                .clamp(0.0, 1.0);
                            if duration > 0.1 {
                                if let Some(eng) = this.engine.as_ref() {
                                    eng.seek_fast((rel as f64) * duration);
                                }
                            }
                            this.is_dragging_seek = false;
                            this.wake_chrome(cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(4.0))
                            .rounded(px(2.0))
                            .bg(rgba(0xFFFFFF33))
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(pct))
                                    .rounded(px(2.0))
                                    .bg(rgb(ACCENT)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("play-btn")
                                    .cursor_pointer()
                                    .px(px(14.0))
                                    .py(px(6.0))
                                    .rounded(px(999.0))
                                    .bg(rgb(0xFFFFFF))
                                    .hover(|st| st.bg(rgb(0xE8ECF2)))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(0x0A0B0D))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(eng) = this.engine.as_ref() {
                                                eng.toggle_pause();
                                                this.wake_chrome(cx);
                                            }
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(if s.is_paused { "▶ Play" } else { "❚❚ Pause" }),
                            )
                            .child(osc_btn("seek-back", "-10s").on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(eng) = this.engine.as_ref() {
                                        eng.seek_relative(-10.0);
                                        this.show_osd("-10s", cx);
                                    }
                                    cx.stop_propagation();
                                }),
                            ))
                            .child(osc_btn("seek-fwd", "+10s").on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(eng) = this.engine.as_ref() {
                                        eng.seek_relative(10.0);
                                        this.show_osd("+10s", cx);
                                    }
                                    cx.stop_propagation();
                                }),
                            ))
                            .child(
                                div()
                                    .id("mute-btn")
                                    .cursor_pointer()
                                    .px(px(9.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .hover(|st| st.bg(rgba(0xFFFFFF1E)))
                                    .text_xs()
                                    .text_color(rgba(0xFFFFFFCC))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(eng) = this.engine.as_ref() {
                                                eng.toggle_mute();
                                            }
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(SharedString::from(vol_label)),
                            )
                            .child(
                                div()
                                    .ml(px(6.0))
                                    .text_xs()
                                    .text_color(rgba(0xFFFFFFB8))
                                    .child(SharedString::from(time_label)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .id("speed-btn")
                                    .cursor_pointer()
                                    .px(px(9.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .hover(|st| st.bg(rgba(0xFFFFFF1E)))
                                    .text_xs()
                                    .text_color(rgb(ACCENT))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(eng) = this.engine.as_ref() {
                                                let next = if this.snapshot.speed >= 2.0 {
                                                    1.0
                                                } else {
                                                    this.snapshot.speed + 0.25
                                                };
                                                eng.set_speed(next);
                                                this.show_osd(format!("Speed {next:.2}x"), cx);
                                            }
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(SharedString::from(speed_label)),
                            )
                            .child(
                                div()
                                    .id("hq-btn")
                                    .cursor_pointer()
                                    .px(px(9.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .hover(|st| st.bg(rgba(0xFFFFFF1E)))
                                    .text_xs()
                                    .text_color(if s.hq_mode { rgb(ACCENT) } else { rgba(0xFFFFFFCC) })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(eng) = this.engine.as_ref() {
                                                let hq = eng.toggle_hq_mode();
                                                this.snapshot.hq_mode = hq;
                                                this.show_osd(
                                                    if hq {
                                                        "Quality: Cinema HQ (Lanczos + Deband)"
                                                    } else {
                                                        "Quality: Fast Zero-Copy"
                                                    },
                                                    cx,
                                                );
                                            }
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(if s.hq_mode { "HQ" } else { "Fast" }),
                            )
                            .child(osc_btn("audio-btn", "Audio").on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(eng) = this.engine.as_ref() {
                                        let msg = eng.cycle_audio();
                                        this.show_osd(msg, cx);
                                    }
                                    cx.stop_propagation();
                                }),
                            ))
                            .child(osc_btn("sub-btn", "Sub").on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(eng) = this.engine.as_ref() {
                                        let msg = eng.cycle_subtitle();
                                        this.show_osd(msg, cx);
                                    }
                                    cx.stop_propagation();
                                }),
                            ))
                            .child(osc_btn("open-more-btn", "Open").on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.open_file_dialog(cx);
                                    cx.stop_propagation();
                                }),
                            ))
                            .child(
                                osc_btn("fs-btn", if is_fs { "Exit FS" } else { "Full" })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.toggle_fullscreen();
                                            if let Some(h) = this.video_host.as_ref() {
                                                h.sync_now();
                                            }
                                            cx.stop_propagation();
                                        }),
                                    ),
                            ),
                    ),
            )
    }
}

impl Focusable for PlayerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_media = self.snapshot.has_media;
        let show_chrome = self.show_chrome || !has_media || self.snapshot.is_paused;
        let osd = self.osd_text.as_ref().map(|(s, _)| s.clone());

        div()
            .id("velo-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            // Transparent when video is playing so the zero-copy vo=gpu-next backdrop shines straight through!
            .bg(if has_media {
                rgba(0x00000000)
            } else {
                rgba(0x0A0B0DFF)
            })
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.handle_drop(paths, cx);
            }))
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                this.wake_chrome(cx);
            }))
            .on_scroll_wheel(cx.listener(|this, ev: &ScrollWheelEvent, _, cx| {
                let dy = match ev.delta {
                    gpui::ScrollDelta::Lines(p) => p.y,
                    gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / 40.0,
                };
                if let Some(eng) = this.engine.as_ref() {
                    let delta = if dy > 0.0 { 5.0 } else { -5.0 };
                    eng.adjust_volume(delta);
                    let v = (this.snapshot.volume + delta).clamp(0.0, 150.0);
                    this.show_osd(format!("Volume {v:.0}%"), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this.snapshot.has_media {
                        return;
                    }
                    let now = Instant::now();
                    if let Some(prev) = this.last_click {
                        if now.duration_since(prev) < Duration::from_millis(280) {
                            this.last_click = None;
                            window.toggle_fullscreen();
                            if let Some(h) = this.video_host.as_ref() {
                                h.sync_now();
                            }
                            return;
                        }
                    }
                    this.last_click = Some(now);
                    if let Some(eng) = this.engine.as_ref() {
                        eng.toggle_pause();
                        this.wake_chrome(cx);
                    }
                }),
            )
            .when(!has_media, |el| el.child(self.render_welcome(cx)))
            .when(show_chrome, |el| el.child(self.render_top_bar(window, cx)))
            .when(has_media && show_chrome, |el| {
                el.child(self.render_bottom_osc(window, cx))
            })
            .when(has_media && self.show_stats, |el| {
                el.child(self.render_stats_overlay(cx))
            })
            .when_some(osd, |el, msg| {
                el.child(
                    div()
                        .absolute()
                        .top(px(64.0))
                        .right(px(22.0))
                        .px(px(14.0))
                        .py(px(7.0))
                        .rounded(px(999.0))
                        .bg(rgba(GLASS_BG))
                        .border_1()
                        .border_color(rgba(GLASS_BORDER))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(0xFFFFFF))
                        .child(SharedString::from(msg)),
                )
            })
    }
}

fn extract_win32_hwnd(window: &Window) -> Result<isize, String> {
    let handle = HasWindowHandle::window_handle(window)
        .map_err(|e| format!("Failed to read raw window handle: {e}"))?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Ok(h.hwnd.get()),
        _ => Err("Unsupported non-Win32 window handle".into()),
    }
}

fn format_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "0:00".into();
    }
    let total = secs.floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}
