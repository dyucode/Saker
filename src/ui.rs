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
    MouseUpEvent, ParentElement, Render, ScrollWheelEvent, SharedString, Styled, Window,
    WindowControlArea, div, img, linear_color_stop, linear_gradient, px, rgb, rgba,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const SUB_EXTS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "lrc"];
const GRAPH_SAMPLES: usize = 36;

// Saker Darkroom Optical Design Tokens (synced with assets/brand/BRAND_DESIGN_SYSTEM.md)
const CANVAS_VOID: u32 = 0x080A0F;
const GLASS_BG: u32 = 0x0E121BE6;
const DRAWER_BG: u32 = 0x0E121BF0;
const SURFACE_SLATE: u32 = 0x141822;
const SURFACE_CARD: u32 = 0x191F2C;
const STATS_BG: u32 = 0x0B0F17CC;
const GLASS_BORDER: u32 = 0xFFFFFF22;
const GLASS_BORDER_STRONG: u32 = 0xFFFFFF36;
const TEXT_PRIMARY: u32 = 0xF8FAFC;
const TEXT_SECONDARY: u32 = 0xCBD5E1;
const TEXT_MUTED: u32 = 0x8B949E;

const CHAPTER_BADGE_COLORS: &[u32] = &[
    0x0EA5E9, 0xF97316, 0x10B981, 0xA855F7, 0xEC4899, 0xEAB308, 0x6366F1, 0x14B8A6,
];

const MARK_AMBER_BYTES: &[u8] = include_bytes!("../assets/brand/saker-mark-amber.png");
const MARK_MONO_32_BYTES: &[u8] = include_bytes!("../assets/brand/saker-mark-mono-32.png");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActivePopover {
    None,
    Tracks,
    Speed,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DrawerTab {
    Chapters,
    Queue,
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

    // Interactive chrome & modal states
    show_chrome: bool,
    show_stats: bool,
    is_pip: bool,
    drawer_open: bool,
    drawer_tab: DrawerTab,
    active_popover: ActivePopover,
    last_activity: Instant,
    osd_text: Option<(String, Instant)>,
    last_click: Option<Instant>,

    // Smooth seekbar & volume dragging state
    is_dragging_seek: bool,
    seek_hover_ratio: Option<f32>,
    seek_drag_ratio: Option<f32>,
    is_dragging_volume: bool,
    vol_drag_start_x: f32,
    vol_drag_start_val: f64,

    // Draggable Stats for Nerds state + live graph history
    stats_pos: (f32, f32),
    is_dragging_stats: bool,
    stats_drag_anchor: (f32, f32),
    bitrate_history: VecDeque<f64>,
    read_history: VecDeque<f64>,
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
            Ok(hwnd) => match NativeVideoHost::attach_to_gpui_window(hwnd) {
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

        // Wire OS-level window close (Alt+F4 / Taskbar Close / CloseMainWindow) cleanly with 0 deadlock!
        let close_host = video_host.clone();
        let close_engine = engine.clone();
        window.on_window_should_close(cx, move |_window, cx| {
            if let Some(eng) = close_engine.as_ref() {
                let snap = eng.snapshot();
                if snap.has_media && !snap.file_path.is_empty() {
                    let mut hist = load_history();
                    record_watch_progress(
                        &mut hist,
                        &snap.file_path,
                        &snap.title,
                        snap.position,
                        snap.duration,
                    );
                }
                eng.stop_for_exit();
            }
            if let Some(host) = close_host.as_ref() {
                host.shutdown_hide();
            }
            cx.quit();
            // Safety watchdog: guarantee zero zombie process even if libmpv D3D11 teardown lingers
            let _ = std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                std::process::exit(0);
            });
            true
        });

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
            drawer_open: false,
            drawer_tab: DrawerTab::Chapters,
            active_popover: ActivePopover::None,
            last_activity: Instant::now(),
            osd_text: None,
            last_click: None,
            is_dragging_seek: false,
            seek_hover_ratio: None,
            seek_drag_ratio: None,
            is_dragging_volume: false,
            vol_drag_start_x: 0.0,
            vol_drag_start_val: 100.0,
            stats_pos: (20.0, 58.0),
            is_dragging_stats: false,
            stats_drag_anchor: (0.0, 0.0),
            bitrate_history: VecDeque::with_capacity(GRAPH_SAMPLES),
            read_history: VecDeque::with_capacity(GRAPH_SAMPLES),
        };

        if let Some(file) = initial_file {
            view.open_media_path(&file, true, cx);
        }

        // Single-instance IPC listener: brings Saker to front & loads double-clicked files
        cx.spawn(async move |this, cx| {
            while let Ok(incoming) = ipc_rx.recv().await {
                let res = this.update(cx, |view, cx| {
                    if let Some(host) = view.video_host.as_ref() {
                        host.bring_to_front();
                    }
                    if !incoming.is_empty() {
                        view.open_media_path(&incoming, true, cx);
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        // True 0-wakeups/sec event-driven UI sync loop
        cx.spawn(async move |this, cx| {
            let mut tick_count: u64 = 0;
            loop {
                let immersive = this
                    .read_with(cx, |view, _| {
                        view.snapshot.has_media
                            && !view.snapshot.is_paused
                            && !view.show_chrome
                            && !view.show_stats
                            && !view.drawer_open
                            && view.active_popover == ActivePopover::None
                            && view.osd_text.is_none()
                    })
                    .unwrap_or(false);

                if immersive {
                    // 0 timers, 0 polling — blocks until mouse/key wake or mpv state change!
                    if wake_rx.recv().await.is_err() {
                        break;
                    }
                } else {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                }

                while wake_rx.try_recv().is_ok() {}
                tick_count = tick_count.wrapping_add(1);

                let keep_going = this.update(cx, |view, cx| {
                    let mut changed = false;

                    let ui_visible = view.show_chrome
                        || view.show_stats
                        || view.drawer_open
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
                            }
                            changed = true;
                        } else if ui_visible {
                            let poll_stats =
                                view.show_stats && hot_has_media && tick_count.is_multiple_of(2);
                            let snap = if poll_stats {
                                eng.refresh_detailed_stats()
                            } else {
                                eng.snapshot()
                            };
                            if poll_stats {
                                push_sample(&mut view.bitrate_history, snap.video_bitrate_kbps);
                                push_sample(&mut view.read_history, snap.read_speed_kbs);
                            }
                            if (snap.position - view.snapshot.position).abs() > 0.1
                                || (snap.duration - view.snapshot.duration).abs() > 0.1
                                || snap.is_muted != view.snapshot.is_muted
                                || (snap.volume - view.snapshot.volume).abs() > 0.1
                                || (snap.speed - view.snapshot.speed).abs() > 0.01
                                || snap.video_width != view.snapshot.video_width
                                || snap.current_chapter != view.snapshot.current_chapter
                                || snap.hwdec_current != view.snapshot.hwdec_current
                                || poll_stats
                            {
                                changed = true;
                            }
                            if view.chapters.is_empty()
                                && snap.duration > 1.0
                                && tick_count.is_multiple_of(4)
                            {
                                view.chapters = eng.query_chapters();
                                view.tracks = eng.query_tracks();
                            }
                            // Periodic progress autosave every ~10 seconds during playback
                            if hot_has_media
                                && !hot_paused
                                && tick_count.is_multiple_of(40)
                                && snap.position > 5.0
                            {
                                view.snapshot = snap;
                                view.save_current_progress();
                            } else {
                                view.snapshot = snap;
                            }
                        }
                    }

                    // Auto-hide chrome after 2.6s of inactivity
                    if view.snapshot.has_media
                        && !view.snapshot.is_paused
                        && view.show_chrome
                        && !view.is_dragging_seek
                        && !view.is_dragging_volume
                        && !view.drawer_open
                        && view.active_popover == ActivePopover::None
                        && view.last_activity.elapsed() > Duration::from_millis(2600)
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

    /// Bulletproof graceful shutdown: saves progress, silences & stops mpv, hides windows, quits cleanly.
    fn exit_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_current_progress();
        if let Some(eng) = self.engine.as_ref() {
            eng.stop_for_exit();
        }
        if let Some(host) = self.video_host.as_ref() {
            host.shutdown_hide();
        }
        window.remove_window();
        cx.quit();
        let _ = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            std::process::exit(0);
        });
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

    fn return_to_welcome(&mut self, cx: &mut Context<Self>) {
        self.save_current_progress();
        if let Some(eng) = self.engine.as_ref() {
            eng.stop_for_exit();
            eng.hot.has_media.store(false, Ordering::SeqCst);
        }
        if let Some(host) = self.video_host.as_ref() {
            host.set_visible(false);
        }
        self.snapshot.has_media = false;
        self.drawer_open = false;
        self.show_stats = false;
        self.active_popover = ActivePopover::None;
        if self.is_pip {
            self.toggle_pip(cx);
        }
        self.show_chrome = true;
        self.history = load_history();
        cx.notify();
    }

    fn open_media_path(&mut self, path: &str, allow_resume: bool, cx: &mut Context<Self>) {
        self.save_current_progress();
        let Some(eng) = self.engine.clone() else {
            return;
        };

        let resume = if allow_resume && self.config.auto_resume {
            lookup_resume_position(&self.history, path)
        } else {
            None
        };

        if let Some(host) = self.video_host.as_ref() {
            host.set_visible(true);
        }
        eng.load_file(path, resume);

        if self.config.auto_folder_playlist
            && !path.starts_with("http://")
            && !path.starts_with("https://")
        {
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
        self.bitrate_history.clear();
        self.read_history.clear();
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

    fn play_playlist_index(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(target) = self.playlist.get(idx).cloned() {
            self.playlist_index = idx;
            self.open_media_path(&target, true, cx);
            let name = Path::new(&target)
                .file_name()
                .map_or_else(|| target.clone(), |n| n.to_string_lossy().into_owned());
            self.show_osd(format!("正在播放：{name}"), cx);
        }
    }

    fn play_playlist_delta(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.playlist.len() <= 1 {
            return;
        }
        let next = self.playlist_index as isize + delta;
        if next >= 0 && (next as usize) < self.playlist.len() {
            self.play_playlist_index(next as usize, cx);
        }
    }

    fn show_osd(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.osd_text = Some((msg.into(), Instant::now()));
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();
    }

    fn wake_chrome(&mut self, cx: &mut Context<Self>) {
        self.last_activity = Instant::now();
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
            if target == ActivePopover::Tracks
                && let Some(eng) = self.engine.as_ref()
            {
                self.tracks = eng.query_tracks();
            }
            self.wake_chrome(cx);
        }
        cx.notify();
    }

    fn toggle_drawer(&mut self, cx: &mut Context<Self>) {
        self.drawer_open = !self.drawer_open;
        if self.drawer_open {
            self.active_popover = ActivePopover::None;
            if let Some(eng) = self.engine.as_ref() {
                self.chapters = eng.query_chapters();
            }
            self.wake_chrome(cx);
        }
        cx.notify();
    }

    fn toggle_pip(&mut self, cx: &mut Context<Self>) {
        self.is_pip = !self.is_pip;
        self.active_popover = ActivePopover::None;
        self.drawer_open = false;
        if let Some(host) = self.video_host.as_ref() {
            host.set_pip_mode(self.is_pip);
        }
        self.show_osd(
            if self.is_pip {
                "画中画置顶模式"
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
                        .set_title("打开视频 — Saker")
                        .add_filter(
                            "视频与音频",
                            &[
                                "mp4", "mkv", "avi", "mov", "webm", "flv", "wmv", "m4v", "ts",
                                "m2ts", "mpg", "mpeg", "mp3", "flac", "wav", "aac", "ogg", "opus",
                            ],
                        )
                        .add_filter("所有文件", &["*"])
                        .pick_file()
                })
                .await;

            if let Some(path) = picked {
                let path_str = path.to_string_lossy().into_owned();
                let _ = this.update(cx, |view, cx| {
                    view.open_media_path(&path_str, true, cx);
                });
            }
        })
        .detach();
    }

    fn add_files_to_queue_dialog(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(async move {
                    rfd::FileDialog::new()
                        .set_title("添加到播放队列 — Saker")
                        .add_filter(
                            "视频与音频",
                            &[
                                "mp4", "mkv", "avi", "mov", "webm", "m4v", "ts", "m2ts", "mp3",
                                "flac",
                            ],
                        )
                        .pick_files()
                })
                .await;

            if let Some(files) = picked {
                let _ = this.update(cx, |view, cx| {
                    let count = files.len();
                    for p in files {
                        let s = p.to_string_lossy().into_owned();
                        if !view.playlist.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
                            view.playlist.push(s);
                        }
                    }
                    view.show_osd(format!("已添加 {count} 个文件到播放队列"), cx);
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
                self.open_media_path(url, true, cx);
                self.show_osd("正在直连播放剪贴板链接…", cx);
                return;
            }
        }
        self.show_osd("请先复制 http(s):// 或 \\\\NAS 视频路径，再按 Ctrl+V", cx);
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
                self.show_osd(format!("已加载外挂字幕：{name}"), cx);
            } else {
                self.open_media_path(&s, true, cx);
                break;
            }
        }
    }

    fn seek_ratio_from_window_x(&self, win_w: f32, mouse_x: f32) -> f32 {
        let inset = if self.is_pip {
            12.0 + 16.0
        } else {
            36.0 + 18.0
        };
        let track_w = (win_w - inset * 2.0).max(1.0);
        ((mouse_x - inset) / track_w).clamp(0.0, 1.0)
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;
        let alt = ev.keystroke.modifiers.alt;
        let shift = ev.keystroke.modifiers.shift;

        match key {
            "q" if ctrl => self.exit_app(window, cx),
            "f4" if alt => self.exit_app(window, cx),
            "v" if ctrl => self.open_clipboard_url(cx),
            "," if ctrl => self.toggle_popover(ActivePopover::Settings, cx),
            "o" => Self::open_file_dialog(cx),
            "i" => {
                self.show_stats = !self.show_stats;
                if self.show_stats {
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
            "l" => {
                if self.snapshot.has_media {
                    self.toggle_drawer(cx);
                }
            }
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
                } else if self.drawer_open {
                    self.drawer_open = false;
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
                            "画质：影院 HQ (Lanczos + 去色带)"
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
                            "高刷锁帧：Display-Resample"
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

    // =========================================================================
    // Welcome Screen — FluentMPV Welcome B Luxury Darkroom Layout (0-blocking)
    // =========================================================================
    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = self.accent();
        let accent_ink = self.accent_ink();
        let err = self.init_error.clone();
        let hero_entry = self.history.first().cloned();
        let recent_cards: Vec<WatchHistoryEntry> =
            self.history.iter().skip(1).take(3).cloned().collect();

        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .bg(linear_gradient(
                145.0,
                linear_color_stop(rgb(0x131926), 0.0),
                linear_color_stop(rgb(CANVAS_VOID), 0.65),
            ))
            .pt(px(58.0))
            .pb(px(26.0))
            .px(px(36.0))
            // Upper Hero Section
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .pb(px(24.0))
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                img(ImageSource::Image(self.mark_amber.clone()))
                                    .w(px(34.0))
                                    .h(px(34.0)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(accent))
                                    .child(if hero_entry.is_some() {
                                        "继续观看 · CONTINUE WATCHING"
                                    } else {
                                        "ZERO-WAKEUP NATIVE CINEMA · RUST · GPUI · LIBMPV"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .max_w(px(760.0))
                            .text_size(px(36.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .truncate()
                            .child(SharedString::from(hero_entry.as_ref().map_or_else(
                                || "Saker".to_string(),
                                WatchHistoryEntry::clean_display_title,
                            ))),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(SharedString::from(hero_entry.as_ref().map_or_else(
                                || {
                                    "拖入任意 4K HDR / MKV / MP4 视频或外挂字幕即可零拷贝秒播 · 100% 无广告零遥测"
                                        .to_string()
                                },
                                |entry| {
                                    let ext = entry.ext_badge();
                                    if entry.duration_secs > 1.0 && entry.position_secs >= 3.0 {
                                        let rem = (entry.duration_secs - entry.position_secs).max(0.0);
                                        format!("剩余 {}  ·  {}  ·  vo=gpu-next 零拷贝就绪", format_time(rem), ext)
                                    } else if entry.duration_secs > 1.0 {
                                        format!("总时长 {}  ·  {}", format_time(entry.duration_secs), ext)
                                    } else {
                                        format!("最近播放  ·  {ext}")
                                    }
                                },
                            ))),
                    )
                    .when_some(
                        hero_entry
                            .as_ref()
                            .filter(|e| e.progress_ratio() > 0.005)
                            .map(WatchHistoryEntry::progress_ratio),
                        |el, pct| {
                            el.child(
                                div()
                                    .w(px(300.0))
                                    .h(px(4.0))
                                    .rounded(px(2.0))
                                    .bg(rgba(0xFFFFFF24))
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(pct))
                                            .rounded(px(2.0))
                                            .bg(rgb(accent)),
                                    ),
                            )
                        },
                    )
                    .child(
                        div()
                            .mt(px(4.0))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child({
                                let hero_path = hero_entry.as_ref().map(|e| e.path.clone());
                                let label = if hero_path.is_some() {
                                    "▶  继续播放"
                                } else {
                                    "打开本地视频 (O)"
                                };
                                div()
                                    .id("hero-primary-btn")
                                    .cursor_pointer()
                                    .px(px(22.0))
                                    .py(px(10.0))
                                    .rounded(px(10.0))
                                    .bg(rgb(accent))
                                    .hover(|s| s.opacity(0.9))
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(accent_ink))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(ref p) = hero_path {
                                                this.open_media_path(p, true, cx);
                                            } else {
                                                Self::open_file_dialog(cx);
                                            }
                                        }),
                                    )
                                    .child(label)
                            })
                            .when_some(hero_entry.as_ref().map(|e| e.path.clone()), |el, p| {
                                el.child(
                                    div()
                                        .id("hero-restart-btn")
                                        .cursor_pointer()
                                        .px(px(16.0))
                                        .py(px(10.0))
                                        .rounded(px(10.0))
                                        .bg(rgba(0xFFFFFF18))
                                        .hover(|s| s.bg(rgba(0xFFFFFF26)))
                                        .border_1()
                                        .border_color(rgba(GLASS_BORDER))
                                        .text_sm()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.open_media_path(&p, false, cx);
                                            }),
                                        )
                                        .child("↺  从头播放"),
                                )
                                .child(
                                    div()
                                        .id("hero-open-btn")
                                        .cursor_pointer()
                                        .px(px(16.0))
                                        .py(px(10.0))
                                        .rounded(px(10.0))
                                        .bg(rgba(0xFFFFFF14))
                                        .hover(|s| s.bg(rgba(0xFFFFFF22)))
                                        .border_1()
                                        .border_color(rgba(GLASS_BORDER))
                                        .text_sm()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|_this, _, _, cx| {
                                                Self::open_file_dialog(cx);
                                            }),
                                        )
                                        .child("打开文件"),
                                )
                            })
                            .child(
                                div()
                                    .id("hero-url-btn")
                                    .cursor_pointer()
                                    .px(px(16.0))
                                    .py(px(10.0))
                                    .rounded(px(10.0))
                                    .bg(rgba(0xFFFFFF12))
                                    .hover(|s| s.bg(rgba(0xFFFFFF20)))
                                    .border_1()
                                    .border_color(rgba(GLASS_BORDER))
                                    .text_sm()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.open_clipboard_url(cx);
                                        }),
                                    )
                                    .child("剪贴板直链 (Ctrl+V)"),
                            ),
                    )
                    .when_some(err, |el, msg| {
                        el.child(
                            div()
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
                    }),
            )
            // Lower Frosted Glass Shelf (FluentMPV Welcome B — Recent Cards + Quick Actions)
            .child(
                div()
                    .w_full()
                    .p(px(20.0))
                    .rounded(px(16.0))
                    .bg(rgba(0x101520CC))
                    .border_1()
                    .border_color(rgba(GLASS_BORDER))
                    .flex()
                    .gap(px(24.0))
                    // Left: Recent Playback Cards
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("最近播放"),
                                    )
                                    .when(!self.history.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .id("clear-history-btn")
                                                .cursor_pointer()
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded(px(6.0))
                                                .hover(|s| s.bg(rgba(0xFFFFFF14)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.history.clear();
                                                        save_history(&this.history);
                                                        this.show_osd("已清除观看记录", cx);
                                                    }),
                                                )
                                                .child("清除记录"),
                                        )
                                    }),
                            )
                            .when(recent_cards.is_empty(), |el| {
                                el.child(
                                    div()
                                        .h(px(126.0))
                                        .rounded(px(12.0))
                                        .bg(rgba(0xFFFFFF08))
                                        .border_1()
                                        .border_color(rgba(0xFFFFFF16))
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child("将本地视频、4K REMUX 或字幕文件直接拖入窗口即可播放"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("Space 暂停 · I 实时遥测 · L 章节队列 · P 画中画 · Q 画质模式"),
                                        ),
                                )
                            })
                            .when(!recent_cards.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .gap(px(14.0))
                                        .children(recent_cards.into_iter().enumerate().map(
                                            |(i, item)| {
                                                let path_clone = item.path.clone();
                                                let title = item.clean_display_title();
                                                let ext = item.ext_badge();
                                                let ratio = item.progress_ratio();
                                                let meta = if item.duration_secs > 1.0
                                                    && item.position_secs >= 3.0
                                                {
                                                    let rem =
                                                        (item.duration_secs - item.position_secs).max(0.0);
                                                    format!("剩余 {}", format_time(rem))
                                                } else if item.duration_secs > 1.0 {
                                                    format!("时长 {}", format_time(item.duration_secs))
                                                } else {
                                                    "最近播放".into()
                                                };
                                                div()
                                                    .id(("recent-card", i))
                                                    .flex_1()
                                                    .cursor_pointer()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(7.0))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.open_media_path(&path_clone, true, cx);
                                                        }),
                                                    )
                                                    .child(
                                                        div()
                                                            .relative()
                                                            .w_full()
                                                            .h(px(108.0))
                                                            .rounded(px(10.0))
                                                            .bg(linear_gradient(
                                                                135.0,
                                                                linear_color_stop(rgb(0x1C2333), 0.0),
                                                                linear_color_stop(rgb(0x10141E), 1.0),
                                                            ))
                                                            .border_1()
                                                            .border_color(rgba(GLASS_BORDER))
                                                            .hover(|s| s.border_color(rgb(accent)))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                div()
                                                                    .text_size(px(22.0))
                                                                    .text_color(rgba(0xFFFFFF38))
                                                                    .child("▶"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .absolute()
                                                                    .top(px(7.0))
                                                                    .right(px(7.0))
                                                                    .px(px(6.0))
                                                                    .py(px(2.0))
                                                                    .rounded(px(4.0))
                                                                    .bg(rgba(0x00000099))
                                                                    .text_xs()
                                                                    .text_color(rgb(TEXT_PRIMARY))
                                                                    .child(SharedString::from(ext)),
                                                            )
                                                            .when(ratio > 0.005, |card| {
                                                                card.child(
                                                                    div()
                                                                        .absolute()
                                                                        .bottom_0()
                                                                        .left_0()
                                                                        .right_0()
                                                                        .h(px(3.0))
                                                                        .bg(rgba(0xFFFFFF22))
                                                                        .child(
                                                                            div()
                                                                                .h_full()
                                                                                .w(gpui::relative(ratio))
                                                                                .bg(rgb(accent)),
                                                                        ),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .truncate()
                                                            .child(SharedString::from(title)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(SharedString::from(meta)),
                                                    )
                                            },
                                        )),
                                )
                            }),
                    )
                    // Right: Quick Sources & Performance Shortcuts
                    .child(
                        div()
                            .w(px(240.0))
                            .flex_shrink_0()
                            .pl(px(20.0))
                            .border_l_1()
                            .border_color(rgba(0xFFFFFF16))
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .mb(px(4.0))
                                    .child("快速入口"),
                            )
                            .child(self.quick_action_row(
                                "qa-local",
                                "本地视频",
                                "浏览电脑中的 4K / MKV / MP4",
                                cx.listener(|_this, _, _, cx| Self::open_file_dialog(cx)),
                            ))
                            .child(self.quick_action_row(
                                "qa-url",
                                "网络直链 / SMB 文件",
                                "粘贴剪贴板 http(s) 或 \\\\NAS 路径",
                                cx.listener(|this, _, _, cx| this.open_clipboard_url(cx)),
                            ))
                            .child(self.quick_action_row(
                                "qa-settings",
                                "偏好与强调色",
                                "琥珀 · 翡翠 · 冰青 / 画质 / WASAPI",
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_popover(ActivePopover::Settings, cx);
                                }),
                            )),
                    ),
            )
    }

    fn quick_action_row(
        &self,
        id: &'static str,
        title: &'static str,
        subtitle: &'static str,
        on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let _ = self;
        div()
            .id(id)
            .cursor_pointer()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(8.0))
            .hover(|s| s.bg(rgba(0xFFFFFF14)))
            .flex()
            .flex_col()
            .gap(px(1.0))
            .on_mouse_down(MouseButton::Left, on_click)
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(title),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .truncate()
                    .child(subtitle),
            )
    }

    // =========================================================================
    // Draggable YouTube-Style Stats for Nerds with Live Bar/Area Graphs
    // =========================================================================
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
        let sync_str = format!("丢帧 {} · 音画同步 {:+.3}s", s.dropped_frames, s.av_sync);

        let stat_row = |label: &'static str, value: String, highlight: bool| {
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .text_xs()
                .child(
                    div()
                        .w(px(86.0))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgba(0xFFFFFFC2))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(if highlight {
                            rgb(accent)
                        } else {
                            rgb(TEXT_PRIMARY)
                        })
                        .child(SharedString::from(value)),
                )
        };

        let graph_row = |label: &'static str, samples: &VecDeque<f64>, text: String| {
            let max_val = samples.iter().copied().fold(1.0_f64, f64::max);
            let mut bars: Vec<f32> = Vec::with_capacity(GRAPH_SAMPLES);
            let pad = GRAPH_SAMPLES.saturating_sub(samples.len());
            bars.resize(pad, 0.0);
            for &v in samples {
                bars.push(((v / max_val).clamp(0.0, 1.0)) as f32);
            }
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .text_xs()
                .child(
                    div()
                        .w(px(86.0))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgba(0xFFFFFFC2))
                        .child(label),
                )
                .child(
                    div()
                        .w(px(172.0))
                        .h(px(14.0))
                        .px(px(2.0))
                        .rounded(px(3.0))
                        .bg(rgba(0x00000055))
                        .flex()
                        .items_end()
                        .gap(px(1.5))
                        .children(bars.into_iter().map(|h| {
                            let bh = if h <= 0.01 { 1.0 } else { (h * 12.0).max(2.0) };
                            div().w(px(3.0)).h(px(bh)).rounded(px(1.0)).bg(rgb(accent))
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(SharedString::from(text)),
                )
        };

        let buf_ratio = (s.cache_ahead_secs / 30.0).clamp(0.0, 1.0) as f32;

        div()
            .id("stats-overlay")
            .absolute()
            .left(px(self.stats_pos.0))
            .top(px(self.stats_pos.1))
            .w(px(476.0))
            .px(px(16.0))
            .py(px(12.0))
            .rounded(px(12.0))
            .bg(rgba(STATS_BG))
            .border_1()
            .border_color(rgba(GLASS_BORDER))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.is_dragging_stats = true;
                    this.stats_drag_anchor = (
                        f32::from(ev.position.x) - this.stats_pos.0,
                        f32::from(ev.position.y) - this.stats_pos.1,
                    );
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(3.0))
                    .cursor_grab()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child("播放信息 · Saker Optical Telemetry（按住拖动）"),
                    )
                    .child(
                        div()
                            .id("close-stats-btn")
                            .cursor_pointer()
                            .w(px(24.0))
                            .h(px(24.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.0))
                            .hover(|st| st.bg(rgba(0xFFFFFF22)))
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.is_dragging_stats = false;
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
            .child(graph_row(
                "实时码率",
                &self.bitrate_history,
                if s.video_bitrate_kbps > 0.0 {
                    format!("{:.0} Kbps", s.video_bitrate_kbps)
                } else {
                    "—".into()
                },
            ))
            .child(graph_row(
                "读取活动",
                &self.read_history,
                format!("{:.0} KB/s", s.read_speed_kbs),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .text_xs()
                    .child(
                        div()
                            .w(px(86.0))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgba(0xFFFFFFC2))
                            .child("缓冲健康"),
                    )
                    .child(
                        div()
                            .w(px(172.0))
                            .h(px(10.0))
                            .rounded(px(3.0))
                            .bg(rgba(0x00000055))
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(buf_ratio))
                                    .rounded(px(3.0))
                                    .bg(rgb(accent)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(SharedString::from(format!("{:.2} s", s.cache_ahead_secs))),
                    ),
            )
            .child(stat_row("帧同步", sync_str, false))
    }

    // =========================================================================
    // Right Slide-Over Glass Drawer (Chapters + Playlist Queue)
    // =========================================================================
    fn render_right_drawer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = self.accent();
        let accent_ink = self.accent_ink();
        let tab = self.drawer_tab;
        let cur_ch = self.snapshot.current_chapter;

        div()
            .id("right-drawer")
            .absolute()
            .top(px(52.0))
            .bottom(px(104.0))
            .right(px(16.0))
            .w(px(304.0))
            .p(px(16.0))
            .rounded(px(14.0))
            .bg(rgba(DRAWER_BG))
            .border_1()
            .border_color(rgba(GLASS_BORDER))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // Header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("章节与队列"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("点击章节或剧集无缝跳转"),
                            ),
                    )
                    .child(
                        div()
                            .id("close-drawer-btn")
                            .cursor_pointer()
                            .w(px(28.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.0))
                            .hover(|st| st.bg(rgba(0xFFFFFF18)))
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_open = false;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child("✕"),
                    ),
            )
            // Segmented Tabs
            .child(
                div()
                    .p(px(3.0))
                    .rounded(px(9.0))
                    .bg(rgba(0xFFFFFF0E))
                    .flex()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("tab-chapters")
                            .flex_1()
                            .cursor_pointer()
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .bg(rgba(if tab == DrawerTab::Chapters {
                                0xFFFFFF20
                            } else {
                                0x00000000
                            }))
                            .flex()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if tab == DrawerTab::Chapters {
                                rgb(accent)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_tab = DrawerTab::Chapters;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(SharedString::from(format!(
                                "章节 ({})",
                                self.chapters.len()
                            ))),
                    )
                    .child(
                        div()
                            .id("tab-queue")
                            .flex_1()
                            .cursor_pointer()
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .bg(rgba(if tab == DrawerTab::Queue {
                                0xFFFFFF20
                            } else {
                                0x00000000
                            }))
                            .flex()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if tab == DrawerTab::Queue {
                                rgb(accent)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_tab = DrawerTab::Queue;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(SharedString::from(format!(
                                "播放队列 ({})",
                                self.playlist.len()
                            ))),
                    ),
            )
            // Tab Body
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .when(tab == DrawerTab::Chapters, |el| {
                        let chs = self.chapters.clone();
                        el.when(chs.is_empty(), |inner| {
                            inner.child(
                                div()
                                    .py(px(24.0))
                                    .flex()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("当前影片未嵌入章节标记"),
                            )
                        })
                        .children(chs.into_iter().take(16).map(|ch| {
                            let target_t = ch.time_secs;
                            let active = cur_ch >= 0 && cur_ch as usize == ch.index;
                            let badge_color = CHAPTER_BADGE_COLORS
                                .get(ch.index % CHAPTER_BADGE_COLORS.len())
                                .copied()
                                .unwrap_or(accent);
                            div()
                                .id(("drawer-ch", ch.index))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(rgba(if active { 0xFFFFFF1C } else { 0xFFFFFF08 }))
                                .hover(|st| st.bg(rgba(0xFFFFFF1A)))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(eng) = this.engine.as_ref() {
                                            eng.seek_fast(target_t);
                                        }
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(
                                    div()
                                        .w(px(34.0))
                                        .h(px(24.0))
                                        .rounded(px(6.0))
                                        .bg(rgb(badge_color))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(0xFFFFFF))
                                        .child(SharedString::from(format!("{:02}", ch.index + 1))),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(if active {
                                                    gpui::FontWeight::BOLD
                                                } else {
                                                    gpui::FontWeight::MEDIUM
                                                })
                                                .text_color(if active {
                                                    rgb(accent)
                                                } else {
                                                    rgb(TEXT_PRIMARY)
                                                })
                                                .truncate()
                                                .child(SharedString::from(ch.title)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(SharedString::from(format_time(target_t))),
                                        ),
                                )
                        }))
                    })
                    .when(tab == DrawerTab::Queue, |el| {
                        let list = self.playlist.clone();
                        let cur_idx = self.playlist_index;
                        el.children(list.into_iter().enumerate().take(16).map(|(i, p)| {
                            let active = i == cur_idx;
                            let name = Path::new(&p)
                                .file_name()
                                .map_or_else(|| p.clone(), |n| n.to_string_lossy().into_owned());
                            div()
                                .id(("drawer-q", i))
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(rgba(if active { 0xFFFFFF1C } else { 0xFFFFFF08 }))
                                .hover(|st| st.bg(rgba(0xFFFFFF1A)))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.play_playlist_index(i, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(
                                    div().w(px(3.0)).h(px(16.0)).rounded(px(2.0)).bg(if active {
                                        rgb(accent)
                                    } else {
                                        rgb(0x2A3040)
                                    }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(if active {
                                            gpui::FontWeight::BOLD
                                        } else {
                                            gpui::FontWeight::NORMAL
                                        })
                                        .text_color(if active {
                                            rgb(accent)
                                        } else {
                                            rgb(TEXT_PRIMARY)
                                        })
                                        .child(SharedString::from(name)),
                                )
                        }))
                    }),
            )
            // Drawer Footer Actions (Queue Management)
            .when(tab == DrawerTab::Queue, |el| {
                el.child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("queue-add-btn")
                                .flex_1()
                                .cursor_pointer()
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(rgb(accent))
                                .flex()
                                .justify_center()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(accent_ink))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|_this, _, _, cx| {
                                        Self::add_files_to_queue_dialog(cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child("+ 添加视频"),
                        )
                        .child(
                            div()
                                .id("queue-clear-btn")
                                .cursor_pointer()
                                .px(px(14.0))
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(rgba(0xFFFFFF14))
                                .hover(|st| st.bg(rgba(0xFFFFFF22)))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(cur) =
                                            this.playlist.get(this.playlist_index).cloned()
                                        {
                                            this.playlist = vec![cur];
                                            this.playlist_index = 0;
                                        } else {
                                            this.playlist.clear();
                                        }
                                        this.show_osd("已清空其余队列", cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child("清空"),
                        ),
                )
            })
    }

    // =========================================================================
    // Popovers: Tracks, Speed & Centered Luxury Settings Modal (with About)
    // =========================================================================
    fn render_active_popover(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let accent = self.accent();
        let accent_ink = self.accent_ink();
        match self.active_popover {
            ActivePopover::None => None,
            ActivePopover::Speed => {
                let speeds = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
                let cur = self.snapshot.speed;
                Some(
                    div()
                        .id("speed-popover")
                        .absolute()
                        .bottom(px(108.0))
                        .right(px(164.0))
                        .w(px(136.0))
                        .p(px(10.0))
                        .rounded(px(12.0))
                        .bg(rgba(DRAWER_BG))
                        .border_1()
                        .border_color(rgba(GLASS_BORDER))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .px(px(6.0))
                                .pb(px(4.0))
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(TEXT_MUTED))
                                .child("播放倍速"),
                        )
                        .children(speeds.into_iter().enumerate().map(|(i, sp)| {
                            let active = (cur - sp).abs() < 0.05;
                            div()
                                .id(("sp-opt", i))
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .bg(rgba(if active { 0xFFFFFF1C } else { 0x00000000 }))
                                .hover(|st| st.bg(rgba(0xFFFFFF1A)))
                                .flex()
                                .justify_between()
                                .text_xs()
                                .font_weight(if active {
                                    gpui::FontWeight::BOLD
                                } else {
                                    gpui::FontWeight::NORMAL
                                })
                                .text_color(if active {
                                    rgb(accent)
                                } else {
                                    rgb(TEXT_PRIMARY)
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(eng) = this.engine.as_ref() {
                                            eng.set_speed(sp);
                                        }
                                        this.active_popover = ActivePopover::None;
                                        this.show_osd(format!("倍速 {sp:.2}×"), cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(SharedString::from(format!("{sp:.2}×")))
                                .when(active, |r| r.child("✓"))
                        })),
                )
            }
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
                        .right(px(52.0))
                        .w(px(320.0))
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(rgba(DRAWER_BG))
                        .border_1()
                        .border_color(rgba(GLASS_BORDER))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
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
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .bg(rgba(if sel { 0xFFFFFF18 } else { 0x00000000 }))
                                .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                                .flex()
                                .justify_between()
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
                                .child(div().flex_1().truncate().child(SharedString::from(t.label)))
                                .when(sel, |r| r.child("✓"))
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
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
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
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .bg(rgba(if sel { 0xFFFFFF18 } else { 0x00000000 }))
                                .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                                .flex()
                                .justify_between()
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
                                .child(div().flex_1().truncate().child(SharedString::from(t.label)))
                                .when(sel, |r| r.child("✓"))
                        })),
                )
            }
            ActivePopover::Settings => {
                let themes = [
                    AccentTheme::CinemaAmber,
                    AccentTheme::KineticEmerald,
                    AccentTheme::GlacierCyan,
                ];
                let cfg = &self.config;
                Some(
                    // Centered Modal Backdrop + FluentMPV-grade Dark Frosted Settings Dialog
                    div()
                        .id("settings-modal-backdrop")
                        .absolute()
                        .inset_0()
                        .bg(rgba(0x04060AAA))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.active_popover = ActivePopover::None;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .id("settings-modal-card")
                                .w(px(472.0))
                                .p(px(24.0))
                                .rounded(px(16.0))
                                .bg(rgba(DRAWER_BG))
                                .border_1()
                                .border_color(rgba(GLASS_BORDER_STRONG))
                                .flex()
                                .flex_col()
                                .gap(px(16.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                // Title Header
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child("Saker 设置"),
                                        )
                                        .child(
                                            div()
                                                .id("close-settings-btn")
                                                .cursor_pointer()
                                                .w(px(30.0))
                                                .h(px(30.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(7.0))
                                                .hover(|st| st.bg(rgba(0xFFFFFF1A)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.active_popover = ActivePopover::None;
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    }),
                                                )
                                                .child("✕"),
                                        ),
                                )
                                // Accent Swatches
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("强调色 · OFFICIAL ACCENT"),
                                        )
                                        .child(div().flex().gap(px(10.0)).children(
                                            themes.into_iter().enumerate().map(|(i, th)| {
                                                let active = cfg.accent == th;
                                                div()
                                                    .id(("accent-swatch", i))
                                                    .flex_1()
                                                    .cursor_pointer()
                                                    .px(px(12.0))
                                                    .py(px(8.0))
                                                    .rounded(px(10.0))
                                                    .bg(if active {
                                                        rgb(th.hex())
                                                    } else {
                                                        rgb(SURFACE_SLATE)
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgb(th.hex())
                                                    } else {
                                                        rgba(GLASS_BORDER)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .gap(px(7.0))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.config.accent = th;
                                                            save_config(&this.config);
                                                            this.show_osd(
                                                                format!("强调色：{}", th.label()),
                                                                cx,
                                                            );
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(10.0))
                                                            .h(px(10.0))
                                                            .rounded(px(5.0))
                                                            .bg(if active {
                                                                rgb(th.ink())
                                                            } else {
                                                                rgb(th.hex())
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(if active {
                                                                rgb(th.ink())
                                                            } else {
                                                                rgb(TEXT_PRIMARY)
                                                            })
                                                            .child(th.label()),
                                                    )
                                            }),
                                        )),
                                )
                                // Crisp Toggle Switches
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("性能与播放体验"),
                                        )
                                        .child(self.setting_toggle_row(
                                            "sw-hq",
                                            "影院 HQ 画质 (Lanczos + 去色带)",
                                            "关闭时保持极速零拷贝最低功耗 (Q)",
                                            cfg.hq_mode,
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
                                        ))
                                        .child(self.setting_toggle_row(
                                            "sw-dr",
                                            "高刷屏无抖动锁帧 (Display-Resample)",
                                            "对齐 120Hz/144Hz VSync 消除 24p 抖动 (R)",
                                            cfg.display_resample,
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
                                        ))
                                        .child(self.setting_toggle_row(
                                            "sw-wasapi",
                                            "WASAPI 独占音频直通",
                                            "绕过系统混音器输出无损原声 (E)",
                                            cfg.audio_exclusive,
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
                                        ))
                                        .child(self.setting_toggle_row(
                                            "sw-resume",
                                            "自动记忆并恢复上次观看进度",
                                            "下次打开影片自动续播至离开位置",
                                            cfg.auto_resume,
                                            cx.listener(|this, _, _, cx| {
                                                this.config.auto_resume = !this.config.auto_resume;
                                                save_config(&this.config);
                                                cx.notify();
                                                cx.stop_propagation();
                                            }),
                                        ))
                                        .child(self.setting_toggle_row(
                                            "sw-folder",
                                            "同目录剧集自动加入播放队列",
                                            "打开本地视频时自动扫描同文件夹其余影片",
                                            cfg.auto_folder_playlist,
                                            cx.listener(|this, _, _, cx| {
                                                this.config.auto_folder_playlist =
                                                    !this.config.auto_folder_playlist;
                                                save_config(&this.config);
                                                cx.notify();
                                                cx.stop_propagation();
                                            }),
                                        )),
                                )
                                // Integrated About Saker Card (No titlebar icon needed!)
                                .child(
                                    div()
                                        .p(px(12.0))
                                        .rounded(px(10.0))
                                        .bg(rgb(SURFACE_SLATE))
                                        .border_1()
                                        .border_color(rgba(0xFFFFFF14))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(10.0))
                                                .child(
                                                    img(ImageSource::Image(self.mark_amber.clone()))
                                                        .w(px(32.0))
                                                        .h(px(32.0)),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(1.0))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(gpui::FontWeight::BOLD)
                                                                .text_color(rgb(TEXT_PRIMARY))
                                                                .child("Saker v0.2.0 · Zero-Copy Cinema"),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .child("Rust · GPUI · libmpv · GPL-3.0 · 零广告"),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("default-app-btn")
                                                .cursor_pointer()
                                                .px(px(12.0))
                                                .py(px(6.0))
                                                .rounded(px(8.0))
                                                .bg(rgb(accent))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rgb(accent_ink))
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
                                                .child("设为默认播放器"),
                                        ),
                                ),
                        ),
                )
            }
        }
    }

    fn setting_toggle_row(
        &self,
        id: &'static str,
        title: &'static str,
        subtitle: &'static str,
        is_on: bool,
        on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let accent = self.accent();
        div()
            .id(id)
            .cursor_pointer()
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(10.0))
            .bg(rgb(SURFACE_SLATE))
            .hover(|st| st.bg(rgb(SURFACE_CARD)))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .on_mouse_down(MouseButton::Left, on_click)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(title),
                    )
                    .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(subtitle)),
            )
            // Fluent Pill Toggle Switch
            .child(
                div()
                    .w(px(38.0))
                    .h(px(20.0))
                    .px(px(3.0))
                    .rounded(px(999.0))
                    .bg(if is_on { rgb(accent) } else { rgba(0xFFFFFF24) })
                    .flex()
                    .items_center()
                    .when(is_on, gpui::Styled::justify_end)
                    .child(
                        div()
                            .w(px(14.0))
                            .h(px(14.0))
                            .rounded(px(7.0))
                            .bg(rgb(0xFFFFFF)),
                    ),
            )
    }

    // =========================================================================
    // Top Optical Chrome (Vignette + Pills + 100% Working Win11 Min/Max/Close)
    // =========================================================================
    fn render_top_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snapshot;
        let accent = self.accent();
        let title = if s.title.is_empty() {
            "Saker".to_string()
        } else {
            s.title.clone()
        };
        let chapter_pill = if s.has_media && s.current_chapter >= 0 {
            self.chapters
                .get(s.current_chapter as usize)
                .map(|c| c.title.clone())
                .or_else(|| Some(format!("Chapter {}", s.current_chapter + 1)))
        } else {
            None
        };
        let spec_badge = if s.video_width > 0 {
            let mut b = if s.video_height >= 2000 {
                "4K".to_string()
            } else {
                format!("{}p", s.video_height)
            };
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
            .h(px(if s.has_media { 92.0 } else { 44.0 }))
            .when(s.has_media, |el| {
                el.bg(linear_gradient(
                    180.0,
                    linear_color_stop(rgba(0x05070CC4), 0.0),
                    linear_color_stop(rgba(0x05070C00), 1.0),
                ))
            })
            .child(
                div()
                    .h(px(44.0))
                    .pl(px(14.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    // Left: Drag Region (never blocked by click-to-pause!)
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .window_control_area(WindowControlArea::Drag)
                            .when(s.has_media, |el| {
                                el.child(
                                    div()
                                        .id("back-welcome-btn")
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(3.0))
                                        .rounded(px(6.0))
                                        .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.return_to_welcome(cx);
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child("←"),
                                )
                            })
                            .child(
                                img(ImageSource::Image(self.mark_mono_32.clone()))
                                    .w(px(16.0))
                                    .h(px(16.0)),
                            )
                            .child(
                                div()
                                    .max_w(px(420.0))
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .truncate()
                                    .child(SharedString::from(title)),
                            )
                            .when_some(chapter_pill, |el, ch| {
                                el.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded(px(999.0))
                                        .bg(rgba(0xFFFFFF1A))
                                        .border_1()
                                        .border_color(rgba(0xFFFFFF1A))
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .max_w(px(180.0))
                                        .truncate()
                                        .child(SharedString::from(ch)),
                                )
                            })
                            .when_some(spec_badge, |el, b| {
                                el.child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(6.0))
                                        .bg(rgba(0xFFFFFF16))
                                        .border_1()
                                        .border_color(rgba(0xFFFFFF18))
                                        .text_xs()
                                        .text_color(rgb(accent))
                                        .child(SharedString::from(b)),
                                )
                            }),
                    )
                    // Right: Utility Pills + Explicit Win11 Min/Max/Close (100% reliable in all modes!)
                    .child(
                        div()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .when(self.is_pip, |el| {
                                el.child(
                                    div()
                                        .id("exit-pip-top-btn")
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(7.0))
                                        .bg(rgb(accent))
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(self.accent_ink()))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.toggle_pip(cx);
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child("↩ 返回主窗口"),
                                )
                            })
                            .when(s.has_media && !self.is_pip, |el| {
                                el.child(
                                    div()
                                        .id("top-drawer-btn")
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(if self.drawer_open {
                                            0xFFFFFF24
                                        } else {
                                            0xFFFFFF14
                                        }))
                                        .border_1()
                                        .border_color(rgba(GLASS_BORDER))
                                        .hover(|st| st.bg(rgba(0xFFFFFF28)))
                                        .text_xs()
                                        .text_color(if self.drawer_open {
                                            rgb(accent)
                                        } else {
                                            rgb(TEXT_PRIMARY)
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.toggle_drawer(cx);
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child("☰ 章节"),
                                )
                                .child(
                                    div()
                                        .id("stats-pill-btn")
                                        .cursor_pointer()
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(if self.show_stats {
                                            0xFFFFFF24
                                        } else {
                                            0xFFFFFF14
                                        }))
                                        .border_1()
                                        .border_color(rgba(GLASS_BORDER))
                                        .hover(|st| st.bg(rgba(0xFFFFFF28)))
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
                                                        this.snapshot =
                                                            eng.refresh_detailed_stats();
                                                    }
                                                    let _ = this
                                                        .wake_tx
                                                        .try_send(WakeSignal::StateChanged);
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child("Stats"),
                                )
                            })
                            .child(
                                div()
                                    .id("settings-gear-btn")
                                    .cursor_pointer()
                                    .w(px(34.0))
                                    .h(px(32.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.0))
                                    .hover(|st| st.bg(rgba(0xFFFFFF1A)))
                                    .text_sm()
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
                            // Win11-exact caption buttons with explicit handlers (work in Fullscreen, PiP, Windowed!)
                            .child(
                                div()
                                    .id("win-min-btn")
                                    .cursor_pointer()
                                    .w(px(46.0))
                                    .h(px(36.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                        window.minimize_window();
                                        cx.stop_propagation();
                                    })
                                    .child("—"),
                            )
                            .child(
                                div()
                                    .id("win-max-btn")
                                    .cursor_pointer()
                                    .w(px(46.0))
                                    .h(px(36.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|st| st.bg(rgba(0xFFFFFF1C)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            if window.is_fullscreen() {
                                                window.toggle_fullscreen();
                                            } else {
                                                window.zoom_window();
                                            }
                                            if let Some(h) = this.video_host.as_ref() {
                                                h.sync_now();
                                            }
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(if window.is_maximized() || window.is_fullscreen() {
                                        "❐"
                                    } else {
                                        "□"
                                    }),
                            )
                            .child(
                                div()
                                    .id("win-close-btn")
                                    .cursor_pointer()
                                    .w(px(46.0))
                                    .h(px(36.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|st| st.bg(rgb(0xE81123)))
                                    .text_xs()
                                    .text_color(rgb(0xFFFFFF))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            this.exit_app(window, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("✕"),
                            ),
                    ),
            )
    }

    // =========================================================================
    // Bottom Floating Glass Capsule OSC (FluentMPV signature polish!)
    // =========================================================================
    fn render_bottom_osc(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snapshot;
        let accent = self.accent();
        let duration = s.duration;
        let live_pct = if duration > 0.1 {
            (s.position / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let display_pct = self.seek_drag_ratio.unwrap_or(live_pct);
        let display_secs = if let Some(r) = self.seek_drag_ratio {
            f64::from(r) * duration
        } else {
            s.position
        };
        let time_label = format!("{} / {}", format_time(display_secs), format_time(duration));
        let speed_label = format!("{:.2}×", s.speed);
        let vol_ratio = if s.is_muted {
            0.0_f32
        } else {
            (s.volume / 150.0).clamp(0.0, 1.0) as f32
        };
        let is_fs = window.is_fullscreen();
        let has_queue = self.playlist.len() > 1;
        let has_active_sub = self.tracks.iter().any(|t| t.kind == "sub" && t.selected);
        let hover_ratio = self.seek_hover_ratio;
        let track_thick = self.is_dragging_seek || hover_ratio.is_some();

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
                .py(px(6.0))
                .rounded(px(8.0))
                .hover(|st| st.bg(rgba(0xFFFFFF1E)))
                .text_xs()
                .text_color(rgb(TEXT_PRIMARY))
                .child(text)
        };

        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(136.0))
            .bg(linear_gradient(
                0.0,
                linear_color_stop(rgba(0x05070CC8), 0.0),
                linear_color_stop(rgba(0x05070C00), 1.0),
            ))
            .flex()
            .flex_col()
            .justify_end()
            .pb(px(18.0))
            .px(px(if self.is_pip { 12.0 } else { 36.0 }))
            .child(
                div()
                    .id("bottom-osc-capsule")
                    .relative()
                    .w_full()
                    .px(px(18.0))
                    .py(px(11.0))
                    .rounded(px(16.0))
                    .bg(rgba(GLASS_BG))
                    .border_1()
                    .border_color(rgba(GLASS_BORDER))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Hover Timestamp Preview Pill right above seekbar!
                    .when_some(hover_ratio.filter(|_| duration > 1.0), |el, hr| {
                        let preview_str = format_time(f64::from(hr) * duration);
                        el.child(
                            div()
                                .absolute()
                                .top(px(-30.0))
                                .left(gpui::relative(hr.clamp(0.04, 0.92)))
                                .px(px(9.0))
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .bg(rgba(DRAWER_BG))
                                .border_1()
                                .border_color(rgba(GLASS_BORDER))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(accent))
                                .child(SharedString::from(preview_str)),
                        )
                    })
                    // Interactive Scrubbable Seekbar with Chapter Ticks & Glowing Thumb
                    .child(
                        div()
                            .id("seekbar-hit")
                            .cursor_pointer()
                            .w_full()
                            .h(px(16.0))
                            .flex()
                            .items_center()
                            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                                let win_w = f32::from(window.viewport_size().width);
                                let rel =
                                    this.seek_ratio_from_window_x(win_w, f32::from(ev.position.x));
                                this.seek_hover_ratio = Some(rel);
                                this.wake_chrome(cx);
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    let win_w = f32::from(window.viewport_size().width);
                                    let rel = this
                                        .seek_ratio_from_window_x(win_w, f32::from(ev.position.x));
                                    this.is_dragging_seek = true;
                                    this.seek_drag_ratio = Some(rel);
                                    if duration > 0.1
                                        && let Some(eng) = this.engine.as_ref()
                                    {
                                        eng.seek_fast(f64::from(rel) * duration);
                                    }
                                    this.wake_chrome(cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(if track_thick { 6.0 } else { 4.0 }))
                                    .rounded(px(3.0))
                                    .bg(rgba(0xFFFFFF2A))
                                    // Subtle hover track highlight
                                    .when_some(hover_ratio, |bar, hr| {
                                        bar.child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .w(gpui::relative(hr))
                                                .rounded(px(3.0))
                                                .bg(rgba(0xFFFFFF26)),
                                        )
                                    })
                                    // Active Accent Fill
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(display_pct))
                                            .rounded(px(3.0))
                                            .bg(rgb(accent)),
                                    )
                                    // Chapter Tick Breaks
                                    .children(chapters_for_ticks.into_iter().map(|r| {
                                        div()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .left(gpui::relative(r))
                                            .w(px(2.0))
                                            .bg(rgb(CANVAS_VOID))
                                    }))
                                    // Scrubber Thumb Dot
                                    .when(track_thick, |bar| {
                                        bar.child(
                                            div()
                                                .absolute()
                                                .top(px(-3.0))
                                                .left(gpui::relative(display_pct))
                                                .ml(px(-6.0))
                                                .w(px(12.0))
                                                .h(px(12.0))
                                                .rounded(px(6.0))
                                                .bg(rgb(0xFFFFFF))
                                                .border_2()
                                                .border_color(rgb(accent)),
                                        )
                                    }),
                            ),
                    )
                    // Main Control Bar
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
                                    .when(has_queue && !self.is_pip, |el| {
                                        el.child(osc_btn("prev-ep", "⏮").on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.play_playlist_delta(-1, cx);
                                                cx.stop_propagation();
                                            }),
                                        ))
                                    })
                                    .when(!self.is_pip, |el| {
                                        el.child(osc_btn("seek-back", "↺10").on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(eng) = this.engine.as_ref() {
                                                    eng.seek_relative(-10.0);
                                                    this.show_osd("-10s", cx);
                                                }
                                                cx.stop_propagation();
                                            }),
                                        ))
                                    })
                                    // Signature FluentMPV 38x38 Pure White Circular Play/Pause Button
                                    .child(
                                        div()
                                            .id("play-btn")
                                            .cursor_pointer()
                                            .w(px(36.0))
                                            .h(px(36.0))
                                            .rounded(px(18.0))
                                            .bg(rgb(0xFFFFFF))
                                            .hover(|st| st.bg(rgb(0xE8ECF2)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_sm()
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
                                            .child(if s.is_paused { "▶" } else { "❚❚" }),
                                    )
                                    .when(!self.is_pip, |el| {
                                        el.child(osc_btn("seek-fwd", "↻30").on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(eng) = this.engine.as_ref() {
                                                    eng.seek_relative(30.0);
                                                    this.show_osd("+30s", cx);
                                                }
                                                cx.stop_propagation();
                                            }),
                                        ))
                                    })
                                    .when(has_queue && !self.is_pip, |el| {
                                        el.child(osc_btn("next-ep", "⏭").on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.play_playlist_delta(1, cx);
                                                cx.stop_propagation();
                                            }),
                                        ))
                                    })
                                    // Mute Button + Interactive Volume Slider
                                    .when(!self.is_pip, |el| {
                                        el.child(
                                            div()
                                                .ml(px(4.0))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .id("mute-btn")
                                                        .cursor_pointer()
                                                        .px(px(6.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .hover(|st| st.bg(rgba(0xFFFFFF1A)))
                                                        .text_sm()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                if let Some(eng) =
                                                                    this.engine.as_ref()
                                                                {
                                                                    eng.toggle_mute();
                                                                }
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(if s.is_muted || s.volume < 1.0 {
                                                            "🔇"
                                                        } else {
                                                            "🔊"
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .id("vol-slider")
                                                        .cursor_pointer()
                                                        .w(px(76.0))
                                                        .h(px(16.0))
                                                        .flex()
                                                        .items_center()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(
                                                                |this,
                                                                 ev: &MouseDownEvent,
                                                                 _,
                                                                 cx| {
                                                                    this.is_dragging_volume = true;
                                                                    this.vol_drag_start_x =
                                                                        f32::from(ev.position.x);
                                                                    this.vol_drag_start_val =
                                                                        this.snapshot.volume;
                                                                    this.wake_chrome(cx);
                                                                    cx.stop_propagation();
                                                                },
                                                            ),
                                                        )
                                                        .child(
                                                            div()
                                                                .relative()
                                                                .w_full()
                                                                .h(px(4.0))
                                                                .rounded(px(2.0))
                                                                .bg(rgba(0xFFFFFF2A))
                                                                .child(
                                                                    div()
                                                                        .h_full()
                                                                        .w(gpui::relative(
                                                                            vol_ratio,
                                                                        ))
                                                                        .rounded(px(2.0))
                                                                        .bg(rgb(0xFFFFFF)),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .absolute()
                                                                        .top(px(-3.0))
                                                                        .left(gpui::relative(
                                                                            vol_ratio,
                                                                        ))
                                                                        .ml(px(-5.0))
                                                                        .w(px(10.0))
                                                                        .h(px(10.0))
                                                                        .rounded(px(5.0))
                                                                        .bg(rgb(0xFFFFFF)),
                                                                ),
                                                        ),
                                                ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .ml(px(8.0))
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(SharedString::from(time_label)),
                                    ),
                            )
                            // Right Controls
                            .when(!self.is_pip, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .child(
                                            div()
                                                .id("speed-btn")
                                                .cursor_pointer()
                                                .px(px(9.0))
                                                .py(px(5.0))
                                                .rounded(px(8.0))
                                                .bg(rgba(
                                                    if self.active_popover == ActivePopover::Speed {
                                                        0xFFFFFF20
                                                    } else {
                                                        0x00000000
                                                    },
                                                ))
                                                .hover(|st| st.bg(rgba(0xFFFFFF1E)))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(if (s.speed - 1.0).abs() > 0.05 {
                                                    rgb(accent)
                                                } else {
                                                    rgb(TEXT_PRIMARY)
                                                })
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.toggle_popover(
                                                            ActivePopover::Speed,
                                                            cx,
                                                        );
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .child(SharedString::from(speed_label)),
                                        )
                                        .child(
                                            div()
                                                .id("tracks-btn")
                                                .relative()
                                                .cursor_pointer()
                                                .px(px(9.0))
                                                .py(px(5.0))
                                                .rounded(px(8.0))
                                                .bg(rgba(
                                                    if self.active_popover == ActivePopover::Tracks
                                                    {
                                                        0xFFFFFF20
                                                    } else {
                                                        0x00000000
                                                    },
                                                ))
                                                .hover(|st| st.bg(rgba(0xFFFFFF1E)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.toggle_popover(
                                                            ActivePopover::Tracks,
                                                            cx,
                                                        );
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .child("字幕/音轨")
                                                .when(has_active_sub, |btn| {
                                                    btn.child(
                                                        div()
                                                            .absolute()
                                                            .bottom(px(3.0))
                                                            .right(px(3.0))
                                                            .w(px(5.0))
                                                            .h(px(5.0))
                                                            .rounded(px(3.0))
                                                            .bg(rgb(accent)),
                                                    )
                                                }),
                                        )
                                        .child(osc_btn("pip-btn", "画中画").on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.toggle_pip(cx);
                                                cx.stop_propagation();
                                            }),
                                        ))
                                        .child(
                                            osc_btn(
                                                "fs-btn",
                                                if is_fs { "退出全屏" } else { "全屏" },
                                            )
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
        let show_chrome = self.show_chrome
            || !has_media
            || self.snapshot.is_paused
            || self.drawer_open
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
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if this.is_dragging_seek {
                    let win_w = f32::from(window.viewport_size().width);
                    let rel = this.seek_ratio_from_window_x(win_w, f32::from(ev.position.x));
                    this.seek_drag_ratio = Some(rel);
                    this.seek_hover_ratio = Some(rel);
                    if this.snapshot.duration > 0.1
                        && let Some(eng) = this.engine.as_ref()
                    {
                        eng.seek_fast(f64::from(rel) * this.snapshot.duration);
                    }
                    cx.notify();
                    return;
                }
                if this.is_dragging_volume {
                    let dx = f32::from(ev.position.x) - this.vol_drag_start_x;
                    let next = (this.vol_drag_start_val + f64::from(dx) * 1.8).clamp(0.0, 150.0);
                    if let Some(eng) = this.engine.as_ref() {
                        eng.set_volume(next);
                    }
                    this.snapshot.volume = next;
                    this.show_osd(format!("音量 {next:.0}%"), cx);
                    return;
                }
                if this.is_dragging_stats {
                    let win_size = window.viewport_size();
                    let max_x = (f32::from(win_size.width) - 480.0).max(0.0);
                    let max_y = (f32::from(win_size.height) - 240.0).max(46.0);
                    this.stats_pos = (
                        (f32::from(ev.position.x) - this.stats_drag_anchor.0).clamp(8.0, max_x),
                        (f32::from(ev.position.y) - this.stats_drag_anchor.1).clamp(46.0, max_y),
                    );
                    cx.notify();
                    return;
                }
                if this.seek_hover_ratio.is_some()
                    && f32::from(ev.position.y) < f32::from(window.viewport_size().height) - 110.0
                {
                    this.seek_hover_ratio = None;
                    cx.notify();
                }
                this.wake_chrome(cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.is_dragging_seek {
                        this.is_dragging_seek = false;
                        if let Some(rel) = this.seek_drag_ratio.take()
                            && this.snapshot.duration > 0.1
                            && let Some(eng) = this.engine.as_ref()
                        {
                            eng.seek_exact(f64::from(rel) * this.snapshot.duration);
                        }
                        cx.notify();
                    }
                    this.is_dragging_stats = false;
                    this.is_dragging_volume = false;
                }),
            )
            .on_scroll_wheel(cx.listener(|this, ev: &ScrollWheelEvent, _, cx| {
                if !this.snapshot.has_media
                    || this.drawer_open
                    || this.active_popover != ActivePopover::None
                {
                    return;
                }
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
            // Dedicated Video Click Layer (starts below 44px Top Bar so Titlebar Drag/Min/Max/Close NEVER pause!)
            .when(has_media, |el| {
                el.child(
                    div()
                        .id("video-hit-surface")
                        .absolute()
                        .top(px(44.0))
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.active_popover != ActivePopover::None {
                                    this.active_popover = ActivePopover::None;
                                    cx.notify();
                                    return;
                                }
                                if this.drawer_open {
                                    this.drawer_open = false;
                                    cx.notify();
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
                        ),
                )
            })
            .when(!has_media, |el| el.child(self.render_welcome(cx)))
            .when(has_media && show_chrome, |el| {
                el.child(self.render_bottom_osc(window, cx))
            })
            .when(has_media && self.drawer_open, |el| {
                el.child(self.render_right_drawer(cx))
            })
            .when(has_media && self.show_stats, |el| {
                el.child(self.render_stats_overlay(cx))
            })
            .when(show_chrome, |el| el.child(self.render_top_bar(window, cx)))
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

fn push_sample(q: &mut VecDeque<f64>, val: f64) {
    let clean = if val.is_finite() && val >= 0.0 {
        val
    } else {
        0.0
    };
    if q.len() >= GRAPH_SAMPLES {
        let _ = q.pop_front();
    }
    q.push_back(clean);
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
