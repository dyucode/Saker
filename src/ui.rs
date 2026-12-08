use crate::player::{ChapterItem, MediaTrack, MpvEngine, PlaybackSnapshot, scan_sibling_videos};
use crate::storage::{
    AccentTheme, SakerConfig, WatchHistoryEntry, load_config, load_history, lookup_resume_position,
    record_watch_progress, save_config, save_history,
};
use crate::video_host::{NativeVideoHost, WakeSignal};
use async_channel::{Receiver, Sender};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ExternalPaths, FocusHandle, Focusable, Image, ImageFormat, ImageSource,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, Render, ScrollWheelEvent, SharedString, Styled, Window, WindowControlArea, div,
    img, px, rgb, rgba,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const SUB_EXTS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "lrc"];

// Saker Darkroom Optical Design Tokens (synced with assets/brand/BRAND_DESIGN_SYSTEM.md)
const CANVAS_VOID: u32 = 0x080A0F;
const GLASS_BG: u32 = 0x0E121BD8;
const SURFACE_SLATE: u32 = 0x141822;
const STATS_BG: u32 = 0x0C1018C2;
const GLASS_BORDER: u32 = 0xFFFFFF24;
const TEXT_PRIMARY: u32 = 0xF8FAFC;
const TEXT_MUTED: u32 = 0x8B949E;

const MARK_AMBER_BYTES: &[u8] = include_bytes!("../assets/brand/saker-mark-amber.png");
const MARK_MONO_32_BYTES: &[u8] = include_bytes!("../assets/brand/saker-mark-mono-32.png");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActivePopover {
    None,
    Tracks,
    Chapters,
    Settings,
}

pub struct PlayerView {
    video_host: Option<Arc<NativeVideoHost>>,
    engine: Option<Arc<MpvEngine>>,
    wake_tx: Sender<WakeSignal>,
    init_error: Option<String>,
    config: SakerConfig,
    history: Vec<WatchHistoryEntry>,
    playlist: Vec<String>,
    playlist_index: usize,
    tracks: Vec<MediaTrack>,
    chapters: Vec<ChapterItem>,
    snapshot: PlaybackSnapshot,
    focus_handle: FocusHandle,
    mark_amber: Arc<Image>,
    mark_mono_32: Arc<Image>,
    show_chrome: bool,
    show_stats: bool,
    is_pip: bool,
    active_popover: ActivePopover,
    last_activity: Instant,
    osd_text: Option<(String, Instant)>,
    last_click: Option<Instant>,
    is_dragging_seek: bool,
}

impl PlayerView {
    pub fn new(
        initial_file: Option<String>,
        ipc_rx: Receiver<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle);

        let config = load_config();
        let history = load_history();
        let (wake_tx, wake_rx) = async_channel::bounded::<WakeSignal>(16);

        let (video_host, engine, init_error) = match extract_win32_hwnd(window) {
            Ok(hwnd) => match NativeVideoHost::attach_to_gpui_window(hwnd, wake_tx.clone()) {
                Ok(host) => {
                    let host = Arc::new(host);
                    match MpvEngine::new(host.wid(), wake_tx.clone(), &config) {
                        Ok(eng) => (Some(host), Some(Arc::new(eng)), None),
                        Err(e) => (Some(host), None, Some(e)),
                    }
                }
                Err(e) => (None, None, Some(e)),
            },
            Err(e) => (None, None, Some(e)),
        };

        let mark_amber = Arc::new(Image::from_bytes(
            ImageFormat::Png,
            MARK_AMBER_BYTES.to_vec(),
        ));
        let mark_mono_32 = Arc::new(Image::from_bytes(
            ImageFormat::Png,
            MARK_MONO_32_BYTES.to_vec(),
        ));

        let mut view = Self {
            video_host,
            engine,
            wake_tx,
            init_error,
            config,
            history,
            playlist: Vec::new(),
            playlist_index: 0,
            tracks: Vec::new(),
            chapters: Vec::new(),
            snapshot: PlaybackSnapshot::default(),
            focus_handle,
            mark_amber,
            mark_mono_32,
            show_chrome: true,
            show_stats: false,
            is_pip: false,
            active_popover: ActivePopover::None,
            last_activity: Instant::now(),
            osd_text: None,
            last_click: None,
            is_dragging_seek: false,
        };

        if let Some(file) = initial_file {
            view.open_media_path(&file, cx);
        }

        // Single-instance IPC listener (reuses this GPU-warm window when opening files from Explorer)
        cx.spawn(async move |this, cx| {
            while let Ok(incoming) = ipc_rx.recv().await {
                if incoming.is_empty() {
                    continue;
                }
                let res = this.update(cx, |view, cx| {
                    view.open_media_path(&incoming, cx);
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        // True 0-wakeups/sec event-driven UI sync loop + Hardware MPO 1px passthrough
        cx.spawn(async move |this, cx| {
            let mut tick_count: u64 = 0;
            loop {
                let immersive = this
                    .read_with(cx, |view, _| {
                        view.snapshot.has_media
                            && !view.snapshot.is_paused
                            && !view.show_chrome
                            && !view.show_stats
                            && view.active_popover == ActivePopover::None
                            && view.osd_text.is_none()
                    })
                    .unwrap_or(false);

                let mut woken_by_mouse = false;
                let mut woken_by_click = false;

                if immersive {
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
                    if woken_by_click && let Some(eng) = view.engine.as_ref() {
                        eng.toggle_pause();
                        changed = true;
                    }

                    let ui_visible = view.show_chrome
                        || view.show_stats
                        || view.active_popover != ActivePopover::None
                        || view.osd_text.is_some()
                        || !view.snapshot.has_media
                        || view.snapshot.is_paused;

                    if let Some(eng) = view.engine.as_ref() {
                        let hot_has_media = eng.hot.has_media.load(Ordering::Relaxed);
                        let hot_paused = eng.hot.is_paused.load(Ordering::Relaxed);

                        if hot_has_media != view.snapshot.has_media {
                            if let Some(host) = view.video_host.as_ref() {
                                host.set_visible(hot_has_media);
                            }
                            view.snapshot = eng.snapshot();
                            if hot_has_media {
                                view.chapters = eng.query_chapters();
                                view.tracks = eng.query_tracks();
                            }
                            changed = true;
                        } else if hot_paused != view.snapshot.is_paused {
                            view.snapshot = eng.snapshot();
                            if hot_paused {
                                view.save_current_progress();
                                if let Some(host) = view.video_host.as_ref() {
                                    host.set_mpo_passthrough(false);
                                }
                            }
                            changed = true;
                        } else if ui_visible {
                            let snap =
                                if view.show_stats && hot_has_media && tick_count.is_multiple_of(2)
                                {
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
                                || (view.show_stats && tick_count.is_multiple_of(2))
                            {
                                changed = true;
                            }
                            // Periodically refresh chapter markers once duration becomes known
                            if view.chapters.is_empty()
                                && snap.duration > 1.0
                                && tick_count.is_multiple_of(4)
                            {
                                view.chapters = eng.query_chapters();
                            }
                            view.snapshot = snap;
                        }
                    }

                    // Auto-hide chrome after 2.4s of inactivity
                    if view.snapshot.has_media
                        && !view.snapshot.is_paused
                        && view.show_chrome
                        && !view.is_dragging_seek
                        && view.active_popover == ActivePopover::None
                        && view.last_activity.elapsed() > Duration::from_millis(2400)
                    {
                        view.show_chrome = false;
                        changed = true;
                    }

                    if let Some((_, ts)) = &view.osd_text
                        && ts.elapsed() > Duration::from_millis(1400)
                    {
                        view.osd_text = None;
                        changed = true;
                    }

                    let should_mpo = view.snapshot.has_media
                        && !view.snapshot.is_paused
                        && !view.show_chrome
                        && !view.show_stats
                        && view.active_popover == ActivePopover::None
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

        view
    }

    const fn accent(&self) -> u32 {
        self.config.accent.hex()
    }

    const fn accent_ink(&self) -> u32 {
        self.config.accent.ink()
    }

    fn save_current_progress(&mut self) {
        if self.snapshot.has_media && !self.snapshot.file_path.is_empty() {
            record_watch_progress(
                &mut self.history,
                &self.snapshot.file_path,
                &self.snapshot.title,
                self.snapshot.position,
                self.snapshot.duration,
            );
        }
    }

    fn open_media_path(&mut self, path: &str, cx: &mut Context<Self>) {
        self.save_current_progress();
        let Some(eng) = self.engine.clone() else {
            return;
        };

        let resume = lookup_resume_position(&self.history, path);
        if let Some(host) = self.video_host.as_ref() {
            host.set_visible(true);
            host.set_mpo_passthrough(false);
        }
        eng.load_file(path, resume);

        // Scan sibling videos in same folder for seamless next/prev episode playback
        if !path.starts_with("http://") && !path.starts_with("https://") {
            let siblings = scan_sibling_videos(path);
            let idx = siblings
                .iter()
                .position(|p| p.eq_ignore_ascii_case(path))
                .unwrap_or(0);
            self.playlist = siblings;
            self.playlist_index = idx;
        } else {
            self.playlist = vec![path.to_string()];
            self.playlist_index = 0;
        }

        self.chapters.clear();
        self.tracks.clear();
        self.active_popover = ActivePopover::None;
        self.snapshot = eng.snapshot();
        if let Some(pos) = resume {
            self.show_osd(format!("已续播 {}", format_time(pos)), cx);
        }
        self.wake_chrome(cx);
        if let Some(host) = self.video_host.as_ref() {
            host.sync_now();
        }
    }

    fn play_playlist_delta(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.playlist.len() <= 1 {
            return;
        }
        let next = self.playlist_index as isize + delta;
        if next >= 0
            && (next as usize) < self.playlist.len()
            && let Some(target) = self.playlist.get(next as usize).cloned()
        {
            self.open_media_path(&target, cx);
            let name = Path::new(&target)
                .file_name()
                .map_or_else(|| target.clone(), |n| n.to_string_lossy().into_owned());
            self.show_osd(format!("切换剧集：{name}"), cx);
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

    fn toggle_popover(&mut self, target: ActivePopover, cx: &mut Context<Self>) {
        if self.active_popover == target {
            self.active_popover = ActivePopover::None;
        } else {
            self.active_popover = target;
            if let Some(eng) = self.engine.as_ref() {
                if target == ActivePopover::Tracks {
                    self.tracks = eng.query_tracks();
                } else if target == ActivePopover::Chapters {
                    self.chapters = eng.query_chapters();
                }
            }
            self.wake_chrome(cx);
        }
        cx.notify();
    }

    fn toggle_pip(&mut self, cx: &mut Context<Self>) {
        self.is_pip = !self.is_pip;
        self.active_popover = ActivePopover::None;
        if let Some(host) = self.video_host.as_ref() {
            host.set_pip_mode(self.is_pip);
        }
        self.show_osd(
            if self.is_pip {
                "画中画模式（置顶）"
            } else {
                "已返回主窗口"
            },
            cx,
        );
    }

    fn open_file_dialog(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(async move {
                    rfd::FileDialog::new()
                        .set_title("Open Media — Saker")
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
                let _ = this.update(cx, |view, cx| {
                    view.open_media_path(&path_str, cx);
                });
            }
        })
        .detach();
    }

    fn open_clipboard_url(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            let url = text.trim();
            if url.starts_with("http://")
                || url.starts_with("https://")
                || url.starts_with("rtsp://")
                || url.starts_with("\\\\")
            {
                self.open_media_path(url, cx);
                self.show_osd("正在直连播放剪贴板链接…", cx);
                return;
            }
        }
        self.show_osd(
            "请先复制 http(s):// 或 \\\\NAS 路径，再按 Ctrl+V / 点击此按钮",
            cx,
        );
    }

    fn handle_drop(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        for p in paths.paths() {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map_or_default(str::to_ascii_lowercase);
            let s = p.to_string_lossy().into_owned();
            if SUB_EXTS.contains(&ext.as_str()) {
                engine.add_subtitle(&s);
                let name = p
                    .file_name()
                    .map_or_else(|| s.clone(), |n| n.to_string_lossy().into_owned());
                self.show_osd(format!("外挂字幕：{name}"), cx);
            } else {
                self.open_media_path(&s, cx);
                break;
            }
        }
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;
        let shift = ev.keystroke.modifiers.shift;

        match key {
            "v" if ctrl => self.open_clipboard_url(cx),
            "o" => Self::open_file_dialog(cx),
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
                    let label = if self.snapshot.is_paused {
                        "播放"
                    } else {
                        "暂停"
                    };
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
                    self.show_osd(format!("音量 {v:.0}%"), cx);
                }
            }
            "down" => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.adjust_volume(-5.0);
                    let v = (self.snapshot.volume - 5.0).clamp(0.0, 150.0);
                    self.show_osd(format!("音量 {v:.0}%"), cx);
                }
            }
            "m" => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.toggle_mute();
                    let label = if self.snapshot.is_muted {
                        "取消静音"
                    } else {
                        "已静音"
                    };
                    self.show_osd(label, cx);
                }
            }
            "p" => self.toggle_pip(cx),
            "f" | "enter" => {
                if self.is_pip {
                    self.toggle_pip(cx);
                }
                window.toggle_fullscreen();
                if let Some(host) = self.video_host.as_ref() {
                    host.sync_now();
                }
            }
            "escape" => {
                if self.active_popover != ActivePopover::None {
                    self.active_popover = ActivePopover::None;
                    cx.notify();
                } else if self.show_stats {
                    self.show_stats = false;
                    cx.notify();
                } else if self.is_pip {
                    self.toggle_pip(cx);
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
                    self.show_osd(format!("倍速 {next:.2}x"), cx);
                }
            }
            "]" => {
                if let Some(eng) = self.engine.as_ref() {
                    let next = (self.snapshot.speed + 0.25).clamp(0.25, 4.0);
                    eng.set_speed(next);
                    self.show_osd(format!("倍速 {next:.2}x"), cx);
                }
            }
            "backspace" => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.set_speed(1.0);
                    self.show_osd("倍速 1.00x", cx);
                }
            }
            "," => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.step_frame(false);
                    self.show_osd("上一帧", cx);
                }
            }
            "." => {
                if let Some(eng) = self.engine.as_ref() {
                    eng.step_frame(true);
                    self.show_osd("下一帧", cx);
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
                    self.config.hq_mode = hq;
                    save_config(&self.config);
                    self.snapshot.hq_mode = hq;
                    self.show_osd(
                        if hq {
                            "画质：影院 HQ (Lanczos + Deband)"
                        } else {
                            "画质：极速零拷贝 (Fast Zero-Copy)"
                        },
                        cx,
                    );
                }
            }
            "e" => {
                if let Some(eng) = self.engine.as_ref() {
                    let ex = eng.toggle_audio_exclusive();
                    self.config.audio_exclusive = ex;
                    save_config(&self.config);
                    self.snapshot.audio_exclusive = ex;
                    self.show_osd(
                        if ex {
                            "音频：WASAPI Exclusive 独占直通"
                        } else {
                            "音频：WASAPI 共享模式"
                        },
                        cx,
                    );
                }
            }
            "r" => {
                if let Some(eng) = self.engine.as_ref() {
                    let dr = eng.toggle_display_resample();
                    self.config.display_resample = dr;
                    save_config(&self.config);
                    self.snapshot.display_resample = dr;
                    self.show_osd(
                        if dr {
                            "帧同步：Display-Resample (高刷无抖动)"
                        } else {
                            "帧同步：Audio Clock"
                        },
                        cx,
                    );
                }
            }
            _ => {}
        }
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = self.accent();
        let accent_ink = self.accent_ink();
        let err = self.init_error.clone();
        let recent: Vec<WatchHistoryEntry> = self.history.iter().take(5).cloned().collect();

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(rgb(CANVAS_VOID))
            .gap(px(14.0))
            .px(px(32.0))
            .child(
                img(ImageSource::Image(self.mark_amber.clone()))
                    .w(px(68.0))
                    .h(px(68.0)),
            )
            .child(
                div()
                    .text_size(px(36.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child("Saker"),
            )
            .child(
                div()
                    .px(px(12.0))
                    .py(px(4.0))
                    .rounded(px(999.0))
                    .bg(rgba(0xFFFFFF10))
                    .border_1()
                    .border_color(rgba(GLASS_BORDER))
                    .text_xs()
                    .text_color(rgb(accent))
                    .child("ZERO-WAKEUP NATIVE CINEMA · RUST · GPUI · LIBMPV GPU-NEXT"),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .gap(px(10.0))
                    .child(
                        div()
                            .id("open-btn")
                            .cursor_pointer()
                            .px(px(22.0))
                            .py(px(10.0))
                            .rounded(px(10.0))
                            .bg(rgb(accent))
                            .hover(|s| s.opacity(0.9))
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(accent_ink))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_this, _, _, cx| Self::open_file_dialog(cx)),
                            )
                            .child("打开本地视频 (O)"),
                    )
                    .child(
                        div()
                            .id("paste-url-btn")
                            .cursor_pointer()
                            .px(px(18.0))
                            .py(px(10.0))
                            .rounded(px(10.0))
                            .bg(rgb(SURFACE_SLATE))
                            .hover(|s| s.bg(rgba(0xFFFFFF1C)))
                            .border_1()
                            .border_color(rgba(GLASS_BORDER))
                            .text_sm()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.open_clipboard_url(cx)),
                            )
                            .child("播放剪贴板链接 (Ctrl+V)"),
                    ),
            )
            .child(
                div().text_xs().text_color(rgb(TEXT_MUTED)).child(
                    "拖入任意视频或字幕即可秒播 · Space 播放 · I 遥测面板 · P 画中画 · F 全屏",
                ),
            )
            .when(!recent.is_empty(), |el| {
                el.child(
                    div()
                        .mt(px(14.0))
                        .w(px(540.0))
                        .px(px(16.0))
                        .py(px(12.0))
                        .rounded(px(12.0))
                        .bg(rgb(SURFACE_SLATE))
                        .border_1()
                        .border_color(rgba(GLASS_BORDER))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .mb(px(2.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("最近播放 · CONTINUE WATCHING"),
                                )
                                .child(
                                    div()
                                        .id("clear-history-btn")
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.history.clear();
                                                save_history(&this.history);
                                                this.show_osd("已清除观看记录", cx);
                                            }),
                                        )
                                        .child("清除记录"),
                                ),
                        )
                        .children(recent.into_iter().enumerate().map(|(i, item)| {
                            let path_clone = item.path.clone();
                            let ratio = item.progress_ratio();
                            let time_str = if item.duration_secs > 1.0 {
                                format!(
                                    "{} / {}",
                                    format_time(item.position_secs),
                                    format_time(item.duration_secs)
                                )
                            } else {
                                "最近播放".into()
                            };
                            div()
                                .id(("recent-item", i))
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .hover(|s| s.bg(rgba(0xFFFFFF12)))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.open_media_path(&path_clone, cx);
                                    }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(SharedString::from(item.title)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(SharedString::from(time_str)),
                                        ),
                                )
                                .when(ratio > 0.01, |row| {
                                    row.child(
                                        div()
                                            .w_full()
                                            .h(px(2.5))
                                            .rounded(px(2.0))
                                            .bg(rgba(0xFFFFFF1C))
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(gpui::relative(ratio))
                                                    .rounded(px(2.0))
                                                    .bg(rgb(accent)),
                                            ),
                                    )
                                })
                        })),
                )
            })
            .when_some(err, |el, msg| {
                el.child(
                    div()
                        .mt(px(8.0))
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
        let accent = self.accent();
        let dec_label = if s.is_zero_copy() {
            format!("{} · {} (Zero-Copy GPU)", s.current_vo, s.hwdec_current)
        } else if !s.hwdec_current.is_empty() {
            format!("{} · {}", s.current_vo, s.hwdec_current)
        } else {
            format!("{} · Software", s.current_vo)
        };
        let res_str = if s.video_width > 0 {
            if s.display_fps > 1.0 {
                let sync_tag = if s.display_resample {
                    "display-resample"
                } else {
                    "audio"
                };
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
            if s.video_codec.is_empty() {
                "—"
            } else {
                &s.video_codec
            },
            if s.audio_codec.is_empty() {
                "无音频"
            } else {
                &s.audio_codec
            }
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
            format!(
                "{:.0} Kbps · 缓冲 {:.1}s",
                s.video_bitrate_kbps, s.cache_ahead_secs
            )
        } else {
            format!("缓冲 {:.1}s", s.cache_ahead_secs)
        };
        let sync_str = format!("丢帧 {} · 音画同步 {:+.3}s", s.dropped_frames, s.av_sync);

        let stat_row = |label: &'static str, value: String, highlight: bool| {
            div()
                .flex()
                .gap(px(12.0))
                .text_xs()
                .child(
                    div()
                        .w(px(88.0))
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
                        .text_color(if highlight {
                            rgb(accent)
                        } else {
                            rgb(TEXT_PRIMARY)
                        })
                        .child(SharedString::from(value)),
                )
        };

        div()
            .id("stats-overlay")
            .absolute()
            .top(px(52.0))
            .left(px(18.0))
            .w(px(456.0))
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
                            .text_color(rgb(TEXT_PRIMARY))
                            .child("播放信息 · Saker Optical Telemetry"),
                    )
                    .child(
                        div()
                            .id("close-stats-btn")
                            .cursor_pointer()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .hover(|st| st.bg(rgba(0xFFFFFF20)))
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
            .child(stat_row("渲染管线", dec_label, true))
            .child(stat_row("进程占用", perf_str, true))
            .child(stat_row("分辨率/刷新", res_str, false))
            .child(stat_row("编解码器", codec_str, false))
            .child(stat_row("色彩空间", color_str, false))
            .child(stat_row("码率/缓冲", bitrate_str, false))
            .child(stat_row("帧同步", sync_str, false))
    }

    fn render_active_popover(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let accent = self.accent();
        let accent_ink = self.accent_ink();
        match self.active_popover {
            ActivePopover::None => None,
            ActivePopover::Tracks => {
                let audio: Vec<MediaTrack> = self
                    .tracks
                    .iter()
                    .filter(|t| t.kind == "audio")
                    .cloned()
                    .collect();
                let subs: Vec<MediaTrack> = self
                    .tracks
                    .iter()
                    .filter(|t| t.kind == "sub")
                    .cloned()
                    .collect();
                Some(
                    div()
                        .id("tracks-popover")
                        .absolute()
                        .bottom(px(108.0))
                        .right(px(36.0))
                        .w(px(310.0))
                        .px(px(14.0))
                        .py(px(12.0))
                        .rounded(px(12.0))
                        .bg(rgba(GLASS_BG))
                        .border_1()
                        .border_color(rgba(GLASS_BORDER))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(TEXT_MUTED))
                                .child("音轨 · AUDIO"),
                        )
                        .children(audio.into_iter().enumerate().map(|(i, t)| {
                            let id = t.id;
                            let sel = t.selected;
                            div()
                                .id(("aud-track", i))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .bg(rgba(if sel { 0xFFFFFF18 } else { 0x00000000 }))
                                .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                                .text_xs()
                                .text_color(if sel { rgb(accent) } else { rgb(TEXT_PRIMARY) })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(eng) = this.engine.as_ref() {
                                            eng.select_audio_track(id);
                                            this.tracks = eng.query_tracks();
                                        }
                                        this.active_popover = ActivePopover::None;
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child(SharedString::from(t.label))
                        }))
                        .child(
                            div()
                                .mt(px(4.0))
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(TEXT_MUTED))
                                .child("字幕 · SUBTITLES"),
                        )
                        .child(
                            div()
                                .id("sub-off-item")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(eng) = this.engine.as_ref() {
                                            eng.select_sub_track(0);
                                        }
                                        this.active_popover = ActivePopover::None;
                                        this.show_osd("已关闭字幕", cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child("关闭字幕"),
                        )
                        .children(subs.into_iter().enumerate().map(|(i, t)| {
                            let id = t.id;
                            let sel = t.selected;
                            div()
                                .id(("sub-track", i))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .bg(rgba(if sel { 0xFFFFFF18 } else { 0x00000000 }))
                                .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                                .text_xs()
                                .text_color(if sel { rgb(accent) } else { rgb(TEXT_PRIMARY) })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(eng) = this.engine.as_ref() {
                                            eng.select_sub_track(id);
                                            this.tracks = eng.query_tracks();
                                        }
                                        this.active_popover = ActivePopover::None;
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child(SharedString::from(t.label))
                        })),
                )
            }
            ActivePopover::Chapters => {
                let chs = self.chapters.clone();
                Some(
                    div()
                        .id("chapters-popover")
                        .absolute()
                        .bottom(px(108.0))
                        .right(px(36.0))
                        .w(px(310.0))
                        .px(px(14.0))
                        .py(px(12.0))
                        .rounded(px(12.0))
                        .bg(rgba(GLASS_BG))
                        .border_1()
                        .border_color(rgba(GLASS_BORDER))
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(TEXT_MUTED))
                                .child(SharedString::from(format!(
                                    "章节 · CHAPTERS ({})",
                                    chs.len()
                                ))),
                        )
                        .when(chs.is_empty(), |el| {
                            el.child(
                                div()
                                    .py(px(6.0))
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("当前影片不含章节信息"),
                            )
                        })
                        .children(chs.into_iter().take(12).map(|ch| {
                            let target_t = ch.time_secs;
                            div()
                                .id(("chap-item", ch.index))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                                .flex()
                                .justify_between()
                                .gap(px(8.0))
                                .text_xs()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(eng) = this.engine.as_ref() {
                                            eng.seek_fast(target_t);
                                        }
                                        this.active_popover = ActivePopover::None;
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(SharedString::from(ch.title)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(SharedString::from(format_time(target_t))),
                                )
                        })),
                )
            }
            ActivePopover::Settings => {
                let themes = [
                    AccentTheme::CinemaAmber,
                    AccentTheme::KineticEmerald,
                    AccentTheme::GlacierCyan,
                ];
                let hq = self.config.hq_mode;
                let ex = self.config.audio_exclusive;
                let dr = self.config.display_resample;
                Some(
                    div()
                        .id("settings-popover")
                        .absolute()
                        .top(px(50.0))
                        .right(px(18.0))
                        .w(px(300.0))
                        .px(px(16.0))
                        .py(px(14.0))
                        .rounded(px(12.0))
                        .bg(rgba(GLASS_BG))
                        .border_1()
                        .border_color(rgba(GLASS_BORDER))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child("Saker 极简偏好"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("官方强调色 · Accent"),
                                )
                                .child(div().flex().gap(px(8.0)).children(
                                    themes.into_iter().enumerate().map(|(i, th)| {
                                        let active = self.config.accent == th;
                                        div()
                                            .id(("accent-swatch", i))
                                            .cursor_pointer()
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(8.0))
                                            .bg(if active {
                                                rgb(th.hex())
                                            } else {
                                                rgb(SURFACE_SLATE)
                                            })
                                            .border_1()
                                            .border_color(rgb(th.hex()))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(if active {
                                                rgb(th.ink())
                                            } else {
                                                rgb(TEXT_PRIMARY)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.config.accent = th;
                                                    save_config(&this.config);
                                                    this.show_osd(
                                                        format!("主题色：{}", th.label()),
                                                        cx,
                                                    );
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(match th {
                                                AccentTheme::CinemaAmber => "琥珀",
                                                AccentTheme::KineticEmerald => "翡翠",
                                                AccentTheme::GlacierCyan => "冰青",
                                            })
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .id("set-hq-row")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(rgb(SURFACE_SLATE))
                                .hover(|st| st.bg(rgba(0xFFFFFF18)))
                                .flex()
                                .justify_between()
                                .text_xs()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(eng) = this.engine.as_ref() {
                                            let next = eng.toggle_hq_mode();
                                            this.config.hq_mode = next;
                                            save_config(&this.config);
                                            this.snapshot.hq_mode = next;
                                            cx.notify();
                                        }
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(div().text_color(rgb(TEXT_PRIMARY)).child("画质模式 (Q)"))
                                .child(div().text_color(rgb(accent)).child(if hq {
                                    "Cinema HQ"
                                } else {
                                    "Fast Zero-Copy"
                                })),
                        )
                        .child(
                            div()
                                .id("set-dr-row")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(rgb(SURFACE_SLATE))
                                .hover(|st| st.bg(rgba(0xFFFFFF18)))
                                .flex()
                                .justify_between()
                                .text_xs()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(eng) = this.engine.as_ref() {
                                            let next = eng.toggle_display_resample();
                                            this.config.display_resample = next;
                                            save_config(&this.config);
                                            this.snapshot.display_resample = next;
                                            cx.notify();
                                        }
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(div().text_color(rgb(TEXT_PRIMARY)).child("高刷锁帧 (R)"))
                                .child(div().text_color(rgb(accent)).child(if dr {
                                    "Display-Resample"
                                } else {
                                    "Audio"
                                })),
                        )
                        .child(
                            div()
                                .id("set-wasapi-row")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(rgb(SURFACE_SLATE))
                                .hover(|st| st.bg(rgba(0xFFFFFF18)))
                                .flex()
                                .justify_between()
                                .text_xs()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(eng) = this.engine.as_ref() {
                                            let next = eng.toggle_audio_exclusive();
                                            this.config.audio_exclusive = next;
                                            save_config(&this.config);
                                            this.snapshot.audio_exclusive = next;
                                            cx.notify();
                                        }
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(div().text_color(rgb(TEXT_PRIMARY)).child("WASAPI 独占 (E)"))
                                .child(div().text_color(rgb(accent)).child(if ex {
                                    "已开启"
                                } else {
                                    "关闭"
                                })),
                        )
                        .child(
                            div()
                                .id("default-app-btn")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(rgb(accent))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(accent_ink))
                                .flex()
                                .justify_center()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    let _ = std::process::Command::new("cmd")
                                        .args([
                                            "/C",
                                            "start",
                                            "ms-settings:defaultapps?registeredAppUser=Saker",
                                        ])
                                        .spawn();
                                    cx.stop_propagation();
                                })
                                .child("设为 Windows 默认播放器"),
                        )
                        .child(
                            div()
                                .pt(px(4.0))
                                .border_t_1()
                                .border_color(rgba(GLASS_BORDER))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child("Saker v0.2.0 · Powered by libmpv · GPL-3.0 · 100% Ad-Free"),
                        ),
                )
            }
        }
    }

    fn render_top_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snapshot;
        let accent = self.accent();
        let title = if s.title.is_empty() {
            "Saker".to_string()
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
            .bg(rgba(if s.has_media { 0x06080DC8 } else { 0x080A0F00 }))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        img(ImageSource::Image(self.mark_mono_32.clone()))
                            .w(px(16.0))
                            .h(px(16.0)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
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
                                .text_color(rgb(accent))
                                .child(SharedString::from(b)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .when(self.is_pip, |el| {
                        el.child(
                            div()
                                .id("exit-pip-top-btn")
                                .cursor_pointer()
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(rgb(accent))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(self.accent_ink()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.toggle_pip(cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child("返回主窗口"),
                        )
                    })
                    .when(s.has_media && !self.is_pip, |el| {
                        el.child(
                            div()
                                .id("stats-pill-btn")
                                .cursor_pointer()
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(rgba(if self.show_stats {
                                    0xFFFFFF24
                                } else {
                                    0xFFFFFF12
                                }))
                                .hover(|st| st.bg(rgba(0xFFFFFF26)))
                                .text_xs()
                                .text_color(if self.show_stats {
                                    rgb(accent)
                                } else {
                                    rgb(TEXT_PRIMARY)
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.show_stats = !this.show_stats;
                                        if this.show_stats {
                                            if let Some(eng) = this.engine.as_ref() {
                                                this.snapshot = eng.refresh_detailed_stats();
                                            }
                                            let _ = this.wake_tx.try_send(WakeSignal::StateChanged);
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
                            .id("settings-gear-btn")
                            .cursor_pointer()
                            .w(px(30.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                            .text_xs()
                            .text_color(if self.active_popover == ActivePopover::Settings {
                                rgb(accent)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_popover(ActivePopover::Settings, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child("⚙"),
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
        let accent = self.accent();
        let pct = if s.duration > 0.1 {
            (s.position / s.duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let duration = s.duration;
        let time_label = format!("{} / {}", format_time(s.position), format_time(s.duration));
        let speed_label = format!("{:.2}x", s.speed);
        let vol_label = if s.is_muted {
            "静音".to_string()
        } else {
            format!("{:.0}%", s.volume)
        };
        let is_fs = window.is_fullscreen();
        let has_queue = self.playlist.len() > 1;
        let chapters_for_ticks: Vec<f32> = if duration > 1.0 {
            self.chapters
                .iter()
                .filter_map(|c| {
                    let r = (c.time_secs / duration) as f32;
                    if r > 0.01 && r < 0.99 { Some(r) } else { None }
                })
                .collect()
        } else {
            Vec::new()
        };

        let osc_btn = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(7.0))
                .hover(|st| st.bg(rgba(0xFFFFFF1E)))
                .text_xs()
                .text_color(rgb(TEXT_PRIMARY))
                .child(text)
        };

        div()
            .id("bottom-osc")
            .absolute()
            .bottom(px(18.0))
            .left(px(if self.is_pip { 12.0 } else { 36.0 }))
            .right(px(if self.is_pip { 12.0 } else { 36.0 }))
            .px(px(16.0))
            .py(px(11.0))
            .rounded(px(14.0))
            .bg(rgba(GLASS_BG))
            .border_1()
            .border_color(rgba(GLASS_BORDER))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                // Seekbar track with chapter tick marks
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
                            let inset = if this.is_pip {
                                12.0 + 16.0
                            } else {
                                36.0 + 16.0
                            };
                            let track_w = (win_w - inset * 2.0).max(1.0);
                            let rel =
                                ((f32::from(ev.position.x) - inset) / track_w).clamp(0.0, 1.0);
                            if duration > 0.1
                                && let Some(eng) = this.engine.as_ref()
                            {
                                eng.seek_fast(f64::from(rel) * duration);
                            }
                            this.is_dragging_seek = false;
                            this.wake_chrome(cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(4.0))
                            .rounded(px(2.0))
                            .bg(rgba(0xFFFFFF2E))
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(pct))
                                    .rounded(px(2.0))
                                    .bg(rgb(accent)),
                            )
                            .children(chapters_for_ticks.into_iter().map(|r| {
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(gpui::relative(r))
                                    .w(px(2.0))
                                    .bg(rgb(CANVAS_VOID))
                            })),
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
                            .gap(px(5.0))
                            .when(has_queue && !self.is_pip, |el| {
                                el.child(osc_btn("prev-ep", "⏮").on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.play_playlist_delta(-1, cx);
                                        cx.stop_propagation();
                                    }),
                                ))
                            })
                            .child(
                                div()
                                    .id("play-btn")
                                    .cursor_pointer()
                                    .px(px(14.0))
                                    .py(px(5.0))
                                    .rounded(px(999.0))
                                    .bg(rgb(0xFFFFFF))
                                    .hover(|st| st.bg(rgb(0xE8ECF2)))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(CANVAS_VOID))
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
                                    .child(if s.is_paused {
                                        "▶ 播放"
                                    } else {
                                        "❚❚ 暂停"
                                    }),
                            )
                            .when(has_queue && !self.is_pip, |el| {
                                el.child(osc_btn("next-ep", "⏭").on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.play_playlist_delta(1, cx);
                                        cx.stop_propagation();
                                    }),
                                ))
                            })
                            .when(!self.is_pip, |el| {
                                el.child(osc_btn("seek-back", "-10s").on_mouse_down(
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
                                        .px(px(8.0))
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
                            })
                            .child(
                                div()
                                    .ml(px(6.0))
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(SharedString::from(time_label)),
                            ),
                    )
                    .when(!self.is_pip, |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .id("speed-btn")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .hover(|st| st.bg(rgba(0xFFFFFF1E)))
                                        .text_xs()
                                        .text_color(rgb(accent))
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
                                                    this.show_osd(format!("倍速 {next:.2}x"), cx);
                                                }
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(SharedString::from(speed_label)),
                                )
                                .child(osc_btn("tracks-btn", "轨道").on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.toggle_popover(ActivePopover::Tracks, cx);
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(osc_btn("chapters-btn", "章节").on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.toggle_popover(ActivePopover::Chapters, cx);
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(osc_btn("pip-btn", "画中画").on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.toggle_pip(cx);
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(
                                    osc_btn("fs-btn", if is_fs { "退出全屏" } else { "全屏" })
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
                        )
                    }),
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
        let show_chrome = self.show_chrome
            || !has_media
            || self.snapshot.is_paused
            || self.active_popover != ActivePopover::None;
        let osd = self.osd_text.as_ref().map(|(s, _)| s.clone());

        div()
            .id("saker-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .bg(if has_media {
                rgba(0x0000_0000)
            } else {
                rgba(0x080A_0FFF)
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
                    this.show_osd(format!("音量 {v:.0}%"), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if this.active_popover != ActivePopover::None {
                        this.active_popover = ActivePopover::None;
                        cx.notify();
                        return;
                    }
                    if !this.snapshot.has_media {
                        return;
                    }
                    let now = Instant::now();
                    if let Some(prev) = this.last_click
                        && now.duration_since(prev) < Duration::from_millis(280)
                    {
                        this.last_click = None;
                        if this.is_pip {
                            this.toggle_pip(cx);
                        } else {
                            window.toggle_fullscreen();
                            if let Some(h) = this.video_host.as_ref() {
                                h.sync_now();
                            }
                        }
                        return;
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
            .when_some(self.render_active_popover(cx), gpui::ParentElement::child)
            .when_some(osd, |el, msg| {
                el.child(
                    div()
                        .absolute()
                        .top(px(58.0))
                        .right(px(22.0))
                        .px(px(14.0))
                        .py(px(7.0))
                        .rounded(px(999.0))
                        .bg(rgba(GLASS_BG))
                        .border_1()
                        .border_color(rgba(GLASS_BORDER))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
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
