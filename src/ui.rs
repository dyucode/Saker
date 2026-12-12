use crate::artwork::extract_embedded_artwork;
use crate::icons::{self, icon};
use crate::player::{
    ChapterItem, MediaBackend, MediaTrack, MpvEngine, PlaybackSnapshot,
    find_matching_external_subtitles, scan_sibling_media,
};
use crate::ring_buffer::{
    TelemetryRing, format_secs_2dp_stack, format_speed_shared, format_timestamp_shared,
    format_timestamp_stack, format_u64_unit_stack,
};
use crate::rust_audio::RustAudioEngine;
use crate::rust_video::RustVideoEngine;
use crate::storage::{
    SakerConfig, UiLang, WatchHistoryEntry, is_audio_path, load_config, load_history,
    lookup_resume_position, record_watch_progress, save_config, save_history,
    save_history_async_eco,
};
use crate::thumbnailer::ThumbnailEngine;
use crate::updater::{
    APP_VERSION, AvailableUpdate, RELEASES_PAGE_URL, REPO_HOME_URL, UpdateCheckResult,
    UpdateDownloadEvent, check_github_updates_blocking, download_and_verify_update_blocking,
    launch_silent_installer, open_external_url,
};
use crate::video_host::{
    NativeVideoHost, WakeSignal, bring_hwnd_to_front, format_local_stats_date, hide_hwnd_and_quit,
    install_native_caption_drag, is_hwnd_maximized, resize_hwnd_centered,
    restore_maximized_for_drag, step_hwnd_drag_by_client_delta, toggle_maximize_hwnd,
};
use async_channel::{Receiver, Sender};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyWindowHandle, App, AppContext, AsyncApp, BoxShadow, ClipboardItem, Context, ExternalPaths,
    FocusHandle, Focusable, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, Image,
    ImageFormat, ImageSource, InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render,
    ScrollWheelEvent, SharedString, StatefulInteractiveElement, Styled, StyledImage, WeakEntity,
    Window, WindowControlArea, div, hsla, img, linear_color_stop, linear_gradient, point, px, rgb,
    rgba,
};
use parking_lot::Mutex;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const SUB_EXTS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "lrc"];
// 45 * 4.0px = 180.0px: `4.0px` maps to an exact integer physical pixel width at 100%/125%/150%/175%/200% DPI (zero subpixel seams!)
const GRAPH_SAMPLES: usize = 45;

// Re-entrancy guard so rapid double-clicks on "打开…" never spawn two stacked native file dialogs
static FILE_DIALOG_OPEN: AtomicBool = AtomicBool::new(false);

// =============================================================================
// Saker Brand Design Tokens (Strictly synced with assets/brand/BRAND_DESIGN_SYSTEM.md)
// =============================================================================
const CANVAS_VOID: u32 = 0x080A0F;
const SURFACE_OBSIDIAN: u32 = 0x0E121B;
const SURFACE_SLATE: u32 = 0x141822;
const SURFACE_RESUME: u32 = 0x1A2030;
const SURFACE_RESUME_HOVER: u32 = 0x1F2738;
const BORDER_HAIRLINE: u32 = 0x2A3040;
const GLASS_OBSIDIAN: u32 = 0x0E12_1BCC;
const GLASS_BORDER: u32 = 0xFFFF_FF1F;
const ACCENT_AMBER: u32 = 0xFFB547;
const ACCENT_INK: u32 = 0x1F1300;
const TEXT_PRIMARY: u32 = 0xF8FAFC;
const TEXT_SECONDARY: u32 = 0xCBD5E1;
const TEXT_LIST: u32 = 0xE2E8F0;
const TEXT_MUTED: u32 = 0x8B949E;

// Video OSC & Music Column Geometry (shared between layout and pixel-exact hit-testing)
const VIDEO_OSC_MAX_W: f32 = 620.0;
const VIDEO_OSC_PAD_X: f32 = 16.0;
const VIDEO_TIME_COL_W: f32 = 56.0;
const VIDEO_SEEK_GAP: f32 = 12.0;

const MUSIC_SEEK_GAP: f32 = 12.0;

/// Responsive Music Mode geometry shared across rendering & pixel-exact mouse hit-testing!
/// Smoothly adapts across 4 viewport regimes:
/// 1. Mini-Player (`460×270`) -> hides cover, crisp compact controls
/// 2. Compact (`600×350`) -> scaled cover, zero overlap
/// 3. Standard (`900×560`) -> `232px` cover, `324px` column
/// 4. Maximized / 4K Fullscreen (`2560×1392`) -> `400px` cover, `472px` column, cohesive centered spec line!
#[derive(Clone, Copy, Debug)]
struct MusicLayout {
    col_w: f32,
    time_col_w: f32,
    time_sz: f32,
    art_max: f32,
    art_radius: f32,
    art_mb: f32,
    show_art: bool,
    title_sz: f32,
    sub_sz: f32,
    seek_mt: f32,
    ctrl_gap: f32,
    play_sz: f32,
    play_icon_sz: f32,
    prev_next_sz: f32,
    mode_icon_sz: f32,
    stage_pb: f32,
}

impl MusicLayout {
    fn compute(win_w: f32, win_h: f32) -> Self {
        let tight = win_h < 475.0;
        // Expansion factor `0.0..1.0` when enlarging from default `900×560` up to 4K `2560×1392`
        let expand_t = if win_h > 560.0 && win_w > 760.0 {
            let th = ((win_h - 560.0) / 760.0).clamp(0.0, 1.0);
            let tw = ((win_w - 760.0) / 1100.0).clamp(0.0, 1.0);
            th.min(tw)
        } else {
            0.0
        };

        let target_col = 324.0 + 148.0 * expand_t;
        let col_w = (win_w - 48.0).clamp(236.0, target_col);
        let time_col_w = 40.0 + (6.0 * expand_t).round();
        let time_sz = 12.0 + expand_t;

        let art_max = if win_h < 560.0 {
            (win_h - 246.0).clamp(0.0, 232.0)
        } else {
            (232.0 + 168.0 * expand_t).round()
        };
        let show_art = art_max >= 68.0;
        let art_radius = (16.0 + 6.0 * expand_t).round();
        let art_mb = if tight {
            10.0
        } else {
            (16.0 + 10.0 * expand_t).round()
        };

        let title_sz = if tight {
            19.0
        } else {
            (22.0 + 6.0 * expand_t).round()
        };
        let sub_sz = 13.5 + 2.5 * expand_t;
        let seek_mt = if tight {
            10.0
        } else {
            (15.0 + 7.0 * expand_t).round()
        };
        let ctrl_gap = if tight {
            4.0
        } else {
            (8.0 + 6.0 * expand_t).round()
        };

        let play_sz = (46.0 + 12.0 * expand_t).round();
        let play_icon_sz = (19.0 + 3.0 * expand_t).round();
        let prev_next_sz = (18.0 + 2.0 * expand_t).round();
        let mode_icon_sz = (15.5 + 2.0 * expand_t).round();
        let stage_pb = if tight {
            8.0
        } else {
            (14.0 + 18.0 * expand_t).round()
        };

        Self {
            col_w,
            time_col_w,
            time_sz,
            art_max,
            art_radius,
            art_mb,
            show_art,
            title_sz,
            sub_sz,
            seek_mt,
            ctrl_gap,
            play_sz,
            play_icon_sz,
            prev_next_sz,
            mode_icon_sz,
            stage_pb,
        }
    }
}

const MARK_AMBER_BYTES: &[u8] = include_bytes!("../assets/brand/saker-mark-amber.png");

#[derive(Clone, Copy, Debug)]
struct CanvasDragState {
    anchor_phys_x: i32,
    anchor_phys_y: i32,
    active: bool,
    toggle_pause_on_click: bool,
    press_seq: u64,
    boost_activated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActivePopover {
    None,
    Tracks,
    Settings,
    OpenUrl,
    Library,
    ContextMenu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibraryTab {
    Tracks,
    Albums,
    Queue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DrawerTab {
    Chapters,
    Queue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsTab {
    General,
    About,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum UpdateUiState {
    Idle,
    Checking,
    UpToDate(String),
    Available(AvailableUpdate),
    Downloading {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    Verifying {
        version: String,
    },
    Installing {
        version: String,
    },
    Offline(String),
}

struct CachedSubtitleCue {
    lines: Vec<SharedString>,
    align: crate::rust_subtitle::SubtitleAlign,
    color_rgb: Option<u32>,
    bold: bool,
    italic: bool,
}

#[derive(Default)]
struct CachedSubtitleLayout {
    top: Vec<CachedSubtitleCue>,
    mid: Vec<CachedSubtitleCue>,
    bot: Vec<CachedSubtitleCue>,
}

impl CachedSubtitleLayout {
    fn clear(&mut self) {
        self.top.clear();
        self.mid.clear();
        self.bot.clear();
    }

    fn rebuild_from(&mut self, cues: &[crate::rust_subtitle::ActiveSubtitleCue]) {
        self.clear();
        for c in cues {
            let lines: Vec<SharedString> = c
                .text
                .lines()
                .map(|line| SharedString::from(line.to_string()))
                .collect();
            if lines.is_empty() {
                continue;
            }
            let item = CachedSubtitleCue {
                lines,
                align: c.align,
                color_rgb: c.color_rgb,
                bold: c.bold,
                italic: c.italic,
            };
            if c.align.is_top() {
                self.top.push(item);
            } else if c.align.is_middle() {
                self.mid.push(item);
            } else {
                self.bot.push(item);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowMode {
    Welcome,
    Video,
    Music,
}

#[derive(Clone)]
struct OsdMessage {
    icon_path: &'static str,
    text: String,
    bar_ratio: Option<f32>,
    shown_at: Instant,
}

#[derive(Clone)]
struct SharedEngineHandles {
    video_host: Arc<Mutex<Option<Arc<NativeVideoHost>>>>,
    engine: Arc<Mutex<Option<MediaBackend>>>,
}

pub struct PlayerView {
    win_handle: AnyWindowHandle,
    gpui_hwnd: Option<isize>,
    handles: SharedEngineHandles,
    thumbnailer: Arc<ThumbnailEngine>,
    thumb_bound_key: Option<(SharedString, u32)>,
    wake_tx: Sender<WakeSignal>,
    init_error: Option<String>,
    config: SakerConfig,
    history: Vec<WatchHistoryEntry>,
    playlist: Vec<String>,
    playlist_index: usize,
    tracks: Vec<MediaTrack>,
    chapters: Vec<ChapterItem>,
    snapshot: PlaybackSnapshot,
    last_eof_count: u64,
    last_gapless_count: u64,
    gapless_queued_idx: Option<usize>,
    gapless_from_queue: bool,
    active_cue: Option<crate::cue_sheet::CueSheet>,
    synced_lyrics: crate::lyrics::SyncedLyrics,
    lyrics_loaded_path: String,
    library_tracks: Vec<crate::music_library::LibraryTrack>,
    library_query: String,
    library_tab: LibraryTab,
    library_scanning: bool,
    music_queue: std::collections::VecDeque<String>,
    secondary_sub_id: i64,
    video_brightness: i32,
    video_contrast: i32,
    video_saturation: i32,
    video_gamma: i32,
    video_zoom: f64,
    album_art: Option<Arc<Image>>,
    focus_handle: FocusHandle,
    mark_amber: Arc<Image>,
    ui_font: Font,
    display_font: Font,
    window_mode: WindowMode,

    // Interactive chrome & modal states
    show_chrome: bool,
    last_sub_margin_lifted: bool,
    show_stats: bool,
    is_pip: bool,
    drawer_open: bool,
    drawer_tab: DrawerTab,
    settings_tab: SettingsTab,
    update_state: UpdateUiState,
    active_popover: ActivePopover,
    url_input: String,
    hovered_recent: Option<usize>,
    music_shuffle: bool,
    music_repeat: bool,
    music_ended_idle: bool,
    music_album_focus: bool,
    last_activity: Instant,
    osd: Option<OsdMessage>,
    /// Pending or active left-button window drag initiated on the video canvas (physical client px).
    canvas_drag: Option<CanvasDragState>,

    // Event-driven 0-idle-CPU micro-animation states & multi-tap progressive speed control
    chrome_alpha: f32,
    album_focus_t: f32,
    music_pause_scale: f32,
    top_badges_until: Option<Instant>,
    play_pulse_at: Option<Instant>,
    chevron_pulse: Option<(i8, Instant)>,
    boot_flash_at: Option<Instant>,
    update_scan_started_at: Option<Instant>,
    seek_drag_vel: f32,
    thumb_smooth_ratio: Option<f32>,
    last_fwd_tap: Option<Instant>,
    last_rew_tap: Option<Instant>,
    hold_boost_prev_speed: Option<f64>,
    hold_boost_active_speed: f64,
    right_arrow_down_seq: Option<u64>,
    press_seq_counter: u64,

    // Smooth seekbar & volume dragging state (zero snap-back, coalesced decoder scrub)
    is_dragging_seek: bool,
    seek_hover_ratio: Option<f32>,
    seek_drag_ratio: Option<f32>,
    last_scrub_dispatch: Instant,
    last_scrub_secs: f64,
    seek_settle_target: Option<(f64, Instant)>,
    post_seek_quiet_until: Option<Instant>,
    is_dragging_volume: bool,

    // Bluetooth / USB / HDMI audio hot-plug auto-recovery (0-polling, event-driven)
    last_audio_hotplug_gen: u64,
    last_default_audio_endpoint: Option<String>,
    pending_audio_reprobe: Option<(Instant, u8)>,

    // Stage 3: Pure-Rust DirectWrite native subtitle overlay state (`0` wakeups when unchanged!)
    active_sub_cues: Vec<crate::rust_subtitle::ActiveSubtitleCue>,
    sub_layout_cache: CachedSubtitleLayout,
    chapter_suffixes: Vec<SharedString>,
    cached_music_subtitle: (SharedString, SharedString, SharedString),
    last_sub_cue_gen: u64,
    last_sub_tracks_gen: u64,

    // Audiophile Display Controller (Auto Windows HDR + Fullscreen Auto Refresh Rate) & A-B Loop UI
    display_ctrl: Arc<Mutex<crate::display_ctrl::DisplayController>>,
    last_display_sync_key: (bool, bool, bool, u32, bool, bool),
    ab_loop_ui: Option<(f64, Option<f64>)>,

    // Draggable Stats for Nerds state + lock-free cache-padded telemetry rings + right-click anchor
    stats_pos: (f32, f32),
    is_dragging_stats: bool,
    stats_drag_anchor: (f32, f32),
    bitrate_history: TelemetryRing<64>,
    read_history: TelemetryRing<64>,
    buffer_history: TelemetryRing<64>,
    context_menu_pos: (f32, f32),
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
        let win_handle = Window::window_handle(window);

        let config = load_config();
        let history = load_history();
        let (wake_tx, wake_rx) = async_channel::bounded::<WakeSignal>(16);
        crate::video_host::register_device_change_waker(wake_tx.clone());
        let gpui_hwnd = extract_win32_hwnd(window).ok();
        if let Some(hwnd) = gpui_hwnd {
            // Route title-bar / drag-strip presses straight to native Win32 window moving.
            let _ = install_native_caption_drag(hwnd);
        }

        let handles = SharedEngineHandles {
            video_host: Arc::new(Mutex::new(None)),
            engine: Arc::new(Mutex::new(None)),
        };
        let thumbnailer = Arc::new(ThumbnailEngine::new(wake_tx.clone()));

        // Wire OS-level window close (Alt+F4 / Taskbar Close / WM_CLOSE) with zero deadlock!
        let close_handles = handles.clone();
        let close_thumbs = thumbnailer.clone();
        let close_hwnd = gpui_hwnd;
        window.on_window_should_close(cx, move |_window, cx| {
            close_thumbs.clear();
            if let Some(eng) = close_handles.engine.lock().clone() {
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
            if let Some(host) = close_handles.video_host.lock().clone() {
                host.shutdown_hide();
            } else if let Some(hwnd) = close_hwnd {
                hide_hwnd_and_quit(hwnd);
            }
            cx.quit();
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

        let initial_mode = match initial_file.as_deref() {
            None => WindowMode::Welcome,
            Some(p) if is_audio_path(p) => WindowMode::Music,
            Some(_) => WindowMode::Video,
        };

        let mut view = Self {
            win_handle,
            gpui_hwnd,
            handles,
            thumbnailer,
            thumb_bound_key: None,
            wake_tx,
            init_error: None,
            config,
            history,
            playlist: Vec::new(),
            playlist_index: 0,
            tracks: Vec::new(),
            chapters: Vec::new(),
            snapshot: PlaybackSnapshot::default(),
            last_eof_count: 0,
            last_gapless_count: 0,
            gapless_queued_idx: None,
            gapless_from_queue: false,
            active_cue: None,
            synced_lyrics: crate::lyrics::SyncedLyrics::default(),
            lyrics_loaded_path: String::new(),
            library_tracks: Vec::new(),
            library_query: String::new(),
            library_tab: LibraryTab::Tracks,
            library_scanning: false,
            music_queue: std::collections::VecDeque::new(),
            secondary_sub_id: 0,
            video_brightness: 0,
            video_contrast: 0,
            video_saturation: 0,
            video_gamma: 0,
            video_zoom: 0.0,
            album_art: None,
            focus_handle,
            mark_amber,
            ui_font: saker_ui_font(),
            display_font: saker_display_font(),
            window_mode: initial_mode,
            show_chrome: true,
            last_sub_margin_lifted: false,
            show_stats: false,
            is_pip: false,
            drawer_open: false,
            drawer_tab: DrawerTab::Chapters,
            settings_tab: SettingsTab::General,
            update_state: UpdateUiState::Idle,
            active_popover: ActivePopover::None,
            url_input: String::new(),
            hovered_recent: None,
            music_shuffle: false,
            music_repeat: true,
            music_ended_idle: false,
            music_album_focus: false,
            last_activity: Instant::now(),
            osd: None,
            canvas_drag: None,
            chrome_alpha: 1.0,
            album_focus_t: 0.0,
            music_pause_scale: 1.0,
            top_badges_until: None,
            play_pulse_at: None,
            chevron_pulse: None,
            boot_flash_at: Some(Instant::now()),
            update_scan_started_at: None,
            seek_drag_vel: 0.0,
            thumb_smooth_ratio: None,
            last_fwd_tap: None,
            last_rew_tap: None,
            hold_boost_prev_speed: None,
            hold_boost_active_speed: 2.5,
            right_arrow_down_seq: None,
            press_seq_counter: 0,
            is_dragging_seek: false,
            seek_hover_ratio: None,
            seek_drag_ratio: None,
            last_scrub_dispatch: Instant::now(),
            last_scrub_secs: -1.0,
            seek_settle_target: None,
            post_seek_quiet_until: None,
            is_dragging_volume: false,
            last_audio_hotplug_gen: crate::video_host::device_change_gen(),
            last_default_audio_endpoint: None,
            pending_audio_reprobe: None,
            active_sub_cues: Vec::new(),
            sub_layout_cache: CachedSubtitleLayout::default(),
            chapter_suffixes: Vec::new(),
            cached_music_subtitle: (
                SharedString::new_static(""),
                SharedString::new_static(""),
                SharedString::new_static(""),
            ),
            last_sub_cue_gen: 0,
            last_sub_tracks_gen: 0,
            display_ctrl: Arc::new(Mutex::new(crate::display_ctrl::DisplayController::new())),
            last_display_sync_key: (false, false, false, 0, false, false),
            ab_loop_ui: None,
            stats_pos: (14.0, 44.0),
            is_dragging_stats: false,
            stats_drag_anchor: (0.0, 0.0),
            bitrate_history: TelemetryRing::new(),
            read_history: TelemetryRing::new(),
            buffer_history: TelemetryRing::new(),
            context_menu_pos: (0.0, 0.0),
        };

        // Lazy engine rule: ONLY load libmpv + D3D11 backdrop right away if launched with a file!
        if let Some(file) = initial_file {
            view.open_media_path(&file, true, false, cx);
        }

        // Single-instance IPC listener: brings Saker to front & loads double-clicked files
        let ipc_win = win_handle;
        cx.spawn(async move |this, cx| {
            while let Ok(incoming) = ipc_rx.recv().await {
                if this.upgrade().is_none() {
                    break;
                }
                let _ = update_view_safe(ipc_win, &this, cx, |view, cx| {
                    if let Some(host) = view.video_host() {
                        host.bring_to_front();
                    } else if let Some(hwnd) = view.gpui_hwnd {
                        bring_hwnd_to_front(hwnd);
                    }
                    if !incoming.is_empty() {
                        view.open_media_path(&incoming, true, true, cx);
                    }
                })
                .await;
            }
        })
        .detach();

        // Populate initial Windows Core Audio default endpoint asynchronously after first paint
        // so Welcome Screen cold launch avoids synchronous COM `MMDeviceEnumerator` startup latency.
        let ep_win = win_handle;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let (ep, cached_lib) = cx
                .background_executor()
                .spawn(async {
                    (
                        crate::video_host::query_default_audio_render_endpoint_id(),
                        crate::music_library::load_library_cache(),
                    )
                })
                .await;
            let _ = update_view_safe(ep_win, &this, cx, |view, _| {
                if view.last_default_audio_endpoint.is_none() {
                    view.last_default_audio_endpoint = ep;
                }
                if view.library_tracks.is_empty() && !cached_lib.is_empty() {
                    view.library_tracks = cached_lib;
                }
            })
            .await;
        })
        .detach();

        // Universal 0-wakeups/sec event-driven UI loop
        let loop_win = win_handle;
        cx.spawn(async move |this, cx| {
            let mut tick_count: u64 = 0;
            loop {
                if this.upgrade().is_none() {
                    break;
                }
                let sleep_ms: Option<u64> = try_read_view(loop_win, &this, cx, |view, _| {
                    if view.has_active_motion() {
                        return Some(16);
                    }
                    if view.pending_audio_reprobe.is_some() {
                        return Some(150);
                    }
                    let has_osd = view.osd.is_some() || view.top_badges_until.is_some();
                    if !view.snapshot.has_media {
                        if has_osd { Some(250) } else { None }
                    } else if view.snapshot.is_paused {
                        if view.seek_settle_target.is_some() {
                            Some(120)
                        } else if view.show_stats || has_osd {
                            Some(250)
                        } else {
                            None
                        }
                    } else if view.snapshot.is_audio_only {
                        if view.config.audio_visualizer {
                            Some(33)
                        } else if !view.show_chrome && !has_osd && !view.show_stats {
                            Some(1000)
                        } else {
                            Some(250)
                        }
                    } else if !view.show_chrome
                        && !view.show_stats
                        && !view.drawer_open
                        && view.active_popover == ActivePopover::None
                        && !has_osd
                    {
                        None
                    } else {
                        Some(250)
                    }
                })
                .unwrap_or(Some(250));

                match sleep_ms {
                    None => {
                        if wake_rx.recv().await.is_err() {
                            break;
                        }
                    }
                    Some(ms) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(ms))
                            .await;
                    }
                }

                while wake_rx.try_recv().is_ok() {}
                tick_count = tick_count.wrapping_add(1);

                if this.upgrade().is_none() {
                    break;
                }
                let _ = update_view_safe(loop_win, &this, cx, |view, cx| {
                    let mut changed = false;

                    if let Some(eng) = view.engine() {
                        let hot_has_media = eng.hot().has_media.load(Ordering::Relaxed);
                        let hot_audio = eng.hot().is_audio_only.load(Ordering::Relaxed);
                        let hot_paused = eng.hot().is_paused.load(Ordering::Relaxed);
                        let eof_now = eng.hot().eof_count.load(Ordering::Acquire);

                        if eof_now != view.last_eof_count {
                            view.last_eof_count = eof_now;
                            if hot_audio {
                                view.handle_music_track_ended(cx);
                                return;
                            } else if view.config.auto_next_episode
                                && view.playlist_index + 1 < view.playlist.len()
                            {
                                let next_idx = view.playlist_index + 1;
                                let next_name = Path::new(&view.playlist[next_idx])
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("")
                                    .to_string();
                                view.play_playlist_index(next_idx, false, cx);
                                view.show_osd(
                                    icons::NEXT,
                                    format!(
                                        "{}: {next_name}",
                                        view.config.lang().tr("自动连播下一集", "Up Next")
                                    ),
                                    cx,
                                );
                                return;
                            }
                        }

                        // 0-Sample Cross-Track Gapless UI synchronization (zero audio teardown!)
                        let gapless_now = eng.gapless_transition_count();
                        if gapless_now != view.last_gapless_count {
                            view.last_gapless_count = gapless_now;
                            let _ = eng.sync_snapshot(&mut view.snapshot);
                            if view.gapless_from_queue {
                                view.gapless_from_queue = false;
                                let _ = view.music_queue.pop_front();
                            } else if let Some(next_i) = view.gapless_queued_idx.take()
                                && next_i < view.playlist.len()
                            {
                                view.playlist_index = next_i;
                            }
                            let new_path = view.snapshot.file_path.to_string();
                            if !new_path.is_empty() {
                                view.album_art = extract_embedded_artwork(&new_path);
                                view.refresh_synced_lyrics(&new_path, &eng.embedded_lyrics());
                            }
                            view.refresh_gapless_next();
                            cx.notify();
                        } else if hot_audio
                            && view.synced_lyrics.is_empty()
                            && !view.snapshot.file_path.is_empty()
                        {
                            let emb = eng.embedded_lyrics();
                            if !emb.is_empty() {
                                let fp = view.snapshot.file_path.to_string();
                                view.lyrics_loaded_path.clear();
                                view.refresh_synced_lyrics(&fp, &emb);
                                cx.notify();
                            }
                        }

                        if hot_has_media {
                            // Event-driven Bluetooth / USB audio hot-plug detection (0 polling!)
                            let hp_gen = crate::video_host::device_change_gen()
                                .wrapping_add(eng.hot().audio_hotplug_gen.load(Ordering::Acquire));
                            if hp_gen != view.last_audio_hotplug_gen {
                                view.last_audio_hotplug_gen = hp_gen;
                                // Debounce 350ms for Bluetooth A2DP sink activation
                                view.pending_audio_reprobe =
                                    Some((Instant::now() + Duration::from_millis(350), 0));
                            }
                            if let Some((due_at, attempt)) = view.pending_audio_reprobe
                                && Instant::now() >= due_at
                            {
                                let cur_ep =
                                    crate::video_host::query_default_audio_render_endpoint_id();
                                let on_null = eng.is_audio_on_null_sink();
                                let ep_changed = cur_ep != view.last_default_audio_endpoint;
                                if (on_null && cur_ep.is_some()) || ep_changed {
                                    eng.reload_audio_output();
                                    view.last_default_audio_endpoint.clone_from(&cur_ep);
                                    changed = true;
                                }
                                if attempt == 0 && (on_null || cur_ep.is_none()) {
                                    // Second check +800ms later for slower BT A2DP handshakes
                                    view.pending_audio_reprobe =
                                        Some((Instant::now() + Duration::from_millis(800), 1));
                                } else {
                                    view.pending_audio_reprobe = None;
                                }
                            }
                        }

                        if hot_has_media != view.snapshot.has_media {
                            if let Some(host) = view.video_host() {
                                host.set_visible(hot_has_media && !hot_audio);
                            }
                            let _ = eng.sync_snapshot(&mut view.snapshot);
                            view.apply_seek_settle_guard();
                            if !hot_has_media {
                                if let Some(fb_path) = eng.take_mpv_fallback_path() {
                                    // Exotic / software-only video codec inside MP4/MKV: fall back seamlessly to MpvEngine!
                                    let resume = lookup_resume_position(&view.history, &fb_path);
                                    if let Some(mpv_backend) =
                                        view.ensure_engine_for_path_inner(&fb_path, true)
                                    {
                                        if let Some(host) = view.video_host() {
                                            host.set_visible(true);
                                        }
                                        mpv_backend.load_file(&fb_path, resume);
                                        let _ = mpv_backend.sync_snapshot(&mut view.snapshot);
                                    }
                                } else {
                                    // Stream/codec load failure recovery: return cleanly to Welcome instead of black screen!
                                    view.switch_window_mode(WindowMode::Welcome, true, cx);
                                    if !view.snapshot.last_error.is_empty() {
                                        let prefix = view
                                            .config
                                            .lang()
                                            .tr("无法播放该媒体", "Failed to play media");
                                        let err_msg =
                                            format!("{prefix} ({})", view.snapshot.last_error);
                                        view.show_osd(icons::CLOSE, err_msg, cx);
                                    }
                                }
                            } else if !hot_audio {
                                view.set_chapters(eng.query_chapters());
                                view.tracks = eng.query_tracks();
                            }
                            changed = true;
                        } else if hot_paused != view.snapshot.is_paused {
                            let _ = eng.sync_snapshot(&mut view.snapshot);
                            view.apply_seek_settle_guard();
                            if hot_paused {
                                view.save_current_progress();
                            }
                            changed = true;
                        } else if hot_has_media {
                            let poll_stats = view.show_stats && tick_count.is_multiple_of(2);
                            if poll_stats {
                                eng.refresh_detailed_stats(&mut view.snapshot);
                                view.apply_seek_settle_guard();
                                view.bitrate_history
                                    .push(view.snapshot.total_bitrate_kbps as f32);
                                view.read_history.push(view.snapshot.read_speed_kbs as f32);
                                view.buffer_history
                                    .push(view.snapshot.cache_ahead_secs as f32);
                                changed = true;
                            } else {
                                let prev_pos = view.snapshot.position;
                                let snap_changed = eng.sync_snapshot(&mut view.snapshot);
                                view.apply_seek_settle_guard();
                                if snap_changed || (view.snapshot.position - prev_pos).abs() > 0.08
                                {
                                    changed = true;
                                }
                            }

                            if !hot_audio && view.snapshot.duration >= 1.5 {
                                let dur_u32 = view.snapshot.duration.round() as u32;
                                let need_bind =
                                    view.thumb_bound_key.as_ref().is_none_or(|(p, d)| {
                                        p != &view.snapshot.file_path || d.abs_diff(dur_u32) > 1
                                    });
                                if need_bind && !view.snapshot.file_path.is_empty() {
                                    view.thumb_bound_key =
                                        Some((view.snapshot.file_path.clone(), dur_u32));
                                    view.thumbnailer.set_media(
                                        &view.snapshot.file_path,
                                        view.snapshot.duration,
                                    );
                                    // Flash HW+ / HDR10 / HQ top badges for 2.6s once video stream metadata is live!
                                    view.flash_top_badges();
                                }
                            }

                            if !hot_audio {
                                let (sub_cue_g, sub_tr_g) = eng.subtitle_state_gens();
                                if sub_cue_g != view.last_sub_cue_gen {
                                    view.last_sub_cue_gen = sub_cue_g;
                                    view.set_active_sub_cues(eng.active_subtitle_cues());
                                    changed = true;
                                }
                                if sub_tr_g != view.last_sub_tracks_gen {
                                    view.last_sub_tracks_gen = sub_tr_g;
                                    view.tracks = eng.query_tracks();
                                    changed = true;
                                }
                            } else if !view.active_sub_cues.is_empty() {
                                view.clear_active_sub_cues();
                                changed = true;
                            }

                            if !hot_audio
                                && view.chapters.is_empty()
                                && view.snapshot.duration > 1.0
                                && tick_count.is_multiple_of(4)
                            {
                                view.set_chapters(eng.query_chapters());
                                view.tracks = eng.query_tracks();
                            }

                            if !hot_paused
                                && tick_count.is_multiple_of(40)
                                && view.snapshot.position > 5.0
                            {
                                view.save_current_progress_eco();
                            }
                        }
                    }

                    // Auto-hide chrome after 2.5s of inactivity (both Video and Music)
                    if view.snapshot.has_media
                        && !view.snapshot.is_paused
                        && view.show_chrome
                        && !view.is_dragging_seek
                        && !view.is_dragging_volume
                        && !view.drawer_open
                        && view.active_popover == ActivePopover::None
                        && view.last_activity.elapsed() > Duration::from_millis(2500)
                    {
                        view.show_chrome = false;
                        view.sync_subtitle_margin();
                        changed = true;
                    }

                    if let Some(ref osd) = view.osd
                        && osd.shown_at.elapsed() > Duration::from_millis(1500)
                    {
                        view.osd = None;
                        changed = true;
                    }

                    if view.step_ui_motion() {
                        changed = true;
                    }

                    if changed {
                        cx.notify();
                    }
                })
                .await;
            }
        })
        .detach();

        view
    }

    fn video_host(&self) -> Option<Arc<NativeVideoHost>> {
        self.handles.video_host.lock().clone()
    }

    fn engine(&self) -> Option<MediaBackend> {
        self.handles.engine.lock().clone()
    }

    fn is_window_maximized(&self, window: &Window) -> bool {
        self.gpui_hwnd
            .map_or_else(|| window.is_maximized(), is_hwnd_maximized)
    }

    /// Selects and lazily initializes the optimal playback backend for `path`:
    /// - Local audio (`FLAC/MP3/WAV/M4A/AAC/OGG/ALAC`) -> **100% Pure-Rust `RustAudioEngine`** (`0` `libmpv-2.dll`).
    /// - Local video (`MP4/MOV/M4V/MKV/WEBM`) -> **100% Pure-Rust `RustVideoEngine`** (`saker-demux` + `saker-hwdec`, `0` `libmpv-2.dll`).
    /// - Remote network streams or legacy/exotic containers -> `MpvEngine` fallback.
    fn ensure_engine_for_path(&mut self, path: &str) -> Option<MediaBackend> {
        self.ensure_engine_for_path_inner(path, false)
    }

    fn ensure_engine_for_path_inner(
        &mut self,
        path: &str,
        force_mpv: bool,
    ) -> Option<MediaBackend> {
        let want_rust_audio = !force_mpv && RustAudioEngine::supports_path(path);
        // Codec-aware HDMI Bitstream Passthrough: only route actual AC-3/E-AC-3/DTS/TrueHD
        // cinema audio tracks to `MpvEngine` for IEC-61937 AVR bitstreaming; keep AAC/Opus/FLAC
        // videos 100% on the Pure-Rust `RustVideoEngine` (`0` `libmpv-2.dll`, `~150 MB` RAM)!
        let want_rust_video = !force_mpv
            && !want_rust_audio
            && RustVideoEngine::can_play_pure_rust_with_config(path, self.config.hdmi_passthrough);

        if let Some(existing) = self.engine() {
            let matches = match &existing {
                MediaBackend::RustAudio(_) => want_rust_audio,
                MediaBackend::RustVideo(_) => want_rust_video,
                MediaBackend::Mpv(_) => !want_rust_audio && !want_rust_video,
            };
            if matches {
                return Some(existing);
            }
            // Drop old backend BEFORE creating a new swapchain on `host.wid()` (DXGI 1-swapchain-per-HWND rule!)
            existing.stop_for_exit();
            *self.handles.engine.lock() = None;
            if let MediaBackend::RustVideo(mut arc_v) = existing {
                if let Some(v) = Arc::get_mut(&mut arc_v) {
                    v.release_swapchain_bounded();
                }
                drop(arc_v);
            } else {
                drop(existing);
            }
        }

        if want_rust_audio {
            let rust_eng = Arc::new(RustAudioEngine::new(self.wake_tx.clone(), &self.config));
            let backend = MediaBackend::RustAudio(rust_eng);
            *self.handles.engine.lock() = Some(backend.clone());
            self.init_error = None;
            return Some(backend);
        }

        let Some(hwnd) = self.gpui_hwnd else {
            self.init_error = Some(
                self.config
                    .lang()
                    .tr(
                        "无法获取 Win32 窗口句柄",
                        "Failed to acquire Win32 window handle",
                    )
                    .into(),
            );
            return None;
        };
        let host = match self.video_host() {
            Some(h) => h,
            None => match NativeVideoHost::attach_to_gpui_window(hwnd) {
                Ok(h) => {
                    let arc = Arc::new(h);
                    *self.handles.video_host.lock() = Some(arc.clone());
                    arc
                }
                Err(e) => {
                    self.init_error = Some(e);
                    return None;
                }
            },
        };

        if want_rust_video {
            let rust_vid = Arc::new(RustVideoEngine::new(
                host.wid(),
                self.wake_tx.clone(),
                &self.config,
            ));
            let backend = MediaBackend::RustVideo(rust_vid);
            *self.handles.engine.lock() = Some(backend.clone());
            self.init_error = None;
            return Some(backend);
        }

        match MpvEngine::new(host.wid(), self.wake_tx.clone(), &self.config) {
            Ok(eng) => {
                let backend = MediaBackend::Mpv(Arc::new(eng));
                *self.handles.engine.lock() = Some(backend.clone());
                self.init_error = None;
                Some(backend)
            }
            Err(e) => {
                self.init_error = Some(e);
                None
            }
        }
    }

    /// Lifts subtitles above the floating Video OSC when visible, and settles them cleanly when hidden.
    fn sync_subtitle_margin(&mut self) {
        if self.snapshot.has_media && !self.snapshot.is_audio_only {
            let lifted = self.show_chrome
                || self.snapshot.is_paused
                || self.drawer_open
                || self.active_popover != ActivePopover::None;
            if lifted != self.last_sub_margin_lifted {
                self.last_sub_margin_lifted = lifted;
                if let Some(eng) = self.engine() {
                    eng.set_sub_margin_y(if lifted { 112 } else { 36 });
                }
            }
        }
    }

    /// Switches logical window geometry asynchronously on GPUI's foreground executor AFTER any
    /// active `Window` input/update lease finishes — guaranteeing `window.bounds_changed(cx)` runs!
    fn switch_window_mode(
        &mut self,
        target: WindowMode,
        allow_resize: bool,
        cx: &mut Context<Self>,
    ) {
        if self.window_mode == target {
            return;
        }
        self.window_mode = target;
        if allow_resize
            && !self.is_pip
            && let Some(hwnd) = self.gpui_hwnd
            && !is_hwnd_maximized(hwnd)
        {
            let (w, h) = match target {
                WindowMode::Welcome => (700, 490),
                WindowMode::Music => (900, 560),
                WindowMode::Video => (1180, 680),
            };
            let win_handle = self.win_handle;
            cx.spawn(async move |this, cx| {
                resize_hwnd_centered(hwnd, w, h);
                let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                    if let Some(host) = view.video_host() {
                        host.sync_now();
                    }
                    cx.notify();
                })
                .await;
            })
            .detach();
        }
    }

    /// Bulletproof graceful shutdown: saves progress, silences & stops mpv, hides windows, quits cleanly.
    fn exit_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_current_progress();
        self.thumbnailer.clear();
        self.thumb_bound_key = None;
        if let Some(eng) = self.engine() {
            eng.stop_for_exit();
        }
        if let Some(host) = self.video_host() {
            host.shutdown_hide();
        } else if let Some(hwnd) = self.gpui_hwnd {
            hide_hwnd_and_quit(hwnd);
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

    /// Updates in-memory watch history and flushes `history.json` on an `EcoQoS` E-Core thread
    /// (`0` synchronous disk syscalls on the GPUI 165Hz UI thread during playback).
    fn save_current_progress_eco(&mut self) {
        if self.snapshot.has_media && !self.snapshot.file_path.is_empty() {
            let path = self.snapshot.file_path.as_ref();
            let title = self.snapshot.title.as_ref();
            let pos = self.snapshot.position;
            let dur = self.snapshot.duration;
            self.history.retain(|e| !e.path.eq_ignore_ascii_case(path));
            self.history.insert(
                0,
                WatchHistoryEntry {
                    path: path.to_string(),
                    title: if title.is_empty() {
                        path.to_string()
                    } else {
                        title.to_string()
                    },
                    position_secs: if dur > 10.0 && pos > dur - 10.0 {
                        0.0
                    } else {
                        pos.max(0.0)
                    },
                    duration_secs: dur.max(0.0),
                },
            );
            if self.history.len() > 16 {
                self.history.truncate(16);
            }
            save_history_async_eco(self.history.clone());
        }
    }

    fn sync_display_hardware_for_window(&mut self, is_fullscreen: bool) {
        let playing_video = self.snapshot.has_media && !self.snapshot.is_audio_only;
        let is_hdr = playing_video
            && (matches!(self.snapshot.color_gamma.as_ref(), "pq" | "hlg")
                || self.snapshot.color_primaries.as_ref() == "bt.2020");
        let fps_key = if playing_video && self.snapshot.fps.is_finite() {
            (self.snapshot.fps * 100.0).round() as u32
        } else {
            0
        };
        let key = (
            playing_video,
            is_fullscreen,
            is_hdr,
            fps_key,
            self.config.auto_hdr_switch,
            self.config.auto_refresh_rate,
        );
        if key == self.last_display_sync_key {
            return;
        }
        self.last_display_sync_key = key;
        let hwnd = self.gpui_hwnd.unwrap_or(0);

        let want_hdr = playing_video && is_fullscreen && self.config.auto_hdr_switch && is_hdr;
        let want_fps = if playing_video
            && is_fullscreen
            && self.config.auto_refresh_rate
            && self.snapshot.fps >= 15.0
        {
            Some(self.snapshot.fps)
        } else {
            None
        };

        // Run display mode / HDR switching OFF the GPUI render frame so `WM_DISPLAYCHANGE` never
        // stalls or blacks out the mid-frame swapchain, then immediately re-sync `video_hwnd` + repaint!
        let ctrl = self.display_ctrl.clone();
        let host = self.video_host();
        let eng = self.engine();
        let _ = std::thread::Builder::new()
            .name("saker-disp-sync".into())
            .spawn(move || {
                let mut g = ctrl.lock();
                let hdr_changed = g.sync_hdr_state(hwnd, want_hdr);
                let rr_changed = g.sync_refresh_rate(hwnd, want_fps).is_some();
                drop(g);
                if hdr_changed || rr_changed {
                    std::thread::sleep(Duration::from_millis(80));
                }
                if let Some(h) = host {
                    h.sync_now();
                }
                if let Some(e) = eng {
                    e.force_repaint();
                }
            });
    }

    fn return_to_welcome(&mut self, cx: &mut Context<Self>) {
        self.save_current_progress();
        self.display_ctrl.lock().restore_all();
        self.last_display_sync_key = (false, false, false, 0, false, false);
        self.ab_loop_ui = None;
        if let Some(eng) = self.engine() {
            eng.stop_playback();
        }
        if let Some(host) = self.video_host() {
            host.set_visible(false);
        }
        self.snapshot.has_media = false;
        self.snapshot.is_audio_only = false;
        self.thumbnailer.clear();
        self.thumb_bound_key = None;
        self.music_ended_idle = false;
        self.music_album_focus = false;
        self.album_focus_t = 0.0;
        self.top_badges_until = None;
        self.is_dragging_seek = false;
        self.seek_drag_ratio = None;
        self.seek_hover_ratio = None;
        self.seek_settle_target = None;
        self.hold_boost_prev_speed = None;
        self.right_arrow_down_seq = None;
        self.album_art = None;
        self.drawer_open = false;
        self.show_stats = false;
        self.active_popover = ActivePopover::None;
        if self.is_pip {
            self.is_pip = false;
            if let Some(host) = self.video_host() {
                let apply_pip = host.deferred_pip_setter();
                cx.spawn(async move |_, _| {
                    apply_pip(false);
                })
                .detach();
            }
        }
        self.show_chrome = true;
        self.history = load_history();
        self.switch_window_mode(WindowMode::Welcome, true, cx);
        crate::video_host::trim_process_working_set();
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();
    }

    fn open_media_path(
        &mut self,
        path: &str,
        allow_resume: bool,
        allow_resize: bool,
        cx: &mut Context<Self>,
    ) {
        self.open_media_path_ext(path, allow_resume, allow_resize, true, cx);
    }

    fn open_media_path_ext(
        &mut self,
        path: &str,
        allow_resume: bool,
        allow_resize: bool,
        rebuild_playlist: bool,
        cx: &mut Context<Self>,
    ) {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return;
        }
        let is_remote = is_remote_url(trimmed);
        // Only run synchronous `.exists()` check on local fixed drives (`0` UI-thread SMB round-trip on NAS `\\` or mapped `Z:\`!)
        if !is_remote
            && crate::mmap_io::is_local_fixed_drive(Path::new(trimmed))
            && !Path::new(trimmed).exists()
        {
            self.history
                .retain(|e| !e.path.eq_ignore_ascii_case(trimmed));
            save_history(&self.history);
            let msg = self.config.lang().tr(
                "文件不存在或已被移动，已从历史移除",
                "File not found; removed from history",
            );
            self.show_osd(icons::CLOSE, msg, cx);
            return;
        }

        self.save_current_progress();

        // Native `.cue` sheet interception: parse Red Book CDDA split tracks (UTF-8 / GBK)
        // and open the companion lossless album file with zero-gap chapter jumps!
        let cue_parsed = if Path::new(trimmed)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cue"))
        {
            match crate::cue_sheet::parse_cue_file(Path::new(trimmed)) {
                Ok(sheet) => Some(sheet),
                Err(err) => {
                    self.show_osd(icons::CLOSE, err, cx);
                    return;
                }
            }
        } else {
            None
        };
        let resolved_media_path = cue_parsed.as_ref().map_or_else(
            || trimmed.to_string(),
            |s| s.audio_path.to_string_lossy().into_owned(),
        );
        let media_path = resolved_media_path.as_str();
        self.active_cue = cue_parsed;

        let Some(eng) = self.ensure_engine_for_path(media_path) else {
            cx.notify();
            return;
        };

        let audio_only = is_audio_path(media_path) || self.active_cue.is_some();
        let resume = if self.active_cue.is_none() && allow_resume && self.config.auto_resume {
            lookup_resume_position(&self.history, media_path)
        } else {
            None
        };

        let target_mode = if audio_only {
            WindowMode::Music
        } else {
            WindowMode::Video
        };
        let mode_changing = self.window_mode != target_mode;
        self.switch_window_mode(target_mode, allow_resize || mode_changing, cx);

        if let Some(host) = self.video_host() {
            host.set_visible(!audio_only);
        }

        self.album_art = if audio_only {
            extract_embedded_artwork(media_path)
        } else {
            None
        };
        if audio_only {
            self.lyrics_loaded_path.clear();
            self.refresh_synced_lyrics(media_path, "");
        } else {
            self.synced_lyrics = crate::lyrics::SyncedLyrics::default();
            self.lyrics_loaded_path.clear();
        }
        self.thumbnailer.clear();
        self.thumb_bound_key = None;
        self.music_ended_idle = false;
        self.is_dragging_seek = false;
        self.seek_drag_ratio = None;
        self.seek_hover_ratio = None;
        self.thumb_smooth_ratio = None;
        self.seek_settle_target = None;
        self.last_fwd_tap = None;
        self.last_rew_tap = None;
        self.hold_boost_prev_speed = None;
        self.right_arrow_down_seq = None;
        self.bitrate_history.reset();
        self.read_history.reset();
        self.buffer_history.reset();
        if !audio_only {
            self.flash_top_badges();
        }

        eng.load_file(media_path, resume);

        // Background `EcoQoS` directory scan:
        // 1. Populates folder sibling playlist (`0.00 ms` UI thread block even on NAS SMB!);
        // 2. Auto-discovers sibling & `Subs/` external subtitles (`E04.chs.ass`, `Subs/E04.srt`),
        //    mounting them automatically (and seamlessly hot-switching to `MpvEngine` if needed on NAS)!
        if rebuild_playlist {
            self.playlist = vec![media_path.to_string()];
            self.playlist_index = 0;
        }
        if !is_remote && self.active_cue.is_none() && (rebuild_playlist || !audio_only) {
            let scan_target = media_path.to_string();
            let do_playlist = rebuild_playlist && self.config.auto_folder_playlist;
            let do_subs = !audio_only;
            let win_handle = self.win_handle;
            let (ptx, prx) = async_channel::bounded::<(String, Vec<String>, usize, Vec<String>)>(1);
            let _ = std::thread::Builder::new()
                .name("saker-playlist-scan".into())
                .spawn(move || {
                    crate::video_host::set_current_thread_qos(crate::video_host::ThreadQoS::Eco);
                    let (siblings, idx) = if do_playlist {
                        let s = scan_sibling_media(&scan_target);
                        let i = s
                            .iter()
                            .position(|p| p.eq_ignore_ascii_case(&scan_target))
                            .unwrap_or(0);
                        (s, i)
                    } else {
                        (Vec::new(), 0)
                    };
                    let ext_subs = if do_subs {
                        find_matching_external_subtitles(&scan_target)
                    } else {
                        Vec::new()
                    };
                    let _ = ptx.send_blocking((scan_target, siblings, idx, ext_subs));
                });
            cx.spawn(async move |this, cx| {
                if let Ok((expected_path, siblings, idx, ext_subs)) = prx.recv().await {
                    let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                        if do_playlist
                            && !siblings.is_empty()
                            && view
                                .playlist
                                .get(view.playlist_index)
                                .is_some_and(|cur| cur.eq_ignore_ascii_case(&expected_path))
                        {
                            view.playlist = siblings;
                            view.playlist_index = idx;
                            view.refresh_gapless_next();
                        }
                        if !ext_subs.is_empty()
                            && view
                                .snapshot
                                .file_path
                                .as_ref()
                                .eq_ignore_ascii_case(&expected_path)
                            && let Some(cur_eng) = view.engine()
                        {
                            let needs_bitmap_mpv = matches!(cur_eng, MediaBackend::RustVideo(_))
                                && ext_subs.iter().any(|sp| {
                                    !crate::rust_subtitle::is_native_text_subtitle_path(sp)
                                });
                            let target_eng = if needs_bitmap_mpv {
                                // Bitmap external subtitle (`.sup` / `.sub` / `.idx`): seamlessly
                                // hand off to full-compat subtitle pipeline at live position!
                                let live_pos = view.snapshot.position;
                                drop(cur_eng);
                                if let Some(mpv_eng) =
                                    view.ensure_engine_for_path_inner(&expected_path, true)
                                {
                                    if let Some(host) = view.video_host() {
                                        host.set_visible(true);
                                    }
                                    mpv_eng.load_file(&expected_path, Some(live_pos));
                                    Some(mpv_eng)
                                } else {
                                    None
                                }
                            } else {
                                Some(cur_eng)
                            };
                            if let Some(sub_eng) = target_eng {
                                for (si, sp) in ext_subs.iter().enumerate() {
                                    if si == 0 {
                                        let _ = sub_eng.add_subtitle(sp);
                                    } else {
                                        let _ = sub_eng.add_subtitle_auto(sp);
                                    }
                                }
                                view.tracks = sub_eng.query_tracks();
                                let (cg, tg) = sub_eng.subtitle_state_gens();
                                view.last_sub_cue_gen = cg;
                                view.last_sub_tracks_gen = tg;
                                view.set_active_sub_cues(sub_eng.active_subtitle_cues());
                                cx.notify();
                            }
                        }
                    })
                    .await;
                }
            })
            .detach();
        }

        if let Some(ref cue) = self.active_cue {
            let cue_chapters = cue
                .tracks
                .iter()
                .enumerate()
                .map(|(idx, t)| ChapterItem {
                    index: idx,
                    title: format!("{:02}. {}", t.number, t.title),
                    time_secs: t.start_secs,
                })
                .collect();
            self.set_chapters(cue_chapters);
        } else {
            self.set_chapters(Vec::new());
        }
        self.tracks.clear();
        self.clear_active_sub_cues();
        self.last_sub_cue_gen = 0;
        self.last_sub_tracks_gen = 0;
        self.ab_loop_ui = None;
        self.secondary_sub_id = 0;
        self.video_zoom = 0.0;
        self.active_popover = ActivePopover::None;
        self.drawer_open = false;
        let _ = eng.sync_snapshot(&mut self.snapshot);
        self.last_eof_count = eng.hot().eof_count.load(Ordering::Acquire);
        self.last_gapless_count = eng.gapless_transition_count();
        self.refresh_gapless_next();
        if let Some(pos) = resume {
            let msg = match self.config.lang() {
                UiLang::ZhCn => format!("已续播 {}", format_time(pos)),
                UiLang::En => format!("Resumed at {}", format_time(pos)),
            };
            self.show_osd(icons::HISTORY, msg, cx);
        }
        self.wake_chrome(cx);
        if !audio_only && let Some(host) = self.video_host() {
            host.sync_now();
        }
    }

    /// Toggles pause cleanly, or replays from track start if a song/album finished with Repeat OFF!
    fn toggle_play_or_replay(&mut self, cx: &mut Context<Self>) {
        self.play_pulse_at = Some(Instant::now());
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        if self.music_ended_idle {
            let idx = self
                .playlist_index
                .min(self.playlist.len().saturating_sub(1));
            self.play_playlist_index(idx, false, cx);
            return;
        }
        if let Some(eng) = self.engine() {
            eng.toggle_pause();
            self.snapshot.is_paused = !self.snapshot.is_paused;
            if self.snapshot.is_paused {
                self.save_current_progress();
            }
            self.wake_chrome(cx);
            cx.notify();
        }
    }

    fn pick_shuffle_index(&self) -> usize {
        if self.playlist.len() <= 1 {
            return 0;
        }
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.subsec_nanos() as usize);
        let mut candidate = seed % self.playlist.len();
        if candidate == self.playlist_index {
            candidate = (candidate + 1) % self.playlist.len();
        }
        candidate
    }

    fn handle_music_track_ended(&mut self, cx: &mut Context<Self>) {
        if let Some(queued_path) = self.music_queue.pop_front() {
            self.open_media_path_ext(&queued_path, false, false, false, cx);
            return;
        }
        if self.playlist.is_empty() {
            return;
        }
        if self.playlist.len() == 1 {
            if self.music_repeat {
                self.play_playlist_index(0, false, cx);
            } else {
                self.music_ended_idle = true;
                self.snapshot.is_paused = true;
                self.snapshot.position = 0.0;
                cx.notify();
            }
            return;
        }
        let next_idx = if self.music_shuffle {
            self.pick_shuffle_index()
        } else if self.playlist_index + 1 < self.playlist.len() {
            self.playlist_index + 1
        } else if self.music_repeat {
            0
        } else {
            self.music_ended_idle = true;
            self.snapshot.is_paused = true;
            self.snapshot.position = 0.0;
            cx.notify();
            return;
        };
        self.play_playlist_index(next_idx, false, cx);
    }

    fn play_playlist_index(&mut self, idx: usize, allow_resume: bool, cx: &mut Context<Self>) {
        if let Some(target) = self.playlist.get(idx).cloned() {
            self.playlist_index = idx;
            self.open_media_path_ext(&target, allow_resume, false, false, cx);
        }
    }

    fn refresh_gapless_next(&mut self) {
        let Some(eng) = self.engine() else {
            self.gapless_queued_idx = None;
            self.gapless_from_queue = false;
            return;
        };
        if !self.snapshot.is_audio_only || self.active_cue.is_some() {
            self.gapless_queued_idx = None;
            self.gapless_from_queue = false;
            eng.set_gapless_next_track(None);
            return;
        }
        // Priority 1: Play-Next Queue (`music_queue`) always transitions gaplessly first!
        if let Some(queued) = self.music_queue.front() {
            self.gapless_from_queue = true;
            self.gapless_queued_idx = None;
            eng.set_gapless_next_track(Some(queued.clone()));
            return;
        }
        self.gapless_from_queue = false;
        if self.music_shuffle || self.playlist.is_empty() {
            self.gapless_queued_idx = None;
            eng.set_gapless_next_track(None);
            return;
        }
        let next_idx = if self.playlist_index + 1 < self.playlist.len() {
            Some(self.playlist_index + 1)
        } else if self.music_repeat {
            Some(0)
        } else {
            None
        };
        self.gapless_queued_idx = next_idx;
        let next_path = next_idx.and_then(|i| self.playlist.get(i).cloned());
        eng.set_gapless_next_track(next_path);
    }

    fn enqueue_play_next(&mut self, path: String, label: &str, cx: &mut Context<Self>) {
        self.music_queue.push_back(path);
        self.refresh_gapless_next();
        let msg = format!(
            "{}: {label}",
            self.config.lang().tr("已加入下一首队列", "Queued Next")
        );
        self.show_osd(icons::MUSIC, msg, cx);
        cx.notify();
    }

    fn start_library_scan(&mut self, cx: &mut Context<Self>) {
        if self.library_scanning || self.config.library_folders.is_empty() {
            return;
        }
        self.library_scanning = true;
        let folders = self.config.library_folders.clone();
        let win_handle = self.win_handle;
        let (tx, rx) = async_channel::bounded::<Vec<crate::music_library::LibraryTrack>>(1);
        let _ = std::thread::Builder::new()
            .name("saker-lib-scan".into())
            .spawn(move || {
                crate::player::enable_current_thread_eco_qos();
                let tracks = crate::music_library::scan_library_folders(&folders);
                crate::music_library::save_library_cache(&tracks);
                let _ = tx.try_send(tracks);
            });
        cx.spawn(async move |this, cx| {
            if let Ok(tracks) = rx.recv().await {
                let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                    let count = tracks.len();
                    view.library_tracks = tracks;
                    view.library_scanning = false;
                    let msg = match view.config.lang() {
                        UiLang::ZhCn => format!("闪电曲库已索引 {count} 首音乐"),
                        UiLang::En => format!("Indexed {count} music tracks"),
                    };
                    view.show_osd(icons::MUSIC, msg, cx);
                    cx.notify();
                })
                .await;
            }
        })
        .detach();
    }

    fn pick_library_folder(win_handle: AnyWindowHandle, lang: UiLang, cx: &mut Context<Self>) {
        let title = lang
            .tr("添加本地或 NAS 音乐目录", "Add Local or NAS Music Folder")
            .to_string();
        let (tx, rx) = async_channel::bounded::<Option<String>>(1);
        let _ = std::thread::Builder::new()
            .name("saker-lib-folder".into())
            .spawn(move || {
                let picked = rfd::FileDialog::new()
                    .set_title(&title)
                    .pick_folder()
                    .map(|p| p.to_string_lossy().into_owned());
                let _ = tx.try_send(picked);
            });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(folder)) = rx.recv().await {
                let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                    if !view
                        .config
                        .library_folders
                        .iter()
                        .any(|f| f.eq_ignore_ascii_case(&folder))
                    {
                        view.config.library_folders.push(folder);
                        save_config(&view.config);
                    }
                    view.start_library_scan(cx);
                    cx.notify();
                })
                .await;
            }
        })
        .detach();
    }

    fn refresh_synced_lyrics(&mut self, audio_path: &str, embedded: &str) {
        if self.lyrics_loaded_path == audio_path && !self.synced_lyrics.is_empty() {
            return;
        }
        self.lyrics_loaded_path = audio_path.to_string();
        self.synced_lyrics = crate::lyrics::SyncedLyrics::load_for_track(audio_path, embedded);
    }

    fn open_autoeq_dialog(win_handle: AnyWindowHandle, lang: UiLang, cx: &mut Context<Self>) {
        let title = lang
            .tr(
                "导入 AutoEQ / EqualizerAPO 耳机校准 (.txt)",
                "Import AutoEQ / EqualizerAPO Profile (.txt)",
            )
            .to_string();
        let (tx, rx) = async_channel::bounded::<Option<(String, String)>>(1);
        let _ = std::thread::Builder::new()
            .name("saker-autoeq-picker".into())
            .spawn(move || {
                let picked = rfd::FileDialog::new()
                    .set_title(&title)
                    .add_filter("AutoEQ / EqualizerAPO", &["txt"])
                    .pick_file()
                    .and_then(|p| {
                        let name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("AutoEQ")
                            .to_string();
                        std::fs::read(&p)
                            .ok()
                            .map(|b| (name, crate::cue_sheet::decode_text_auto(&b)))
                    });
                let _ = tx.try_send(picked);
            });
        cx.spawn(async move |this, cx| {
            if let Ok(Some((name, text))) = rx.recv().await {
                let _ = cx
                    .update_window(win_handle, |_, _, cx| {
                        let _ =
                            this.update(cx, |view, cx| {
                                match crate::audio_dsp::parse_autoeq_txt(&text, &name) {
                                    Ok(peq_cfg) => {
                                        view.config.peq = peq_cfg.clone();
                                        save_config(&view.config);
                                        if let Some(eng) = view.engine() {
                                            eng.update_audio_dsp(
                                                view.config.replay_gain,
                                                peq_cfg,
                                                view.config.crossfeed,
                                            );
                                        }
                                        view.show_osd(
                                            icons::AUDIO_LINES,
                                            format!("AutoEQ: {name}"),
                                            cx,
                                        );
                                        cx.notify();
                                    }
                                    Err(err) => {
                                        view.show_osd(icons::CLOSE, err, cx);
                                    }
                                }
                            });
                    })
                    .ok();
            }
        })
        .detach();
    }

    fn play_playlist_delta(&mut self, delta: isize, cx: &mut Context<Self>) {
        // CUE Sheet virtual track navigation: jump directly to previous/next CDDA index!
        if let Some(ref cue) = self.active_cue
            && cue.tracks.len() > 1
            && let Some(eng) = self.engine()
        {
            let pos = self.snapshot.position;
            let cur_idx = cue
                .tracks
                .partition_point(|t| t.start_secs <= pos + 0.5)
                .saturating_sub(1);
            let target_idx = if delta < 0 {
                cur_idx.saturating_sub(1)
            } else {
                (cur_idx + 1).min(cue.tracks.len() - 1)
            };
            let target = &cue.tracks[target_idx];
            eng.seek_exact(target.start_secs);
            self.show_osd(
                icons::MUSIC,
                format!("{:02}. {}", target.number, target.title),
                cx,
            );
            cx.notify();
            return;
        }
        // Standard player UX: pressing Previous after 3.5s restarts the current song at 0:00!
        if delta < 0
            && self.snapshot.is_audio_only
            && !self.music_ended_idle
            && self.snapshot.position > 3.5
        {
            if let Some(eng) = self.engine() {
                eng.seek_exact(0.0);
                self.snapshot.position = 0.0;
                cx.notify();
            }
            return;
        }
        if self.playlist.len() <= 1 {
            if self.music_ended_idle {
                self.play_playlist_index(0, false, cx);
            } else if let Some(eng) = self.engine() {
                eng.seek_exact(0.0);
                self.snapshot.position = 0.0;
                cx.notify();
            }
            return;
        }
        let next = if delta > 0 && self.snapshot.is_audio_only && self.music_shuffle {
            self.pick_shuffle_index()
        } else {
            let len = self.playlist.len() as isize;
            if self.music_repeat || !self.snapshot.is_audio_only {
                (self.playlist_index as isize + delta).rem_euclid(len) as usize
            } else {
                (self.playlist_index as isize + delta).clamp(0, len - 1) as usize
            }
        };
        self.play_playlist_index(next, false, cx);
    }

    fn show_osd(
        &mut self,
        icon_path: &'static str,
        msg: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.osd = Some(OsdMessage {
            icon_path,
            text: msg.into(),
            bar_ratio: None,
            shown_at: Instant::now(),
        });
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();
    }

    fn show_osd_bar(
        &mut self,
        icon_path: &'static str,
        msg: impl Into<String>,
        ratio: f32,
        cx: &mut Context<Self>,
    ) {
        self.osd = Some(OsdMessage {
            icon_path,
            text: msg.into(),
            bar_ratio: Some(ratio.clamp(0.0, 1.0)),
            shown_at: Instant::now(),
        });
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();
    }

    fn wake_chrome(&mut self, cx: &mut Context<Self>) {
        self.last_activity = Instant::now();
        if !self.show_chrome {
            self.show_chrome = true;
            self.sync_subtitle_margin();
            let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
            cx.notify();
        }
    }

    fn toggle_popover(&mut self, target: ActivePopover, cx: &mut Context<Self>) {
        if self.active_popover == target {
            self.active_popover = ActivePopover::None;
        } else {
            if target == ActivePopover::Settings {
                self.settings_tab = SettingsTab::General;
            }
            self.active_popover = target;
            if target == ActivePopover::Tracks
                && let Some(eng) = self.engine()
            {
                self.tracks = eng.query_tracks();
            }
            self.wake_chrome(cx);
        }
        self.sync_subtitle_margin();
        cx.notify();
    }

    fn open_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.settings_tab = tab;
        self.active_popover = ActivePopover::Settings;
        self.wake_chrome(cx);
        self.sync_subtitle_margin();
        cx.notify();
    }

    fn set_active_sub_cues(&mut self, cues: Vec<crate::rust_subtitle::ActiveSubtitleCue>) {
        self.active_sub_cues = cues;
        self.sub_layout_cache.rebuild_from(&self.active_sub_cues);
    }

    fn clear_active_sub_cues(&mut self) {
        self.active_sub_cues.clear();
        self.sub_layout_cache.clear();
    }

    fn set_chapters(&mut self, chapters: Vec<ChapterItem>) {
        self.chapter_suffixes = chapters
            .iter()
            .map(|c| SharedString::from(format!("· {}", c.title)))
            .collect();
        self.chapters = chapters;
    }

    fn trigger_update_check(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.update_state,
            UpdateUiState::Checking
                | UpdateUiState::Downloading { .. }
                | UpdateUiState::Verifying { .. }
                | UpdateUiState::Installing { .. }
        ) {
            return;
        }
        self.update_state = UpdateUiState::Checking;
        self.update_scan_started_at = Some(Instant::now());
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();

        let (tx, rx) = async_channel::bounded::<UpdateCheckResult>(1);
        let spawned = std::thread::Builder::new()
            .name("saker-update-check".into())
            .spawn(move || {
                let res = check_github_updates_blocking();
                let _ = tx.send_blocking(res);
            });

        if spawned.is_err() {
            self.update_state = UpdateUiState::Offline("Thread spawn error".into());
            cx.notify();
            return;
        }

        let win_handle = self.win_handle;
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                    view.update_scan_started_at = None;
                    view.update_state = match result {
                        UpdateCheckResult::UpToDate(v) => UpdateUiState::UpToDate(v),
                        UpdateCheckResult::Available(avail) => UpdateUiState::Available(avail),
                        UpdateCheckResult::Offline(err) => UpdateUiState::Offline(err),
                    };
                    cx.notify();
                })
                .await;
            }
        })
        .detach();
    }

    fn trigger_update_install(&mut self, avail: AvailableUpdate, cx: &mut Context<Self>) {
        if !avail.supports_in_app_self_update() {
            open_external_url(&avail.release_url);
            return;
        }
        if matches!(
            self.update_state,
            UpdateUiState::Downloading { .. }
                | UpdateUiState::Verifying { .. }
                | UpdateUiState::Installing { .. }
        ) {
            return;
        }
        let ver = avail.version.clone();
        self.update_state = UpdateUiState::Downloading {
            version: ver.clone(),
            downloaded: 0,
            total: None,
        };
        self.update_scan_started_at = Some(Instant::now());
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();

        let (tx, rx) = async_channel::bounded::<UpdateDownloadEvent>(32);
        let spawned = std::thread::Builder::new()
            .name("saker-update-dl".into())
            .spawn(move || {
                download_and_verify_update_blocking(&avail, |ev| {
                    let _ = tx.send_blocking(ev);
                });
            });

        if spawned.is_err() {
            self.update_scan_started_at = None;
            self.update_state = UpdateUiState::Offline("Download thread error".into());
            cx.notify();
            return;
        }

        let win_handle = self.win_handle;
        cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                let mut should_quit = false;
                let ver_clone = ver.clone();
                let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                    match ev {
                        UpdateDownloadEvent::Downloading { downloaded, total } => {
                            view.update_state = UpdateUiState::Downloading {
                                version: ver_clone,
                                downloaded,
                                total,
                            };
                        }
                        UpdateDownloadEvent::Verifying => {
                            view.update_scan_started_at = Some(Instant::now());
                            view.update_state = UpdateUiState::Verifying { version: ver_clone };
                        }
                        UpdateDownloadEvent::ReadyToInstall(path) => {
                            view.update_scan_started_at = None;
                            match launch_silent_installer(&path) {
                                Ok(()) => {
                                    view.update_state =
                                        UpdateUiState::Installing { version: ver_clone };
                                    should_quit = true;
                                }
                                Err(err) => {
                                    view.update_state = UpdateUiState::Offline(err);
                                }
                            }
                        }
                        UpdateDownloadEvent::Failed(err) => {
                            view.update_scan_started_at = None;
                            view.update_state = UpdateUiState::Offline(err);
                        }
                    }
                    cx.notify();
                })
                .await;

                if should_quit {
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                        view.save_current_progress();
                        if let Some(hwnd) = view.gpui_hwnd {
                            hide_hwnd_and_quit(hwnd);
                        }
                        cx.quit();
                    })
                    .await;
                    break;
                }
            }
        })
        .detach();
    }

    fn open_url_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(clip) = read_clipboard_trimmed(cx)
            && (is_remote_url(&clip) || clip.starts_with("\\\\"))
            && self.url_input.is_empty()
        {
            self.url_input = clip;
        }
        self.active_popover = ActivePopover::OpenUrl;
        self.wake_chrome(cx);
        cx.notify();
    }

    fn submit_url_dialog(&mut self, cx: &mut Context<Self>) {
        let target = self.url_input.trim().trim_matches('"').to_string();
        if target.is_empty() {
            let msg = self.config.lang().tr(
                "请输入或粘贴有效的视频/音频链接",
                "Please enter or paste a valid media URL",
            );
            self.show_osd(icons::CLOSE, msg, cx);
            return;
        }
        self.active_popover = ActivePopover::None;
        self.url_input.clear();
        self.open_media_path(&target, true, true, cx);
    }

    fn toggle_drawer(&mut self, cx: &mut Context<Self>) {
        self.drawer_open = !self.drawer_open;
        if self.drawer_open {
            self.active_popover = ActivePopover::None;
            if let Some(eng) = self.engine() {
                self.set_chapters(eng.query_chapters());
            }
            self.wake_chrome(cx);
        }
        self.sync_subtitle_margin();
        cx.notify();
    }

    fn toggle_pip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot.is_audio_only || !self.snapshot.has_media {
            return;
        }
        let next_pip = !self.is_pip;
        let was_fullscreen = next_pip && window.is_fullscreen();
        if was_fullscreen {
            // Exit GPUI fullscreen first so `WindowsWindowState::is_fullscreen()` clears and
            // `WS_THICKFRAME` / `WM_NCHITTEST` (`WindowControlArea::Drag`) are restored for PiP!
            window.toggle_fullscreen();
        }
        self.is_pip = next_pip;
        self.active_popover = ActivePopover::None;
        self.drawer_open = false;
        if let Some(host) = self.video_host() {
            let apply_pip = host.deferred_pip_setter();
            let win_handle = self.win_handle;
            cx.spawn(async move |this, cx| {
                if was_fullscreen {
                    cx.background_executor()
                        .timer(Duration::from_millis(32))
                        .await;
                }
                apply_pip(next_pip);
                let _ = update_view_safe(win_handle, &this, cx, |_, cx| {
                    cx.notify();
                })
                .await;
            })
            .detach();
        }
        let lang = self.config.lang();
        self.show_osd(
            if self.is_pip {
                icons::PIP_ENTER
            } else {
                icons::PIP_EXIT
            },
            if self.is_pip {
                lang.tr("画中画", "Picture in Picture")
            } else {
                lang.tr("主窗口", "Main Window")
            },
            cx,
        );
    }

    /// Spawns `rfd::FileDialog` on a fresh dedicated OS STA thread!
    /// Never runs on GPUI's MTA `background_executor` (which caused `RPC_E_CHANGED_MODE` silent failures!).
    fn open_file_dialog(win_handle: AnyWindowHandle, lang: UiLang, cx: &mut Context<Self>) {
        if FILE_DIALOG_OPEN.swap(true, Ordering::SeqCst) {
            return;
        }
        let title = lang.tr("打开媒体 — Saker", "Open Media — Saker");
        let filter_media = lang.tr("视频与音频", "Video & Audio");
        let filter_all = lang.tr("所有文件", "All Files");
        let (tx, rx) = async_channel::bounded::<Option<PathBuf>>(1);
        let spawned = std::thread::Builder::new()
            .name("saker-sta-open-dialog".into())
            .spawn(move || {
                let picked = rfd::FileDialog::new()
                    .set_title(title)
                    .add_filter(
                        filter_media,
                        &[
                            "mp4", "mkv", "avi", "mov", "webm", "flv", "wmv", "m4v", "ts", "m2ts",
                            "mpg", "mpeg", "mp3", "flac", "wav", "aac", "ogg", "opus", "m4a",
                            "alac", "ape", "wma",
                        ],
                    )
                    .add_filter(filter_all, &["*"])
                    .pick_file();
                FILE_DIALOG_OPEN.store(false, Ordering::SeqCst);
                let _ = tx.send_blocking(picked);
            });

        if spawned.is_err() {
            FILE_DIALOG_OPEN.store(false, Ordering::SeqCst);
            return;
        }

        cx.spawn(async move |this, cx| {
            if let Ok(Some(path)) = rx.recv().await {
                let path_str = path.to_string_lossy().into_owned();
                let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                    view.open_media_path(&path_str, true, true, cx);
                })
                .await;
            }
        })
        .detach();
    }

    fn add_files_to_queue_dialog(
        win_handle: AnyWindowHandle,
        lang: UiLang,
        cx: &mut Context<Self>,
    ) {
        if FILE_DIALOG_OPEN.swap(true, Ordering::SeqCst) {
            return;
        }
        let title = lang.tr("添加到播放列表 — Saker", "Add to Playlist — Saker");
        let filter_media = lang.tr("视频与音频", "Video & Audio");
        let (tx, rx) = async_channel::bounded::<Option<Vec<PathBuf>>>(1);
        let spawned = std::thread::Builder::new()
            .name("saker-sta-queue-dialog".into())
            .spawn(move || {
                let picked = rfd::FileDialog::new()
                    .set_title(title)
                    .add_filter(
                        filter_media,
                        &[
                            "mp4", "mkv", "avi", "mov", "webm", "m4v", "ts", "m2ts", "mp3", "flac",
                            "wav", "m4a", "aac", "ogg", "opus",
                        ],
                    )
                    .pick_files();
                FILE_DIALOG_OPEN.store(false, Ordering::SeqCst);
                let _ = tx.send_blocking(picked);
            });

        if spawned.is_err() {
            FILE_DIALOG_OPEN.store(false, Ordering::SeqCst);
            return;
        }

        cx.spawn(async move |this, cx| {
            if let Ok(Some(files)) = rx.recv().await {
                let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                    let count = files.len();
                    for p in files {
                        let s = p.to_string_lossy().into_owned();
                        if !view.playlist.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
                            view.playlist.push(s);
                        }
                    }
                    let msg = match view.config.lang() {
                        UiLang::ZhCn => format!("已添加 {count} 项"),
                        UiLang::En => format!("Added {count} items"),
                    };
                    view.show_osd(icons::PLUS, msg, cx);
                })
                .await;
            }
        })
        .detach();
    }

    fn paste_or_open_url(&mut self, cx: &mut Context<Self>) {
        if let Some(clip) = read_clipboard_trimmed(cx)
            && (is_remote_url(&clip) || clip.starts_with("\\\\") || Path::new(&clip).exists())
        {
            self.open_media_path(&clip, true, true, cx);
            return;
        }
        self.open_url_dialog(cx);
    }

    /// Attaches an external subtitle or external dubbed audio file onto the currently playing video,
    /// seamlessly hot-switching from `RustVideo` to full-compat `MpvEngine` at the live timestamp if needed.
    fn attach_external_track_file(
        &mut self,
        file_path: &Path,
        is_audio_track: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(engine) = self.engine() else {
            return;
        };
        let s = file_path.to_string_lossy().into_owned();
        let needs_mpv_switch = matches!(engine, MediaBackend::RustVideo(_))
            && !self.snapshot.file_path.is_empty()
            && (is_audio_track || !crate::rust_subtitle::is_native_text_subtitle_path(&s));
        let active_engine = if needs_mpv_switch {
            let cur_media = self.snapshot.file_path.to_string();
            let cur_pos = self.snapshot.position;
            drop(engine);
            if let Some(mpv_eng) = self.ensure_engine_for_path_inner(&cur_media, true) {
                if let Some(host) = self.video_host() {
                    host.set_visible(true);
                }
                mpv_eng.load_file(&cur_media, Some(cur_pos));
                Some(mpv_eng)
            } else {
                None
            }
        } else {
            Some(engine)
        };
        if let Some(eng) = active_engine {
            if is_audio_track {
                eng.add_audio_track(&s);
            } else {
                let _ = eng.add_subtitle(&s);
                let (cg, tg) = eng.subtitle_state_gens();
                self.last_sub_cue_gen = cg;
                self.last_sub_tracks_gen = tg;
                self.set_active_sub_cues(eng.active_subtitle_cues());
            }
            self.tracks = eng.query_tracks();
            let name = file_path
                .file_name()
                .map_or_else(|| s.clone(), |n| n.to_string_lossy().into_owned());
            let (ic, prefix) = if is_audio_track {
                (
                    icons::AUDIO_LINES,
                    self.config.lang().tr("已加载音轨：", "Loaded audio: "),
                )
            } else {
                (
                    icons::SUBTITLES,
                    self.config.lang().tr("已加载字幕：", "Loaded subtitle: "),
                )
            };
            self.show_osd(ic, format!("{prefix}{name}"), cx);
        }
    }

    /// Opens a dedicated OS STA file picker to load an external subtitle (`.srt/.ass/...`) or
    /// external dubbed audio track (`.mka/.ac3/.dts/.flac/...`) into the active video session.
    fn open_external_track_dialog(
        win_handle: AnyWindowHandle,
        lang: UiLang,
        is_audio_track: bool,
        cx: &mut Context<Self>,
    ) {
        if FILE_DIALOG_OPEN.swap(true, Ordering::SeqCst) {
            return;
        }
        let title = if is_audio_track {
            lang.tr("加载外挂音轨 — Saker", "Load External Audio Track — Saker")
        } else {
            lang.tr("加载外挂字幕 — Saker", "Load External Subtitle — Saker")
        };
        let filter_lbl = if is_audio_track {
            lang.tr("音轨文件", "Audio Track Files")
        } else {
            lang.tr("字幕文件", "Subtitle Files")
        };
        let filter_all = lang.tr("所有文件", "All Files");
        let (tx, rx) = async_channel::bounded::<Option<PathBuf>>(1);
        let spawned = std::thread::Builder::new()
            .name("saker-sta-track-dialog".into())
            .spawn(move || {
                let exts: &[&str] = if is_audio_track {
                    &[
                        "mka", "ac3", "eac3", "dts", "thd", "flac", "aac", "m4a", "mp3", "opus",
                        "ogg", "wav",
                    ]
                } else {
                    &["ass", "ssa", "srt", "vtt", "sub", "idx", "sup"]
                };
                let picked = rfd::FileDialog::new()
                    .set_title(title)
                    .add_filter(filter_lbl, exts)
                    .add_filter(filter_all, &["*"])
                    .pick_file();
                FILE_DIALOG_OPEN.store(false, Ordering::SeqCst);
                let _ = tx.send_blocking(picked);
            });
        if spawned.is_err() {
            FILE_DIALOG_OPEN.store(false, Ordering::SeqCst);
            return;
        }
        cx.spawn(async move |this, cx| {
            if let Ok(Some(picked)) = rx.recv().await {
                let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                    view.attach_external_track_file(&picked, is_audio_track, cx);
                })
                .await;
            }
        })
        .detach();
    }

    fn handle_drop(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        const EXT_DUB_AUDIO_EXTS: &[&str] = &["mka", "dts", "ac3", "eac3", "thd"];
        let mut dropped_media: Vec<String> = Vec::new();
        for p in paths.paths() {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map_or_default(str::to_ascii_lowercase);
            if SUB_EXTS.contains(&ext.as_str()) {
                self.attach_external_track_file(p, false, cx);
            } else if self.snapshot.has_media
                && !self.snapshot.is_audio_only
                && EXT_DUB_AUDIO_EXTS.contains(&ext.as_str())
            {
                self.attach_external_track_file(p, true, cx);
            } else {
                dropped_media.push(p.to_string_lossy().into_owned());
            }
        }
        if dropped_media.len() == 1 {
            self.open_media_path(&dropped_media[0], true, true, cx);
        } else if dropped_media.len() > 1 {
            let first = dropped_media[0].clone();
            self.playlist = dropped_media;
            self.playlist_index = 0;
            self.open_media_path_ext(&first, true, true, false, cx);
        }
    }

    fn toggle_stats_for_nerds(&mut self, cx: &mut Context<Self>) {
        if !self.snapshot.has_media {
            return;
        }
        self.show_stats = !self.show_stats;
        if self.show_stats {
            if let Some(eng) = self.engine() {
                eng.refresh_detailed_stats(&mut self.snapshot);
            }
            let mut scratch = [0.0_f32; 64];
            if self.bitrate_history.copy_chronological(&mut scratch) == 0
                && self.snapshot.total_bitrate_kbps > 0.0
            {
                for _ in 0..8 {
                    self.bitrate_history
                        .push(self.snapshot.total_bitrate_kbps as f32);
                }
            }
            if self.buffer_history.copy_chronological(&mut scratch) == 0
                && self.snapshot.cache_ahead_secs > 0.0
            {
                for _ in 0..8 {
                    self.buffer_history
                        .push(self.snapshot.cache_ahead_secs as f32);
                }
            }
            self.read_history.push(self.snapshot.read_speed_kbs as f32);
            let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        }
        cx.notify();
    }

    fn video_osc_width(&self, win_w: f32) -> f32 {
        if self.is_pip {
            (win_w - 24.0).max(200.0)
        } else {
            (win_w - 28.0).clamp(280.0, VIDEO_OSC_MAX_W)
        }
    }

    fn video_side_cluster_width(dock_w: f32) -> f32 {
        if dock_w < 460.0 { 112.0 } else { 146.0 }
    }

    /// Triggers a 2.6s transient optical telemetry toast (`HW+`, `HDR10`, `HQ`) in the Video Top Bar
    /// that smoothly dissolves away so the cinema title bar stays uncluttered during viewing.
    fn flash_top_badges(&mut self) {
        self.top_badges_until = Some(Instant::now() + Duration::from_millis(2600));
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
    }

    fn transient_badge_alpha(&self) -> f32 {
        let Some(until) = self.top_badges_until else {
            return 0.0;
        };
        let now = Instant::now();
        if now >= until {
            return 0.0;
        }
        let rem_ms = until.duration_since(now).as_secs_f32() * 1000.0;
        (rem_ms / 420.0).clamp(0.0, 1.0)
    }

    fn target_video_chrome_alpha(&self) -> f32 {
        if self.show_chrome
            || self.snapshot.is_paused
            || self.drawer_open
            || self.active_popover != ActivePopover::None
        {
            1.0
        } else {
            0.0
        }
    }

    fn has_active_motion(&self) -> bool {
        let now = Instant::now();
        let target_chrome = self.target_video_chrome_alpha();
        if self.snapshot.has_media
            && !self.snapshot.is_audio_only
            && (self.chrome_alpha - target_chrome).abs() > 0.006
        {
            return true;
        }
        let target_focus = if self.music_album_focus { 1.0 } else { 0.0 };
        if self.snapshot.is_audio_only && (self.album_focus_t - target_focus).abs() > 0.006 {
            return true;
        }
        let target_pause_scale = if self.snapshot.is_paused { 0.935 } else { 1.0 };
        if self.snapshot.is_audio_only
            && (self.music_pause_scale - target_pause_scale).abs() > 0.004
        {
            return true;
        }
        if let Some(target_r) = self.seek_drag_ratio.or(self.seek_hover_ratio)
            && self
                .thumb_smooth_ratio
                .is_none_or(|cur| (cur - target_r).abs() > 0.003)
        {
            return true;
        }
        if self
            .play_pulse_at
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(220))
        {
            return true;
        }
        if self
            .boot_flash_at
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(220))
        {
            return true;
        }
        if self.seek_drag_vel.abs() > 0.015 {
            return true;
        }
        if matches!(
            self.update_state,
            UpdateUiState::Checking | UpdateUiState::Verifying { .. }
        ) {
            return true;
        }
        if self
            .chevron_pulse
            .is_some_and(|(_, t)| now.duration_since(t) < Duration::from_millis(230))
        {
            return true;
        }
        if let Some(until) = self.top_badges_until
            && until <= now + Duration::from_millis(450)
        {
            return true;
        }
        false
    }

    /// Advances all active UI micro-animations by one 60Hz exponential-ease frame, returning `true`
    /// if any visual value changed. Immediately settles to `0` wakeups/sec once targets converge.
    fn step_ui_motion(&mut self) -> bool {
        let now = Instant::now();
        let mut changed = false;

        let target_chrome = self.target_video_chrome_alpha();
        if (self.chrome_alpha - target_chrome).abs() > 0.006 {
            self.chrome_alpha += (target_chrome - self.chrome_alpha) * 0.28;
            if (self.chrome_alpha - target_chrome).abs() <= 0.008 {
                self.chrome_alpha = target_chrome;
            }
            changed = true;
        } else if (self.chrome_alpha - target_chrome).abs() > 0.0 {
            self.chrome_alpha = target_chrome;
            changed = true;
        }

        let target_focus = if self.music_album_focus { 1.0 } else { 0.0 };
        if (self.album_focus_t - target_focus).abs() > 0.006 {
            self.album_focus_t += (target_focus - self.album_focus_t) * 0.26;
            if (self.album_focus_t - target_focus).abs() <= 0.008 {
                self.album_focus_t = target_focus;
            }
            changed = true;
        } else if (self.album_focus_t - target_focus).abs() > 0.0 {
            self.album_focus_t = target_focus;
            changed = true;
        }

        let target_pause_scale = if self.snapshot.is_paused { 0.935 } else { 1.0 };
        if (self.music_pause_scale - target_pause_scale).abs() > 0.004 {
            self.music_pause_scale += (target_pause_scale - self.music_pause_scale) * 0.24;
            if (self.music_pause_scale - target_pause_scale).abs() <= 0.005 {
                self.music_pause_scale = target_pause_scale;
            }
            changed = true;
        }

        if let Some(target_r) = self.seek_drag_ratio.or(self.seek_hover_ratio) {
            let next_r = match self.thumb_smooth_ratio {
                Some(cur) if (cur - target_r).abs() > 0.003 => cur + (target_r - cur) * 0.38,
                _ => target_r,
            };
            if self
                .thumb_smooth_ratio
                .is_none_or(|c| (c - next_r).abs() > 0.001)
            {
                self.thumb_smooth_ratio = Some(next_r);
                changed = true;
            }
        } else if self.thumb_smooth_ratio.take().is_some() {
            changed = true;
        }

        if let Some(t) = self.play_pulse_at {
            if now.duration_since(t) >= Duration::from_millis(220) {
                self.play_pulse_at = None;
            }
            changed = true;
        }

        if let Some(t) = self.boot_flash_at {
            if now.duration_since(t) >= Duration::from_millis(220) {
                self.boot_flash_at = None;
            }
            changed = true;
        }

        if self.seek_drag_vel.abs() > 0.015 {
            self.seek_drag_vel *= 0.62;
            if self.seek_drag_vel.abs() <= 0.015 {
                self.seek_drag_vel = 0.0;
            }
            changed = true;
        }

        if matches!(
            self.update_state,
            UpdateUiState::Checking | UpdateUiState::Verifying { .. }
        ) {
            changed = true;
        }

        if let Some((_, t)) = self.chevron_pulse {
            if now.duration_since(t) >= Duration::from_millis(230) {
                self.chevron_pulse = None;
            }
            changed = true;
        }

        if let Some(until) = self.top_badges_until {
            if now >= until {
                self.top_badges_until = None;
                changed = true;
            } else if until <= now + Duration::from_millis(450) {
                changed = true;
            }
        }

        changed
    }

    fn hero_play_spring_scale(&self) -> f32 {
        let Some(t) = self.play_pulse_at else {
            return 1.0;
        };
        // Scheme A: 95ms crisp Mach optical-shutter snap (zero sluggish bounce!)
        let p = (t.elapsed().as_secs_f32() / 0.095).clamp(0.0, 1.0);
        if p < 0.45 {
            1.0 - 0.12 * (p / 0.45)
        } else {
            0.88 + 0.12 * ((p - 0.45) / 0.55)
        }
    }

    /// Expanding 1.5px amber optical-shutter ring (`(ring_diameter, alpha)` for `0..220ms`).
    fn hero_play_shutter_ring(&self, base_sz: f32) -> Option<(f32, f32)> {
        let t = self.play_pulse_at?;
        let p = (t.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
        if p >= 1.0 {
            return None;
        }
        let ease = 1.0 - (1.0 - p).powi(3);
        let ring_sz = base_sz * (0.94 + 0.40 * ease);
        let alpha = (1.0 - ease) * 0.85;
        Some((ring_sz, alpha))
    }

    fn chevron_nudge_dx(&self, dir: i8) -> f32 {
        let Some((active_dir, t)) = self.chevron_pulse else {
            return 0.0;
        };
        if active_dir != dir {
            return 0.0;
        }
        let p = (t.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
        let wave = (p * std::f32::consts::PI).sin();
        f32::from(dir) * 4.2 * wave
    }

    fn handle_forward_tap(&mut self, cx: &mut Context<Self>) {
        self.chevron_pulse = Some((1, Instant::now()));
        let now = Instant::now();
        let rapid = self
            .last_fwd_tap
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(950));
        self.last_fwd_tap = Some(now);

        let Some(eng) = self.engine() else {
            return;
        };
        let sp = self.snapshot.speed;
        let lang = self.config.lang();

        if !rapid && (sp - 1.0).abs() < 0.03 {
            eng.seek_relative(10.0);
            self.show_osd(icons::FORWARD, lang.tr("快进 +10 秒", "Forward +10 s"), cx);
        } else {
            let next = if sp < 0.97 {
                1.0
            } else if (sp - 1.0).abs() < 0.06 {
                1.2
            } else if (sp - 1.2).abs() < 0.08 {
                1.5
            } else if (sp - 1.5).abs() < 0.12 {
                2.0
            } else {
                1.0
            };
            eng.set_speed(next);
            self.snapshot.speed = next;
            if (next - 1.0).abs() < 0.01 {
                self.show_osd(
                    icons::FORWARD,
                    lang.tr("倍速 1.0× (正常)", "Speed 1.0× (Normal)"),
                    cx,
                );
            }
        }
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();
    }

    fn handle_rewind_tap(&mut self, cx: &mut Context<Self>) {
        self.chevron_pulse = Some((-1, Instant::now()));
        let now = Instant::now();
        let rapid = self
            .last_rew_tap
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(950));
        self.last_rew_tap = Some(now);

        let Some(eng) = self.engine() else {
            return;
        };
        let sp = self.snapshot.speed;
        let lang = self.config.lang();

        if !rapid && (sp - 1.0).abs() < 0.03 {
            eng.seek_relative(-10.0);
            self.show_osd(icons::REWIND, lang.tr("快退 -10 秒", "Rewind -10 s"), cx);
        } else {
            let next = if sp > 1.8 {
                1.5
            } else if sp > 1.35 {
                1.2
            } else if sp > 1.05 {
                1.0
            } else if (sp - 1.0).abs() < 0.06 {
                0.8
            } else if (sp - 0.8).abs() < 0.08 {
                0.5
            } else {
                1.0
            };
            eng.set_speed(next);
            self.snapshot.speed = next;
            if (next - 1.0).abs() < 0.01 {
                self.show_osd(
                    icons::REWIND,
                    lang.tr("倍速 1.0× (正常)", "Speed 1.0× (Normal)"),
                    cx,
                );
            }
        }
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();
    }

    fn reset_playback_speed(&mut self, cx: &mut Context<Self>) {
        self.hold_boost_prev_speed = None;
        if (self.snapshot.speed - 1.0).abs() > 0.01
            && let Some(eng) = self.engine()
        {
            eng.set_speed(1.0);
            self.snapshot.speed = 1.0;
            let msg = self
                .config
                .lang()
                .tr("倍速 1.0× (正常)", "Speed 1.0× (Normal)");
            self.show_osd(icons::PLAY, msg, cx);
            cx.notify();
        }
    }

    /// Engages temporary Hold-to-Boost fast-forward (`2.5×` default, or `3.5×` if base speed >= `1.9×`).
    /// Releasing the mouse button or `→` key snaps back to the exact prior speed in `0 ms`!
    fn engage_hold_speed_boost(&mut self, cx: &mut Context<Self>) {
        if self.hold_boost_prev_speed.is_some()
            || !self.snapshot.has_media
            || self.snapshot.is_paused
        {
            return;
        }
        let Some(eng) = self.engine() else {
            return;
        };
        let prev = self.snapshot.speed.clamp(0.20, 8.0);
        let boost = if prev >= 1.9 {
            (prev + 1.5).min(8.0)
        } else {
            2.5
        };
        self.hold_boost_prev_speed = Some(prev);
        self.hold_boost_active_speed = boost;
        eng.set_speed(boost);
        self.snapshot.speed = boost;
        cx.notify();
    }

    fn release_hold_speed_boost(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prev) = self.hold_boost_prev_speed.take() else {
            return false;
        };
        if let Some(eng) = self.engine() {
            eng.set_speed(prev);
            self.snapshot.speed = prev;
        }
        cx.notify();
        true
    }

    fn render_hero_play_button(
        &self,
        id: &'static str,
        base_sz: f32,
        icon_sz: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let spring = self.hero_play_spring_scale();
        let sz = (base_sz * spring).round();
        let ic_sz = (icon_sz * spring).round();
        let is_paused = self.snapshot.is_paused;
        let ring = self.hero_play_shutter_ring(base_sz);

        div()
            .relative()
            .w(px(base_sz + 6.0))
            .h(px(base_sz + 6.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .when_some(ring, |wrap, (ring_sz, ring_alpha)| {
                let offset = ((base_sz + 6.0) - ring_sz) * 0.5;
                wrap.child(
                    div()
                        .absolute()
                        .left(px(offset))
                        .top(px(offset))
                        .w(px(ring_sz))
                        .h(px(ring_sz))
                        .rounded(px(ring_sz * 0.5))
                        .border_1()
                        .border_color(rgba(0xFFB5_47FF))
                        .opacity(ring_alpha),
                )
            })
            .child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .w(px(sz))
                    .h(px(sz))
                    .rounded(px(sz * 0.5))
                    .bg(rgb(ACCENT_AMBER))
                    .hover(|st| st.bg(rgb(0xFFC46B)))
                    .border_1()
                    .border_color(rgba(0xFFE2_A8B8))
                    .shadow(subtle_shadow())
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(is_paused, |b| b.pl(px(1.5)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.toggle_play_or_replay(cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(icon(
                        if is_paused { icons::PLAY } else { icons::PAUSE },
                        ic_sz,
                        rgb(ACCENT_INK),
                    )),
            )
    }

    fn render_speed_transport_button(
        &self,
        id: &'static str,
        is_forward: bool,
        btn_h: f32,
        icon_sz: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sp = self.snapshot.speed;
        let active_speed = ((is_forward && sp > 1.03) || (!is_forward && sp < 0.97)).then_some(sp);
        let dx = self.chevron_nudge_dx(if is_forward { 1 } else { -1 });
        let glyph = if is_forward {
            icons::FORWARD
        } else {
            icons::REWIND
        };

        div()
            .id(id)
            .cursor_pointer()
            .h(px(btn_h))
            .when(active_speed.is_none(), |b| b.w(px(btn_h)))
            .when(active_speed.is_some(), |b| {
                b.px(px(6.5))
                    .bg(rgba(0xFFB5_4726))
                    .border_1()
                    .border_color(rgba(0xFFB5_478C))
            })
            .rounded(px(8.0))
            .hover(|st| st.bg(rgba(0xFFFF_FF18)))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.5))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if is_forward {
                        this.handle_forward_tap(cx);
                    } else {
                        this.handle_rewind_tap(cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.reset_playback_speed(cx);
                    cx.stop_propagation();
                }),
            )
            .when_some(active_speed, |el, val| {
                let label = format_speed_shared(val);
                el.when(!is_forward, |r| {
                    r.child(icon(icons::REWIND, 11.0, rgb(ACCENT_AMBER)))
                })
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(ACCENT_AMBER))
                        .child(label),
                )
                .when(is_forward, |r| {
                    r.child(icon(icons::FORWARD, 11.0, rgb(ACCENT_AMBER)))
                })
            })
            .when(active_speed.is_none(), |el| {
                el.child(
                    div()
                        .ml(px(dx))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(glyph, icon_sz, rgba(0xFFFF_FFE6))),
                )
            })
    }

    /// Exact pixel-accurate seekbar ratio for BOTH Video OSC and Responsive Music Mode.
    fn seek_ratio_from_window_x(&self, win_w: f32, win_h: f32, mouse_x: f32) -> f32 {
        if self.snapshot.is_audio_only {
            let ml = MusicLayout::compute(win_w, win_h);
            let col_left = (win_w - ml.col_w) * 0.5;
            let track_left = col_left + ml.time_col_w + MUSIC_SEEK_GAP;
            let track_w = (ml.col_w - (ml.time_col_w + MUSIC_SEEK_GAP) * 2.0).max(1.0);
            ((mouse_x - track_left) / track_w).clamp(0.0, 1.0)
        } else {
            let dock_w = self.video_osc_width(win_w);
            let dock_left = (win_w - dock_w) * 0.5;
            let side = if self.is_pip {
                1.0 + 12.0
            } else {
                1.0 + VIDEO_OSC_PAD_X + VIDEO_TIME_COL_W + VIDEO_SEEK_GAP
            };
            let track_left = dock_left + side;
            let track_w = (dock_w - side * 2.0).max(1.0);
            ((mouse_x - track_left) / track_w).clamp(0.0, 1.0)
        }
    }

    /// Prevents post-drag seekbar backward snap while `libmpv` asynchronously finishes `hr-seek`
    /// from the preceding GOP keyframe up to the exact target timestamp.
    fn apply_seek_settle_guard(&mut self) {
        let duration = self.snapshot.duration;
        if self.is_dragging_seek
            && let Some(rel) = self.seek_drag_ratio
            && duration > 0.1
        {
            self.snapshot.position = (f64::from(rel) * duration).clamp(0.0, duration);
            return;
        }
        self.snapshot.position = settle_seek_position(
            self.snapshot.position,
            duration,
            self.snapshot.is_paused,
            &mut self.seek_settle_target,
            Instant::now(),
        );
    }

    /// Starts seekbar scrubbing with instant 1:1 thumb placement.
    /// - **Video Mode**: Immediately dispatches fast IDR preview frame seek.
    /// - **Music Mode**: Pins thumb & timecode at 240Hz without double-seeking on `MouseDown`+`MouseUp`
    ///   or flooding Bluetooth A2DP buffers with stale intermediate drag fragments; commits a single
    ///   `< 12 ms` cut cleanly in `finish_seek_drag` on mouse release!
    fn begin_seek_drag(&mut self, rel: f32, cx: &mut Context<Self>) {
        let clamped = rel.clamp(0.0, 1.0);
        self.is_dragging_seek = true;
        self.seek_drag_ratio = Some(clamped);
        self.seek_hover_ratio = Some(clamped);
        self.seek_settle_target = None;
        self.thumbnailer.cancel_hover();
        let duration = self.snapshot.duration;
        if duration > 0.1 {
            let target = (f64::from(clamped) * duration).clamp(0.0, duration);
            self.snapshot.position = target;
            self.last_scrub_dispatch = Instant::now();
            self.last_scrub_secs = target;
            if !self.snapshot.is_audio_only
                && let Some(eng) = self.engine()
            {
                eng.hot()
                    .position_bits
                    .store(target.to_bits(), Ordering::Relaxed);
                eng.seek_fast(target);
            }
        }
        self.wake_chrome(cx);
        cx.notify();
    }

    /// Updates seekbar thumb at full 120Hz/240Hz display rate while feeding our single-slot
    /// lock-free video seek mailbox at up to ~165 Hz (`6ms`) for Video Mode.
    fn update_seek_drag(&mut self, rel: f32, cx: &mut Context<Self>) {
        let clamped = rel.clamp(0.0, 1.0);
        if let Some(prev) = self.seek_drag_ratio {
            let delta = clamped - prev;
            if delta.abs() > 0.001 {
                self.seek_drag_vel = (delta * 26.0).clamp(-1.0, 1.0);
            }
        }
        self.seek_drag_ratio = Some(clamped);
        self.seek_hover_ratio = Some(clamped);
        let duration = self.snapshot.duration;
        if duration > 0.1 {
            let target = (f64::from(clamped) * duration).clamp(0.0, duration);
            self.snapshot.position = target;
            if !self.snapshot.is_audio_only
                && self.last_scrub_dispatch.elapsed() >= Duration::from_millis(6)
                && (target - self.last_scrub_secs).abs() >= 0.02
            {
                self.last_scrub_dispatch = Instant::now();
                self.last_scrub_secs = target;
                if let Some(eng) = self.engine() {
                    eng.hot()
                        .position_bits
                        .store(target.to_bits(), Ordering::Relaxed);
                    eng.seek_fast(target);
                }
            }
        }
        self.last_activity = Instant::now();
        cx.notify();
    }

    /// Commits the exact final timestamp on mouse release with optimistic position pinning so
    /// the progress bar never twitches backward to an earlier GOP keyframe.
    fn finish_seek_drag(&mut self, cx: &mut Context<Self>) {
        self.is_dragging_seek = false;
        self.thumbnailer.cancel_hover();
        self.post_seek_quiet_until = Some(Instant::now() + Duration::from_millis(2200));
        if let Some(rel) = self.seek_drag_ratio.take() {
            let duration = self.snapshot.duration;
            if duration > 0.1 {
                let target = (f64::from(rel.clamp(0.0, 1.0)) * duration).clamp(0.0, duration);
                self.snapshot.position = target;
                self.last_scrub_secs = target;
                self.seek_settle_target = Some((target, Instant::now()));
                if let Some(eng) = self.engine() {
                    eng.hot()
                        .position_bits
                        .store(target.to_bits(), Ordering::Relaxed);
                    eng.seek_exact(target);
                }
            }
        }
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();
    }

    /// Exact pixel-accurate volume slider ratio (`0.0..1.0` -> `0%..100%`) for click-to-jump AND drag!
    fn volume_ratio_from_window_x(&self, win_w: f32, win_h: f32, mouse_x: f32) -> f32 {
        if self.snapshot.is_audio_only {
            let ml = MusicLayout::compute(win_w, win_h);
            let col_left = (win_w - ml.col_w) * 0.5;
            let track_left = col_left + ml.time_col_w + MUSIC_SEEK_GAP;
            let track_w = (ml.col_w - (ml.time_col_w + MUSIC_SEEK_GAP) * 2.0).max(1.0);
            ((mouse_x - track_left) / track_w).clamp(0.0, 1.0)
        } else {
            let dock_w = self.video_osc_width(win_w);
            let side_w = Self::video_side_cluster_width(dock_w);
            let dock_left = (win_w - dock_w) * 0.5;
            let track_left = dock_left + 1.0 + VIDEO_OSC_PAD_X + 32.0 + 6.0;
            let track_w = (side_w - 32.0 - 6.0).max(24.0);
            ((mouse_x - track_left) / track_w).clamp(0.0, 1.0)
        }
    }

    fn apply_volume_from_mouse_x(
        &mut self,
        win_w: f32,
        win_h: f32,
        mouse_x: f32,
        cx: &mut Context<Self>,
    ) {
        let ratio = self.volume_ratio_from_window_x(win_w, win_h, mouse_x);
        let next = (f64::from(ratio) * 100.0).round().clamp(0.0, 100.0);
        if let Some(eng) = self.engine() {
            eng.set_volume(next);
        }
        self.snapshot.volume = next;
        self.snapshot.is_muted = false;
        if self.snapshot.is_audio_only {
            cx.notify();
        } else {
            self.show_osd_bar(
                volume_icon_for(false, next),
                format!("{} {next:.0}%", self.config.lang().tr("音量", "Volume")),
                ratio,
                cx,
            );
        }
    }

    fn chapter_title_at(&self, secs: f64) -> Option<&str> {
        let mut found: Option<&str> = None;
        for ch in &self.chapters {
            if ch.time_secs <= secs + 0.5 {
                found = Some(ch.title.as_str());
            } else {
                break;
            }
        }
        found
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;
        let alt = ev.keystroke.modifiers.alt;
        let shift = ev.keystroke.modifiers.shift;

        // Intercept keyboard input cleanly while the Lightning Music Library (`Ctrl+K`) is focused!
        if self.active_popover == ActivePopover::Library {
            match key {
                "escape" => {
                    self.active_popover = ActivePopover::None;
                    cx.notify();
                }
                "enter" => {
                    if let Some(first) = crate::music_library::search_tracks(
                        &self.library_tracks,
                        &self.library_query,
                        1,
                    )
                    .first()
                    {
                        let p = first.path.clone();
                        self.active_popover = ActivePopover::None;
                        self.open_media_path(&p, false, true, cx);
                    }
                }
                "backspace" => {
                    self.library_query.pop();
                    cx.notify();
                }
                "space" => {
                    self.library_query.push(' ');
                    cx.notify();
                }
                "k" if ctrl => {
                    self.active_popover = ActivePopover::None;
                    cx.notify();
                }
                "v" if ctrl => {
                    if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.library_query.push_str(clip.trim());
                        cx.notify();
                    }
                }
                _ if !ctrl && !alt => {
                    if let Some(ref ch) = ev.keystroke.key_char
                        && !ch.chars().any(char::is_control)
                    {
                        self.library_query.push_str(ch);
                        cx.notify();
                    } else if key.chars().count() == 1 {
                        self.library_query.push_str(key);
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }

        // Intercept keyboard input cleanly while the Open URL Modal is focused!
        if self.active_popover == ActivePopover::OpenUrl {
            match key {
                "escape" => {
                    self.active_popover = ActivePopover::None;
                    cx.notify();
                }
                "enter" => self.submit_url_dialog(cx),
                "backspace" | "a" | "u" if ctrl => {
                    self.url_input.clear();
                    cx.notify();
                }
                "backspace" => {
                    let _ = self.url_input.pop();
                    cx.notify();
                }
                "v" if ctrl => {
                    if let Some(clip) = read_clipboard_trimmed(cx) {
                        if is_remote_url(&clip)
                            || clip.starts_with("\\\\")
                            || self.url_input == clip
                        {
                            self.url_input = clip;
                        } else {
                            self.url_input.push_str(&clip);
                        }
                        cx.notify();
                    }
                }
                "c" if ctrl => {
                    if !self.url_input.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(self.url_input.clone()));
                    }
                }
                "space" => {
                    self.url_input.push(' ');
                    cx.notify();
                }
                _ if !ctrl && !alt => {
                    if let Some(ref ch) = ev.keystroke.key_char
                        && !ch.chars().any(char::is_control)
                    {
                        self.url_input.push_str(ch);
                        cx.notify();
                    } else if key.chars().count() == 1 {
                        if shift {
                            self.url_input.push_str(&key.to_ascii_uppercase());
                        } else {
                            self.url_input.push_str(key);
                        }
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }

        let lang = self.config.lang();
        match key {
            "q" if ctrl => self.exit_app(window, cx),
            "f4" if alt => self.exit_app(window, cx),
            "v" if ctrl => self.paste_or_open_url(cx),
            "u" if ctrl => self.open_url_dialog(cx),
            "k" if ctrl => {
                self.library_query.clear();
                self.toggle_popover(ActivePopover::Library, cx);
            }
            "," if ctrl => self.toggle_popover(ActivePopover::Settings, cx),
            "o" => Self::open_file_dialog(self.win_handle, lang, cx),
            "i" if self.snapshot.has_media => self.toggle_stats_for_nerds(cx),
            "space" => {
                if self.snapshot.has_media {
                    let was_paused = self.snapshot.is_paused;
                    self.toggle_play_or_replay(cx);
                    let (ic, label) = if was_paused {
                        (icons::PLAY, lang.tr("播放", "Play"))
                    } else {
                        (icons::PAUSE, lang.tr("暂停", "Pause"))
                    };
                    if !self.snapshot.is_audio_only {
                        self.show_osd(ic, label, cx);
                    }
                }
            }
            "pageup" if self.snapshot.has_media => {
                self.play_playlist_delta(-1, cx);
            }
            "n" if shift && self.snapshot.has_media && !self.snapshot.is_audio_only => {
                if let Some(eng) = self.engine() {
                    eng.seek_relative(85.0);
                    self.show_osd(icons::NEXT, lang.tr("跳过片头 +85s", "Skip Intro +85s"), cx);
                }
            }
            "0" if ctrl && self.snapshot.has_media && !self.snapshot.is_audio_only => {
                self.video_zoom = 0.0;
                if let Some(eng) = self.engine() {
                    eng.set_video_zoom(0.0);
                }
                self.show_osd(
                    icons::HQ_OPTICAL_ON,
                    lang.tr("画面缩放: 100%", "Video Zoom: 100%"),
                    cx,
                );
                cx.notify();
            }
            "pagedown" | "n" if self.snapshot.has_media && self.playlist.len() > 1 => {
                self.play_playlist_delta(1, cx);
            }
            "left" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                {
                    self.seek_settle_target = None;
                    let delta = if shift { -30.0 } else { -10.0 };
                    eng.seek_relative(delta);
                    if !self.snapshot.is_audio_only {
                        self.show_osd(
                            icons::REWIND,
                            format!("{delta:+.0} {}", lang.tr("秒", "s")),
                            cx,
                        );
                    }
                    self.wake_chrome(cx);
                }
            }
            "right" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                {
                    if shift {
                        self.seek_settle_target = None;
                        eng.seek_relative(30.0);
                        if !self.snapshot.is_audio_only {
                            self.show_osd(
                                icons::FORWARD,
                                format!("+30 {}", lang.tr("秒", "s")),
                                cx,
                            );
                        }
                        self.wake_chrome(cx);
                    } else if ev.is_held {
                        // Windows key-repeat arrived while holding `→`: ensure Hold-to-Boost is active!
                        self.right_arrow_down_seq = None;
                        self.engage_hold_speed_boost(cx);
                    } else if self.hold_boost_prev_speed.is_none() {
                        // Initial `→` press: arm 210ms hold-to-boost timer; quick tap (<210ms) seeks +10s on KeyUp!
                        self.press_seq_counter = self.press_seq_counter.wrapping_add(1);
                        let seq = self.press_seq_counter;
                        self.right_arrow_down_seq = Some(seq);
                        let win_handle = self.win_handle;
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(210))
                                .await;
                            let _ = update_view_safe(win_handle, &this, cx, |view, cx| {
                                if view.right_arrow_down_seq == Some(seq) {
                                    view.right_arrow_down_seq = None;
                                    view.engage_hold_speed_boost(cx);
                                }
                            })
                            .await;
                        })
                        .detach();
                    }
                }
            }
            "up" if alt => {
                if self.snapshot.has_media && !self.snapshot.is_audio_only {
                    let next = (self.config.sub_scale + 0.10).clamp(0.50, 2.00);
                    self.config.sub_scale = (next * 100.0).round() / 100.0;
                    save_config(&self.config);
                    if let Some(eng) = self.engine() {
                        eng.set_sub_scale(self.config.sub_scale);
                    }
                    self.show_osd(
                        icons::SUBTITLES,
                        format!(
                            "{}: {:.0}%",
                            lang.tr("字幕字号", "Subtitle Size"),
                            self.config.sub_scale * 100.0
                        ),
                        cx,
                    );
                    cx.notify();
                }
            }
            "down" if alt => {
                if self.snapshot.has_media && !self.snapshot.is_audio_only {
                    let next = (self.config.sub_scale - 0.10).clamp(0.50, 2.00);
                    self.config.sub_scale = (next * 100.0).round() / 100.0;
                    save_config(&self.config);
                    if let Some(eng) = self.engine() {
                        eng.set_sub_scale(self.config.sub_scale);
                    }
                    self.show_osd(
                        icons::SUBTITLES,
                        format!(
                            "{}: {:.0}%",
                            lang.tr("字幕字号", "Subtitle Size"),
                            self.config.sub_scale * 100.0
                        ),
                        cx,
                    );
                    cx.notify();
                }
            }
            "0" if alt => {
                if self.snapshot.has_media && !self.snapshot.is_audio_only {
                    self.config.sub_scale = 1.0;
                    save_config(&self.config);
                    if let Some(eng) = self.engine() {
                        eng.set_sub_scale(1.0);
                    }
                    self.show_osd(
                        icons::SUBTITLES,
                        lang.tr("字幕字号已重置 (100%)", "Subtitle Size Reset (100%)"),
                        cx,
                    );
                    cx.notify();
                }
            }
            "up" if (alt || shift) && self.snapshot.has_media && !self.snapshot.is_audio_only => {
                let next = (self.config.sub_pos - 2).clamp(50, 120);
                self.config.sub_pos = next;
                save_config(&self.config);
                if let Some(eng) = self.engine() {
                    eng.set_sub_pos(next);
                }
                self.show_osd(
                    icons::SUBTITLES,
                    format!("{}: {next}%", lang.tr("字幕位置", "Sub Position")),
                    cx,
                );
                cx.notify();
            }
            "down" if (alt || shift) && self.snapshot.has_media && !self.snapshot.is_audio_only => {
                let next = (self.config.sub_pos + 2).clamp(50, 120);
                self.config.sub_pos = next;
                save_config(&self.config);
                if let Some(eng) = self.engine() {
                    eng.set_sub_pos(next);
                }
                self.show_osd(
                    icons::SUBTITLES,
                    format!("{}: {next}%", lang.tr("字幕位置", "Sub Position")),
                    cx,
                );
                cx.notify();
            }
            "up" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                {
                    eng.adjust_volume(5.0);
                    let v = eng.hot().volume();
                    self.snapshot.volume = v;
                    self.snapshot.is_muted = false;
                    if !self.snapshot.is_audio_only {
                        self.show_osd_bar(
                            volume_icon_for(false, v),
                            format!("{} {v:.0}%", lang.tr("音量", "Volume")),
                            (v / 100.0) as f32,
                            cx,
                        );
                    }
                    cx.notify();
                }
            }
            "down" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                {
                    eng.adjust_volume(-5.0);
                    let v = eng.hot().volume();
                    self.snapshot.volume = v;
                    if !self.snapshot.is_audio_only {
                        self.show_osd_bar(
                            volume_icon_for(false, v),
                            format!("{} {v:.0}%", lang.tr("音量", "Volume")),
                            (v / 100.0) as f32,
                            cx,
                        );
                    }
                    cx.notify();
                }
            }
            "m" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                {
                    let next_muted = !self.snapshot.is_muted;
                    eng.toggle_mute();
                    self.snapshot.is_muted = next_muted;
                    if self.snapshot.is_audio_only {
                        cx.notify();
                    } else {
                        let (ic, label) = if next_muted {
                            (icons::VOL_MUTE, lang.tr("已静音", "Muted"))
                        } else {
                            (icons::VOL_HIGH, lang.tr("取消静音", "Unmuted"))
                        };
                        self.show_osd(ic, label, cx);
                    }
                }
            }
            "p" => self.toggle_pip(window, cx),
            "l" => {
                if self.snapshot.has_media && !self.snapshot.is_audio_only {
                    self.toggle_drawer(cx);
                }
            }
            "f" | "f11" | "enter" if self.snapshot.has_media => {
                if self.is_pip {
                    self.toggle_pip(window, cx);
                } else {
                    window.toggle_fullscreen();
                    if let Some(host) = self.video_host() {
                        host.sync_now();
                    }
                }
            }
            "escape" => {
                if self.active_popover != ActivePopover::None {
                    self.active_popover = ActivePopover::None;
                    self.sync_subtitle_margin();
                    cx.notify();
                } else if self.drawer_open {
                    self.drawer_open = false;
                    self.sync_subtitle_margin();
                    cx.notify();
                } else if self.show_stats {
                    self.show_stats = false;
                    cx.notify();
                } else if self.snapshot.is_audio_only && self.music_album_focus {
                    self.music_album_focus = false;
                    let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
                    cx.notify();
                } else if self.is_pip {
                    self.toggle_pip(window, cx);
                } else if window.is_fullscreen() {
                    window.toggle_fullscreen();
                    if let Some(host) = self.video_host() {
                        host.sync_now();
                    }
                }
            }
            "[" if ctrl => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                    && let Some(secs) = eng.adjust_audio_delay_ms(-50)
                {
                    self.show_osd(
                        icons::AUDIO_LINES,
                        format!(
                            "{}: {:+.0} ms",
                            lang.tr("音频延迟", "Audio Delay"),
                            secs * 1000.0
                        ),
                        cx,
                    );
                }
            }
            "]" if ctrl => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                    && let Some(secs) = eng.adjust_audio_delay_ms(50)
                {
                    self.show_osd(
                        icons::AUDIO_LINES,
                        format!(
                            "{}: {:+.0} ms",
                            lang.tr("音频延迟", "Audio Delay"),
                            secs * 1000.0
                        ),
                        cx,
                    );
                }
            }
            "\\" if ctrl => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                    && eng.reset_audio_delay()
                {
                    self.show_osd(
                        icons::AUDIO_LINES,
                        lang.tr("音频延迟已重置 (0 ms)", "Audio Delay Reset (0 ms)"),
                        cx,
                    );
                }
            }
            "[" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                {
                    self.hold_boost_prev_speed = None;
                    let cur = self.snapshot.speed;
                    let step = if cur > 3.01 {
                        0.50
                    } else if cur > 0.51 {
                        0.25
                    } else {
                        0.10
                    };
                    let mut next = ((cur - step) * 100.0).round() / 100.0;
                    if (next - 1.0).abs() < 0.06 {
                        next = 1.0;
                    }
                    let next = next.clamp(0.20, 8.0);
                    eng.set_speed(next);
                    self.snapshot.speed = next;
                    self.show_osd(
                        icons::GAUGE,
                        format!("{} {next:.2}×", lang.tr("倍速", "Speed")),
                        cx,
                    );
                }
            }
            "]" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                {
                    self.hold_boost_prev_speed = None;
                    let cur = self.snapshot.speed;
                    let step = if cur >= 3.00 {
                        0.50
                    } else if cur >= 0.50 {
                        0.25
                    } else {
                        0.10
                    };
                    let mut next = ((cur + step) * 100.0).round() / 100.0;
                    if (next - 1.0).abs() < 0.06 {
                        next = 1.0;
                    }
                    let next = next.clamp(0.20, 8.0);
                    eng.set_speed(next);
                    self.snapshot.speed = next;
                    self.show_osd(
                        icons::GAUGE,
                        format!("{} {next:.2}×", lang.tr("倍速", "Speed")),
                        cx,
                    );
                }
            }
            "backspace" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                {
                    self.hold_boost_prev_speed = None;
                    eng.set_speed(1.0);
                    self.snapshot.speed = 1.0;
                    self.show_osd(icons::GAUGE, lang.tr("倍速 1.00×", "Speed 1.00×"), cx);
                }
            }
            "z" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                {
                    if shift {
                        if eng.reset_sub_delay() {
                            self.show_osd(
                                icons::SUBTITLES,
                                lang.tr("字幕延迟已重置 (0.0s)", "Sub Delay Reset (0.0s)"),
                                cx,
                            );
                        }
                    } else if let Some(secs) = eng.adjust_sub_delay_ms(-100) {
                        self.show_osd(
                            icons::SUBTITLES,
                            format!("{}: {secs:+.1}s", lang.tr("字幕延迟", "Sub Delay")),
                            cx,
                        );
                    } else {
                        self.show_osd(
                            icons::SUBTITLES,
                            lang.tr("当前无活动字幕轨", "No active subtitle track"),
                            cx,
                        );
                    }
                }
            }
            "x" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                {
                    if let Some(secs) = eng.adjust_sub_delay_ms(100) {
                        self.show_osd(
                            icons::SUBTITLES,
                            format!("{}: {secs:+.1}s", lang.tr("字幕延迟", "Sub Delay")),
                            cx,
                        );
                    } else {
                        self.show_osd(
                            icons::SUBTITLES,
                            lang.tr("当前无活动字幕轨", "No active subtitle track"),
                            cx,
                        );
                    }
                }
            }
            "," => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                {
                    eng.step_frame(false);
                    self.show_osd(icons::PREV, lang.tr("上一帧", "Prev Frame"), cx);
                }
            }
            "." => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                {
                    eng.step_frame(true);
                    self.show_osd(icons::NEXT, lang.tr("下一帧", "Next Frame"), cx);
                }
            }
            "a" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                {
                    if ctrl && !self.snapshot.is_audio_only {
                        if eng.reset_audio_delay() {
                            self.show_osd(
                                icons::AUDIO_LINES,
                                lang.tr("音频延迟已重置 (0 ms)", "Audio Delay Reset (0 ms)"),
                                cx,
                            );
                        }
                    } else if (shift || alt) && !self.snapshot.is_audio_only {
                        let delta = if shift { 50 } else { -50 };
                        if let Some(secs) = eng.adjust_audio_delay_ms(delta) {
                            self.show_osd(
                                icons::AUDIO_LINES,
                                format!(
                                    "{}: {:+.0} ms",
                                    lang.tr("音频延迟", "Audio Delay"),
                                    secs * 1000.0
                                ),
                                cx,
                            );
                        }
                    } else {
                        let msg = eng.cycle_audio(lang);
                        self.show_osd(icons::AUDIO_LINES, msg, cx);
                    }
                }
            }
            "c" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                    && let Some(mode) = eng.cycle_aspect_mode()
                {
                    let label = match mode {
                        1 => lang.tr("画面比例：16:9", "Aspect: 16:9"),
                        2 => lang.tr("画面比例：铺满去黑边", "Aspect: Fill / Crop"),
                        3 => lang.tr("画面比例：4:3", "Aspect: 4:3"),
                        _ => lang.tr("画面比例：原始自动", "Aspect: Auto"),
                    };
                    self.show_osd(icons::FS_ENTER, label, cx);
                }
            }
            "b" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                {
                    let state = eng.cycle_ab_loop();
                    self.ab_loop_ui = state;
                    let msg = match state {
                        Some((a, None)) => format!(
                            "{} {}",
                            lang.tr("A-B 循环起点 A =", "A-B Loop A ="),
                            format_time(a)
                        ),
                        Some((a, Some(b))) => format!(
                            "{} {} → {}",
                            lang.tr("A-B 循环已开启：", "A-B Loop Active:"),
                            format_time(a),
                            format_time(b)
                        ),
                        None => lang.tr("已关闭 A-B 循环", "A-B Loop Cleared").to_string(),
                    };
                    self.show_osd(icons::REPEAT, msg, cx);
                    cx.notify();
                }
            }
            "v" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                {
                    let msg = eng.cycle_subtitle(lang);
                    self.show_osd(icons::SUBTITLES, msg, cx);
                }
            }
            "s" => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                {
                    let msg = eng.screenshot(lang);
                    self.show_osd(icons::CAPTURE, msg, cx);
                }
            }
            "q" => {
                if let Some(eng) = self.engine() {
                    let hq = eng.toggle_hq_mode();
                    self.config.hq_mode = hq;
                    save_config(&self.config);
                    self.snapshot.hq_mode = hq;
                    self.flash_top_badges();
                    self.show_osd(
                        if hq {
                            icons::HQ_OPTICAL_ON
                        } else {
                            icons::HQ_OPTICAL
                        },
                        if hq {
                            lang.tr("画质：影院 HQ", "Quality: Cinema HQ")
                        } else {
                            lang.tr("画质：极速零拷贝", "Quality: Fast Zero-Copy")
                        },
                        cx,
                    );
                }
            }
            "e" => {
                if let Some(eng) = self.engine() {
                    let ex = eng.toggle_audio_exclusive();
                    self.config.audio_exclusive = ex;
                    save_config(&self.config);
                    self.snapshot.audio_exclusive = ex;
                    self.show_osd(
                        icons::AUDIO_LINES,
                        if ex {
                            lang.tr("WASAPI 独占", "WASAPI Exclusive")
                        } else {
                            lang.tr("WASAPI 共享", "WASAPI Shared")
                        },
                        cx,
                    );
                }
            }
            "r" if shift => {
                if let Some(eng) = self.engine()
                    && self.snapshot.has_media
                    && !self.snapshot.is_audio_only
                    && let Some(deg) = eng.rotate_90_cw()
                {
                    self.show_osd(
                        icons::REPEAT,
                        format!("{} {deg}°", lang.tr("画面旋转", "Rotation")),
                        cx,
                    );
                }
            }
            "r" => {
                if let Some(eng) = self.engine() {
                    let dr = eng.toggle_display_resample();
                    self.config.display_resample = dr;
                    save_config(&self.config);
                    self.snapshot.display_resample = dr;
                    self.show_osd(
                        icons::GAUGE,
                        if dr {
                            lang.tr("高刷锁帧：Display-Resample", "Sync: Display-Resample")
                        } else {
                            lang.tr("帧同步：Audio Clock", "Sync: Audio Clock")
                        },
                        cx,
                    );
                }
            }
            _ => {}
        }
    }

    fn handle_key_up(&mut self, ev: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.active_popover == ActivePopover::OpenUrl {
            return;
        }
        if ev.keystroke.key.as_str() == "right" {
            let was_quick_tap = self.right_arrow_down_seq.take().is_some();
            if self.release_hold_speed_boost(cx) {
                return;
            }
            if was_quick_tap
                && !ev.keystroke.modifiers.shift
                && let Some(eng) = self.engine()
                && self.snapshot.has_media
            {
                self.seek_settle_target = None;
                eng.seek_relative(10.0);
                if !self.snapshot.is_audio_only {
                    let lang = self.config.lang();
                    self.show_osd(icons::FORWARD, format!("+10 {}", lang.tr("秒", "s")), cx);
                }
                self.wake_chrome(cx);
            }
        }
    }

    // =========================================================================
    // Shared Win11 Caption Cluster (Subtle Settings Gear + Min / Max-Restore / Close)
    // =========================================================================
    fn render_caption_buttons(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_max = self.is_window_maximized(window) || window.is_fullscreen();
        let settings_open = self.active_popover == ActivePopover::Settings;
        let library_open = self.active_popover == ActivePopover::Library;
        let is_pip = self.is_pip;

        div()
            .h_full()
            .flex()
            .items_center()
            .when(!is_pip, |row| {
                row.child(
                    div()
                        .id("win-library-btn")
                        .occlude()
                        .cursor_pointer()
                        .w(px(36.0))
                        .h(px(36.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|st| st.bg(rgba(0xFFFF_FF14)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.library_query.clear();
                                this.toggle_popover(ActivePopover::Library, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .child(icon(
                            icons::MUSIC,
                            13.0,
                            if library_open {
                                rgb(ACCENT_AMBER)
                            } else {
                                rgb(TEXT_MUTED)
                            },
                        )),
                )
                .child(
                    div()
                        .id("win-settings-btn")
                        .occlude()
                        .cursor_pointer()
                        .w(px(36.0))
                        .h(px(36.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|st| st.bg(rgba(0xFFFF_FF14)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_popover(ActivePopover::Settings, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .child(icon(
                            icons::SETTINGS,
                            13.0,
                            if settings_open {
                                rgb(ACCENT_AMBER)
                            } else {
                                rgb(TEXT_MUTED)
                            },
                        )),
                )
                .child(
                    div()
                        .id("win-min-btn")
                        .occlude()
                        .cursor_pointer()
                        .w(px(44.0))
                        .h(px(36.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.minimize_window();
                            cx.stop_propagation();
                        })
                        .child(icon(icons::WIN_MIN, 11.0, rgba(0xFFFF_FFD9))),
                )
                .child(
                    div()
                        .id("win-max-btn")
                        .occlude()
                        .cursor_pointer()
                        .w(px(44.0))
                        .h(px(36.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.is_pip {
                                    this.toggle_pip(window, cx);
                                } else if window.is_fullscreen() {
                                    window.toggle_fullscreen();
                                } else if let Some(hwnd) = this.gpui_hwnd {
                                    // Run `ShowWindow(SW_MAXIMIZE / SW_RESTORE)` AFTER `on_mouse_down`
                                    // releases its `Window` lease so GPUI's `on_resize` -> `bounds_changed`
                                    // updates DirectX viewport & hitboxes to full screen immediately!
                                    let win_handle = this.win_handle;
                                    cx.spawn(async move |this, cx| {
                                        toggle_maximize_hwnd(hwnd);
                                        let _ =
                                            update_view_safe(win_handle, &this, cx, |view, cx| {
                                                if let Some(h) = view.video_host() {
                                                    h.sync_now();
                                                }
                                                cx.notify();
                                            })
                                            .await;
                                    })
                                    .detach();
                                } else {
                                    window.zoom_window();
                                }
                                cx.stop_propagation();
                            }),
                        )
                        .child(icon(
                            if is_max {
                                icons::WIN_RESTORE
                            } else {
                                icons::WIN_MAX
                            },
                            11.0,
                            rgba(0xFFFF_FFD9),
                        )),
                )
            })
            .child(
                div()
                    .id("win-close-btn")
                    .occlude()
                    .cursor_pointer()
                    .w(px(44.0))
                    .h(px(36.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|st| st.bg(rgb(0xC42B1C)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.exit_app(window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(icon(icons::WIN_CLOSE, 11.0, rgba(0xFFFF_FFE6))),
            )
    }

    // =========================================================================
    // Page 1: IINA-Minimal Saker Welcome Window (Responsive down to 480x360)
    // =========================================================================
    fn render_welcome(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width);
        let win_h = f32::from(vp.height);
        let compact = win_w < 580.0 || win_h < 430.0;
        let pad_x = if win_w < 560.0 { 24.0 } else { 40.0 };
        let pad_top = if win_h > 620.0 {
            ((win_h - 520.0) * 0.22).clamp(8.0, 88.0)
        } else if compact {
            4.0
        } else {
            8.0
        };
        let tile_sz = if compact { 58.0 } else { 72.0 };
        let mark_sz = if compact { 36.0 } else { 46.0 };

        let lang = self.config.lang();
        let resume_entry = self.history.first().cloned();
        let recent_list: Vec<WatchHistoryEntry> = self.history.iter().skip(1).cloned().collect();
        let err = self.init_error.clone();
        let hovered_idx = self.hovered_recent;

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgb(SURFACE_SLATE), 0.0),
                linear_color_stop(rgb(SURFACE_OBSIDIAN), 1.0),
            ))
            // Minimal Titlebar: inset drag spacer by 5px top/left so Win11 edge/corner resize works natively!
            .child(
                div()
                    .h(px(36.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .h(px(31.0))
                            .mt(px(5.0))
                            .ml(px(5.0))
                            .window_control_area(WindowControlArea::Drag)
                            .block_mouse_except_scroll(),
                    )
                    .child(self.render_caption_buttons(window, cx)),
            )
            // Main Welcome Content (stays cohesive & centered even when maximized on 4K displays!)
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .max_w(px(740.0))
                    .mx_auto()
                    .overflow_hidden()
                    .px(px(pad_x))
                    .pt(px(pad_top))
                    .pb(px(if compact { 20.0 } else { 30.0 }))
                    .flex()
                    .flex_col()
                    // Element 1 & 2: App Tile + Name/Version | Open... + Open URL...
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(16.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(if compact { 14.0 } else { 18.0 }))
                                    .child(
                                        div()
                                            .w(px(tile_sz))
                                            .h(px(tile_sz))
                                            .flex_shrink_0()
                                            .rounded(px(if compact { 14.0 } else { 18.0 }))
                                            .bg(rgb(SURFACE_OBSIDIAN))
                                            .border_1()
                                            .border_color(rgba(0xFFFF_FF24))
                                            .shadow(subtle_shadow())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                img(ImageSource::Image(self.mark_amber.clone()))
                                                    .w(px(mark_sz))
                                                    .h(px(mark_sz)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .font(self.display_font.clone())
                                                    .text_size(px(if compact { 24.0 } else { 28.0 }))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child("Saker"),
                                            )
                                            .child(
                                                div()
                                                    .id("welcome-about-ver")
                                                    .cursor_pointer()
                                                    .text_size(px(13.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(ACCENT_AMBER)))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.open_settings_tab(
                                                                SettingsTab::About,
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                                    .child(APP_VERSION),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .id("welcome-open-btn")
                                            .cursor_pointer()
                                            .h(px(36.0))
                                            .px(px(16.0))
                                            .rounded(px(999.0))
                                            .bg(rgba(0xFFFF_FF14))
                                            .hover(|s| s.bg(rgba(0xFFFF_FF24)))
                                            .flex()
                                            .items_center()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgba(0xFFFF_FFE6))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    Self::open_file_dialog(
                                                        this.win_handle,
                                                        lang,
                                                        cx,
                                                    );
                                                }),
                                            )
                                            .child(lang.tr("打开…", "Open…")),
                                    )
                                    .child(
                                        div()
                                            .id("welcome-url-btn")
                                            .cursor_pointer()
                                            .h(px(36.0))
                                            .px(px(16.0))
                                            .rounded(px(999.0))
                                            .bg(rgba(0xFFFF_FF14))
                                            .hover(|s| s.bg(rgba(0xFFFF_FF24)))
                                            .flex()
                                            .items_center()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgba(0xFFFF_FFE6))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.open_url_dialog(cx);
                                                }),
                                            )
                                            .child(lang.tr("打开链接…", "Open URL…")),
                                    ),
                            ),
                    )
                    .when_some(err, |el, msg| {
                        el.child(
                            div()
                                .mt(px(12.0))
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(rgba(0xF871_7120))
                                .border_1()
                                .border_color(rgba(0xF871_7155))
                                .text_xs()
                                .text_color(rgb(0xFCA5A5))
                                .child(SharedString::from(msg)),
                        )
                    })
                    // History State (Elements 3 & 4: Resume Row + Clean Recent List)
                    .when_some(resume_entry, |el, resume| {
                        let resume_path = resume.path.clone();
                        let resume_name = resume.display_filename();
                        let resume_time = if resume.position_secs >= 1.0 {
                            format_time(resume.position_secs)
                        } else if resume.duration_secs >= 1.0 {
                            format_time(resume.duration_secs)
                        } else {
                            String::new()
                        };
                        el.child(
                            div()
                                .mt(px(if compact { 18.0 } else { 26.0 }))
                                .flex_1()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .id("welcome-resume-row")
                                        .cursor_pointer()
                                        .h(px(44.0))
                                        .px(px(14.0))
                                        .flex_shrink_0()
                                        .rounded(px(8.0))
                                        .bg(rgb(SURFACE_RESUME))
                                        .border_1()
                                        .border_color(rgb(BORDER_HAIRLINE))
                                        .hover(|s| s.bg(rgb(SURFACE_RESUME_HOVER)))
                                        .flex()
                                        .items_center()
                                        .gap(px(11.0))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.open_media_path(&resume_path, true, true, cx);
                                            }),
                                        )
                                        .child(icon(icons::HISTORY, 16.0, rgb(ACCENT_AMBER)))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(px(14.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(lang.tr("继续播放", "Resume")),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .truncate()
                                                .text_size(px(14.0))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(SharedString::from(resume_name)),
                                        )
                                        .when(!resume_time.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_size(px(13.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(SharedString::from(resume_time)),
                                            )
                                        }),
                                )
                                // Scrollable Recent Files List
                                .child(
                                    div()
                                        .id("welcome-recent-scroll")
                                        .mt(px(8.0))
                                        .flex_1()
                                        .overflow_y_scroll()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .children(recent_list.into_iter().enumerate().map(
                                            |(i, item)| {
                                                let item_path = item.path.clone();
                                                let del_path = item.path.clone();
                                                let name = item.display_filename();
                                                let is_audio = item.is_audio();
                                                let ratio = item.progress_ratio();
                                                let is_hovered = hovered_idx == Some(i);
                                                let meta = if item.duration_secs > 1.0
                                                    && item.position_secs >= 3.0
                                                {
                                                    let rem = (item.duration_secs
                                                        - item.position_secs)
                                                        .max(0.0);
                                                    match lang {
                                                        UiLang::ZhCn => {
                                                            format!("剩余 {}", format_time(rem))
                                                        }
                                                        UiLang::En => {
                                                            format!("{} left", format_time(rem))
                                                        }
                                                    }
                                                } else if item.duration_secs > 1.0 {
                                                    format_time(item.duration_secs)
                                                } else {
                                                    String::new()
                                                };
                                                div()
                                                    .id(("recent-row", i))
                                                    .cursor_pointer()
                                                    .h(px(36.0))
                                                    .px(px(14.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(8.0))
                                                    .hover(|s| s.bg(rgba(0xFFFF_FF0E)))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(12.0))
                                                    .on_hover(cx.listener(
                                                        move |this, hovered: &bool, _, cx| {
                                                            if *hovered {
                                                                this.hovered_recent = Some(i);
                                                            } else if this.hovered_recent == Some(i)
                                                            {
                                                                this.hovered_recent = None;
                                                            }
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.open_media_path(
                                                                &item_path, true, true, cx,
                                                            );
                                                        }),
                                                    )
                                                    .child(icon(
                                                        if is_audio {
                                                            icons::MUSIC
                                                        } else {
                                                            icons::FILM
                                                        },
                                                        15.0,
                                                        rgb(TEXT_MUTED),
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .truncate()
                                                            .text_size(px(14.0))
                                                            .text_color(rgb(TEXT_LIST))
                                                            .child(SharedString::from(name)),
                                                    )
                                                    .when(is_hovered, |row| {
                                                        row.child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(8.0))
                                                                .flex_shrink_0()
                                                                .when(ratio > 0.005, |m| {
                                                                    m.child(
                                                                        div()
                                                                            .w(px(52.0))
                                                                            .h(px(3.0))
                                                                            .rounded(px(2.0))
                                                                            .bg(rgba(0xFFFF_FF24))
                                                                            .child(
                                                                                div()
                                                                                    .h_full()
                                                                                    .w(gpui::relative(
                                                                                        ratio,
                                                                                    ))
                                                                                    .rounded(px(
                                                                                        2.0,
                                                                                    ))
                                                                                    .bg(rgb(
                                                                                        ACCENT_AMBER,
                                                                                    )),
                                                                            ),
                                                                    )
                                                                })
                                                                .when(!meta.is_empty(), |m| {
                                                                    m.child(
                                                                        div()
                                                                            .text_size(px(12.0))
                                                                            .text_color(rgb(
                                                                                TEXT_MUTED,
                                                                            ))
                                                                            .child(
                                                                                SharedString::from(
                                                                                    meta,
                                                                                ),
                                                                            ),
                                                                    )
                                                                })
                                                                .child(
                                                                    div()
                                                                        .id(("del-recent", i))
                                                                        .w(px(22.0))
                                                                        .h(px(22.0))
                                                                        .rounded(px(5.0))
                                                                        .hover(|s| {
                                                                            s.bg(rgba(0xFFFF_FF1A))
                                                                        })
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .on_mouse_down(
                                                                            MouseButton::Left,
                                                                            cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      _,
                                                                                      cx| {
                                                                                    this.history
                                                                                        .retain(|e| {
                                                                                            !e.path.eq_ignore_ascii_case(&del_path)
                                                                                        });
                                                                                    save_history(
                                                                                        &this.history,
                                                                                    );
                                                                                    cx.stop_propagation();
                                                                                    cx.notify();
                                                                                },
                                                                            ),
                                                                        )
                                                                        .child(icon(
                                                                            icons::CLOSE,
                                                                            11.0,
                                                                            rgb(TEXT_MUTED),
                                                                        )),
                                                                ),
                                                        )
                                                    })
                                            },
                                        )),
                                ),
                        )
                    })
                    // Empty State (First Launch: Responsive Dashed Drop Zone)
                    .when(self.history.is_empty(), |el| {
                        el.child(
                            div()
                                .mt(px(if compact { 16.0 } else { 26.0 }))
                                .flex_1()
                                .min_h(px(120.0))
                                .rounded(px(12.0))
                                .border_1()
                                .border_dashed()
                                .border_color(rgba(0xFFFF_FF1F))
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(10.0))
                                .child(icon(icons::UPLOAD, 28.0, rgba(0xFFFF_FF59)))
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .text_color(rgba(0xFFFF_FFB3))
                                        .child(lang.tr(
                                            "将视频、音频或字幕拖到这里",
                                            "Drop video, audio, or subtitle files here",
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(lang.tr(
                                            "或使用 O 打开文件 · Ctrl+V 粘贴链接",
                                            "Or press O to open file · Ctrl+V to paste URL",
                                        )),
                                ),
                        )
                    }),
            )
    }

    // =========================================================================
    // Page 2A: Video Top Bar (`←` Back OUTSIDE Drag Area so 100% Clickable!)
    // =========================================================================
    fn render_video_top_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snapshot;
        let title = if s.title.is_empty() {
            SharedString::new_static("Saker")
        } else {
            s.title.clone()
        };
        let chapter_suffix = if s.current_chapter >= 0 {
            self.chapter_suffixes
                .get(s.current_chapter as usize)
                .cloned()
        } else {
            None
        };

        let badge_alpha = self.transient_badge_alpha();

        div()
            .absolute()
            .top(px(-10.0 * (1.0 - self.chrome_alpha)))
            .left_0()
            .right_0()
            .h(px(88.0))
            .opacity(self.chrome_alpha)
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgba(0x080A_0FC0), 0.0),
                linear_color_stop(rgba(0x080A_0F00), 1.0),
            ))
            .child(
                div()
                    .h(px(36.0))
                    .pl(px(8.0))
                    .flex()
                    .items_center()
                    // Back button STRICTLY OUTSIDE WindowControlArea::Drag!
                    .child(
                        div()
                            .id("video-back-btn")
                            .occlude()
                            .cursor_pointer()
                            .w(px(30.0))
                            .h(px(30.0))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.return_to_welcome(cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(icon(icons::BACK, 15.0, rgba(0xFFFF_FFE0))),
                    )
                    // Pure Drag Region (inset 5px from top so top-border resize works!)
                    .child(
                        div()
                            .flex_1()
                            .h(px(31.0))
                            .mt(px(5.0))
                            .pl(px(6.0))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .window_control_area(WindowControlArea::Drag)
                            .block_mouse_except_scroll()
                            .child(
                                div()
                                    .max_w(px(420.0))
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgba(0xFFFF_FFE6))
                                    .truncate()
                                    .child(title),
                            )
                            .when_some(chapter_suffix, |row, ch| {
                                row.child(
                                    div()
                                        .max_w(px(220.0))
                                        .text_size(px(12.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .truncate()
                                        .child(ch),
                                )
                            })
                            // Transient 2.6s Optical Telemetry Toast Badges (HW+ · HDR10 · HQ)
                            // Appear ONLY on media load / HQ toggle, then dissolve cleanly to 0% clutter!
                            .when(!self.is_pip && badge_alpha > 0.01, |row| {
                                row.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .opacity(badge_alpha)
                                        .when(self.snapshot.is_zero_copy(), |b| {
                                            b.child(
                                                div()
                                                    .px(px(5.5))
                                                    .h(px(18.0))
                                                    .rounded(px(4.0))
                                                    .bg(rgba(0x0E12_1BD9))
                                                    .border_1()
                                                    .border_color(rgba(0x34D3_9966))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(3.5))
                                                    .text_size(px(10.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(0x34D399))
                                                    .child(icon(
                                                        icons::HW_CHIP,
                                                        11.0,
                                                        rgb(0x34D399),
                                                    ))
                                                    .child("HW+"),
                                            )
                                        })
                                        .when(self.snapshot.is_hdr(), |b| {
                                            b.child(
                                                div()
                                                    .px(px(5.5))
                                                    .h(px(18.0))
                                                    .rounded(px(4.0))
                                                    .bg(rgba(0xFFB5_4722))
                                                    .border_1()
                                                    .border_color(rgba(0xFFB5_4780))
                                                    .flex()
                                                    .items_center()
                                                    .text_size(px(10.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(ACCENT_AMBER))
                                                    .child("HDR10"),
                                            )
                                        })
                                        .when(self.snapshot.hq_mode, |b| {
                                            b.child(
                                                div()
                                                    .px(px(5.5))
                                                    .h(px(18.0))
                                                    .rounded(px(4.0))
                                                    .bg(rgba(0xFFB5_4722))
                                                    .border_1()
                                                    .border_color(rgba(0xFFB5_4780))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(3.0))
                                                    .text_size(px(10.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(ACCENT_AMBER))
                                                    .child(icon(
                                                        icons::HQ_OPTICAL_ON,
                                                        10.5,
                                                        rgb(ACCENT_AMBER),
                                                    ))
                                                    .child("HQ"),
                                            )
                                        }),
                                )
                            }),
                    )
                    // Right: PiP exit pill + Caption cluster (STRICTLY OUTSIDE Drag!)
                    .child(
                        div()
                            .h_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .when(self.is_pip, |el| {
                                el.child(
                                    div()
                                        .id("exit-pip-top-btn")
                                        .occlude()
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .h(px(26.0))
                                        .rounded(px(7.0))
                                        .bg(rgb(ACCENT_AMBER))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(ACCENT_INK))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                this.toggle_pip(window, cx);
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(icon(icons::PIP_EXIT, 12.0, rgb(ACCENT_INK)))
                                        .child(self.config.lang().tr("返回", "Restore")),
                                )
                            })
                            .child(self.render_caption_buttons(window, cx)),
                    ),
            )
    }

    // =========================================================================
    // Page 2B: IINA-Minimal Floating Glass Video OSC (Responsive Centered Capsule)
    // =========================================================================
    fn render_video_osc(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snapshot;
        let duration = s.duration;
        let win_w = f32::from(window.viewport_size().width);
        let dock_w = self.video_osc_width(win_w);
        let side_w = Self::video_side_cluster_width(dock_w);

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
        let cur_str = format_timestamp_shared(display_secs, false, false);
        let rem_str = format_timestamp_shared((duration - display_secs).max(0.0), true, false);
        let vol_ratio = if s.is_muted {
            0.0_f32
        } else {
            (s.volume / 100.0).clamp(0.0, 1.0) as f32
        };
        let is_fs = window.is_fullscreen();
        let hover_ratio = self.seek_hover_ratio;
        let track_thick = self.is_dragging_seek || hover_ratio.is_some();

        let has_active_sub = self.tracks.iter().any(|t| t.kind == "sub" && t.selected);
        let seek_track_w =
            (dock_w - 2.0 * (1.0 + VIDEO_OSC_PAD_X + VIDEO_TIME_COL_W + VIDEO_SEEK_GAP)).max(80.0);

        // Scheme C: Solid Amber Inversion for active secondary buttons (`Subtitles`, `Chapters`, `PiP`, `FS`)
        let ib = |id: &'static str, path: &'static str, sz: f32, active: bool| {
            div()
                .id(id)
                .cursor_pointer()
                .w(px(32.0))
                .h(px(32.0))
                .rounded(px(8.0))
                .when(active, |st| {
                    st.bg(rgb(ACCENT_AMBER)).shadow(subtle_shadow())
                })
                .hover(|st| {
                    if active {
                        st.bg(rgb(0xFFC46B))
                    } else {
                        st.bg(rgba(0xFFFF_FF18))
                    }
                })
                .flex()
                .items_center()
                .justify_center()
                .child(icon(
                    path,
                    sz,
                    if active {
                        rgb(ACCENT_INK)
                    } else {
                        rgba(0xFFFF_FFE0)
                    },
                ))
        };

        div()
            .absolute()
            .bottom(px(-12.0 * (1.0 - self.chrome_alpha)))
            .left_0()
            .right_0()
            .h(px(if self.is_pip { 108.0 } else { 138.0 }))
            .opacity(self.chrome_alpha)
            .flex()
            .items_end()
            .justify_center()
            .pb(px(if self.is_pip { 12.0 } else { 20.0 }))
            .child(
                div()
                    .id("video-osc-capsule")
                    .occlude()
                    .relative()
                    .w(px(dock_w))
                    .px(px(if self.is_pip { 12.0 } else { VIDEO_OSC_PAD_X }))
                    .pt(px(10.0))
                    .pb(px(12.0))
                    .rounded(px(12.0))
                    .bg(rgba(GLASS_OBSIDIAN))
                    .border_1()
                    .border_color(rgba(GLASS_BORDER))
                    .shadow(elevated_shadow())
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when(self.active_popover == ActivePopover::Tracks, |el| {
                        let win_h = f32::from(window.viewport_size().height);
                        el.child(self.render_tracks_popover(dock_w, win_h, cx))
                    })
                    // Row 1: Volume | Rewind · Play/Pause · Forward | Subs · Chapters · PiP · FS
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .when(!self.is_pip, |el| {
                                el.child(
                                    div()
                                        .w(px(side_w))
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            // Scheme C: Red-locked mute button + Amber volume bar
                                            div()
                                                .id("mute-btn")
                                                .cursor_pointer()
                                                .w(px(32.0))
                                                .h(px(32.0))
                                                .rounded(px(8.0))
                                                .border_1()
                                                .border_color(if s.is_muted {
                                                    rgba(0xF871_7173)
                                                } else {
                                                    rgba(0x0000_0000)
                                                })
                                                .when(s.is_muted, |st| st.bg(rgba(0xF871_711F)))
                                                .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(icon(
                                                    volume_icon_for(s.is_muted, s.volume),
                                                    17.0,
                                                    if s.is_muted {
                                                        rgb(0xF87171)
                                                    } else {
                                                        rgba(0xFFFF_FFE0)
                                                    },
                                                ))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        if let Some(eng) = this.engine() {
                                                            eng.toggle_mute();
                                                            this.snapshot.is_muted =
                                                                !this.snapshot.is_muted;
                                                            cx.notify();
                                                        }
                                                        cx.stop_propagation();
                                                    }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("vol-slider")
                                                .cursor_pointer()
                                                .flex_1()
                                                .h(px(20.0))
                                                .flex()
                                                .items_center()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(
                                                        |this, ev: &MouseDownEvent, window, cx| {
                                                            this.is_dragging_volume = true;
                                                            let vp = window.viewport_size();
                                                            this.apply_volume_from_mouse_x(
                                                                f32::from(vp.width),
                                                                f32::from(vp.height),
                                                                f32::from(ev.position.x),
                                                                cx,
                                                            );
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
                                                        .bg(rgba(0xFFFF_FF2E))
                                                        .child(
                                                            div()
                                                                .h_full()
                                                                .w(gpui::relative(vol_ratio))
                                                                .rounded(px(2.0))
                                                                .bg(rgb(ACCENT_AMBER)),
                                                        ),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.0))
                                    .when(!self.is_pip, |row| {
                                        row.child(self.render_speed_transport_button(
                                            "seek-back",
                                            false,
                                            34.0,
                                            17.5,
                                            cx,
                                        ))
                                    })
                                    .child(self.render_hero_play_button("play-btn", 44.0, 21.0, cx))
                                    .when(!self.is_pip, |row| {
                                        row.child(self.render_speed_transport_button(
                                            "seek-fwd", true, 34.0, 17.5, cx,
                                        ))
                                    }),
                            )
                            .when(!self.is_pip, |el| {
                                el.child(
                                    div()
                                        .w(px(side_w))
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .gap(px(2.5))
                                        .child(
                                            ib(
                                                "tracks-btn",
                                                if has_active_sub {
                                                    icons::SUBTITLES_ON
                                                } else {
                                                    icons::SUBTITLES
                                                },
                                                17.0,
                                                self.active_popover == ActivePopover::Tracks
                                                    || has_active_sub,
                                            )
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_popover(ActivePopover::Tracks, cx);
                                                    cx.stop_propagation();
                                                }),
                                            ),
                                        )
                                        .child(
                                            ib(
                                                "osc-drawer-btn",
                                                icons::CHAPTERS,
                                                17.0,
                                                self.drawer_open,
                                            )
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_drawer(cx);
                                                    cx.stop_propagation();
                                                }),
                                            ),
                                        )
                                        .when(dock_w >= 460.0, |r| {
                                            r.child(
                                                ib("pip-btn", icons::PIP_ENTER, 17.0, false)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, window, cx| {
                                                            this.toggle_pip(window, cx);
                                                            cx.stop_propagation();
                                                        }),
                                                    ),
                                            )
                                        })
                                        .child(
                                            ib(
                                                "fs-btn",
                                                if is_fs {
                                                    icons::FS_EXIT
                                                } else {
                                                    icons::FS_ENTER
                                                },
                                                16.5,
                                                is_fs,
                                            )
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, window, cx| {
                                                    window.toggle_fullscreen();
                                                    if let Some(h) = this.video_host() {
                                                        h.sync_now();
                                                    }
                                                    cx.stop_propagation();
                                                }),
                                            ),
                                        ),
                                )
                            }),
                    )
                    // Row 2: Current Time | Amber Seek Track | Remaining Time
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(VIDEO_SEEK_GAP))
                            .text_size(px(12.0))
                            .when(!self.is_pip, |row| {
                                row.child(
                                    div()
                                        .w(px(VIDEO_TIME_COL_W))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .text_color(rgba(0xFFFF_FFE6))
                                        .child(cur_str),
                                )
                            })
                            .child(
                                div()
                                    .id("seekbar-hit")
                                    .relative()
                                    .cursor_pointer()
                                    .flex_1()
                                    .h(px(20.0))
                                    .flex()
                                    .items_center()
                                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                        if !*hovered && !this.is_dragging_seek {
                                            this.seek_hover_ratio = None;
                                            cx.notify();
                                        }
                                    }))
                                    .on_mouse_move(cx.listener(
                                        |this, ev: &MouseMoveEvent, window, cx| {
                                            if this.is_dragging_seek {
                                                return;
                                            }
                                            let vp = window.viewport_size();
                                            let rel = this.seek_ratio_from_window_x(
                                                f32::from(vp.width),
                                                f32::from(vp.height),
                                                f32::from(ev.position.x),
                                            );
                                            this.seek_hover_ratio = Some(rel);
                                            if this.snapshot.duration > 1.0
                                                && let Some(eng) = this.engine()
                                            {
                                                eng.prefetch_gop_at_secs(
                                                    f64::from(rel) * this.snapshot.duration,
                                                );
                                            }
                                            this.wake_chrome(cx);
                                            cx.notify();
                                        },
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                            let vp = window.viewport_size();
                                            let rel = this.seek_ratio_from_window_x(
                                                f32::from(vp.width),
                                                f32::from(vp.height),
                                                f32::from(ev.position.x),
                                            );
                                            this.begin_seek_drag(rel, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .when_some(
                                        hover_ratio.filter(|_| duration > 1.0 && !self.is_pip),
                                        |bar, hr| {
                                            let hover_secs = f64::from(hr) * duration;
                                            let t_str =
                                                format_timestamp_shared(hover_secs, false, false);
                                            let ch = self
                                                .chapter_title_at(hover_secs)
                                                .map(ToString::to_string);
                                            let suppress_thumb_decode = self.is_dragging_seek
                                                || self
                                                    .post_seek_quiet_until
                                                    .is_some_and(|t| Instant::now() < t);
                                            let thumb = if suppress_thumb_decode {
                                                self.thumbnailer
                                                    .lookup_cached_only(hover_secs, duration)
                                            } else {
                                                self.thumbnailer
                                                    .request_and_get(hover_secs, duration)
                                            };

                                            if let Some(frame_img) = thumb {
                                                let smooth_hr =
                                                    self.thumb_smooth_ratio.unwrap_or(hr);
                                                let card_w = 168.0_f32;
                                                let card_left = (smooth_hr * seek_track_w
                                                    - card_w * 0.5)
                                                    .clamp(0.0, (seek_track_w - card_w).max(0.0));
                                                bar.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(-194.0))
                                                        .left(px(card_left))
                                                        .w(px(card_w))
                                                        .p(px(4.0))
                                                        .rounded(px(8.0))
                                                        .bg(rgba(0x0B0E_16F2))
                                                        .border_1()
                                                        .border_color(rgba(0xFFB5_474D))
                                                        .shadow(elevated_shadow())
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .w(px(160.0))
                                                                .h(px(90.0))
                                                                .rounded(px(5.0))
                                                                .overflow_hidden()
                                                                .bg(rgb(CANVAS_VOID))
                                                                .child(
                                                                    img(ImageSource::Render(
                                                                        frame_img,
                                                                    ))
                                                                    .w(px(160.0))
                                                                    .h(px(90.0)),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(3.0))
                                                                .h(px(20.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(6.0))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.5))
                                                                        .font_weight(
                                                                            FontWeight::BOLD,
                                                                        )
                                                                        .text_color(rgb(
                                                                            ACCENT_AMBER,
                                                                        ))
                                                                        .child(t_str),
                                                                )
                                                                .when_some(ch, |row, title| {
                                                                    row.child(
                                                                        div()
                                                                            .flex_1()
                                                                            .truncate()
                                                                            .text_right()
                                                                            .text_size(px(10.5))
                                                                            .text_color(rgba(
                                                                                0xFFFF_FFB3,
                                                                            ))
                                                                            .child(
                                                                                SharedString::from(
                                                                                    title,
                                                                                ),
                                                                            ),
                                                                    )
                                                                }),
                                                        ),
                                                )
                                            } else {
                                                bar.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(-98.0))
                                                        .left(gpui::relative(hr.clamp(0.05, 0.78)))
                                                        .px(px(9.0))
                                                        .h(px(28.0))
                                                        .rounded(px(6.0))
                                                        .bg(rgba(GLASS_OBSIDIAN))
                                                        .border_1()
                                                        .border_color(rgba(GLASS_BORDER))
                                                        .shadow(subtle_shadow())
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(rgb(ACCENT_AMBER))
                                                                .child(t_str),
                                                        )
                                                        .when_some(ch, |tip, title| {
                                                            tip.child(
                                                                div()
                                                                    .max_w(px(140.0))
                                                                    .truncate()
                                                                    .text_size(px(12.0))
                                                                    .text_color(rgba(0xFFFF_FFB3))
                                                                    .child(SharedString::from(
                                                                        title,
                                                                    )),
                                                            )
                                                        }),
                                                )
                                            }
                                        },
                                    )
                                    .child(
                                        div()
                                            .relative()
                                            .w_full()
                                            .h(px(if track_thick { 6.0 } else { 4.0 }))
                                            .rounded(px(3.0))
                                            .bg(rgba(0xFFFF_FF2E))
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(gpui::relative(display_pct))
                                                    .rounded(px(3.0))
                                                    .bg(rgb(ACCENT_AMBER)),
                                            )
                                            // Scheme A: Velocity-scaled amber Mach light-blade trail during fast scrub!
                                            .when(self.seek_drag_vel.abs() > 0.02, |bar| {
                                                let vel = self.seek_drag_vel;
                                                let trail_w = (vel.abs() * 64.0).clamp(8.0, 64.0);
                                                let trail_alpha =
                                                    (vel.abs() * 0.92).clamp(0.15, 0.92);
                                                let left_px = if vel > 0.0 {
                                                    (display_pct * seek_track_w - trail_w).max(0.0)
                                                } else {
                                                    (display_pct * seek_track_w)
                                                        .min((seek_track_w - trail_w).max(0.0))
                                                };
                                                let angle = if vel > 0.0 { 90.0 } else { 270.0 };
                                                bar.child(
                                                    div()
                                                        .absolute()
                                                        .top_0()
                                                        .bottom_0()
                                                        .left(px(left_px))
                                                        .w(px(trail_w))
                                                        .rounded(px(3.0))
                                                        .opacity(trail_alpha)
                                                        .bg(linear_gradient(
                                                            angle,
                                                            linear_color_stop(
                                                                rgba(0xFFD0_7A00),
                                                                0.0,
                                                            ),
                                                            linear_color_stop(
                                                                rgba(0xFFE6_ADFF),
                                                                1.0,
                                                            ),
                                                        )),
                                                )
                                            })
                                            .when(
                                                duration > 1.0 && !self.chapters.is_empty(),
                                                |bar| {
                                                    bar.children(self.chapters.iter().filter_map(
                                                        |c| {
                                                            let r = (c.time_secs / duration) as f32;
                                                            if r > 0.01 && r < 0.99 {
                                                                Some(
                                                                    div()
                                                                        .absolute()
                                                                        .top_0()
                                                                        .bottom_0()
                                                                        .left(gpui::relative(r))
                                                                        .w(px(2.0))
                                                                        .bg(rgba(0x0000_00B3)),
                                                                )
                                                            } else {
                                                                None
                                                            }
                                                        },
                                                    ))
                                                },
                                            )
                                            .when_some(
                                                self.ab_loop_ui.filter(|_| duration > 1.0),
                                                |bar, (a_s, b_opt)| {
                                                    let a_pct =
                                                        ((a_s / duration) as f32).clamp(0.0, 1.0);
                                                    let b_pct = b_opt.map_or(a_pct, |b| {
                                                        ((b / duration) as f32).clamp(a_pct, 1.0)
                                                    });
                                                    bar.when(b_pct > a_pct + 0.002, |el| {
                                                        el.child(
                                                            div()
                                                                .absolute()
                                                                .top(px(-1.0))
                                                                .bottom(px(-1.0))
                                                                .left(gpui::relative(a_pct))
                                                                .w(gpui::relative(b_pct - a_pct))
                                                                .rounded(px(3.0))
                                                                .bg(rgba(0x34D3_9955)),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .top(px(-3.0))
                                                            .bottom(px(-3.0))
                                                            .left(gpui::relative(a_pct))
                                                            .w(px(2.5))
                                                            .rounded(px(1.5))
                                                            .bg(rgb(0x0034_D399)),
                                                    )
                                                    .when(b_opt.is_some(), |el| {
                                                        el.child(
                                                            div()
                                                                .absolute()
                                                                .top(px(-3.0))
                                                                .bottom(px(-3.0))
                                                                .left(gpui::relative(b_pct))
                                                                .w(px(2.5))
                                                                .rounded(px(1.5))
                                                                .bg(rgb(0x0034_D399)),
                                                        )
                                                    })
                                                },
                                            )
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
                                                        .shadow(subtle_shadow()),
                                                )
                                            }),
                                    ),
                            )
                            .when(!self.is_pip, |row| {
                                row.child(
                                    div()
                                        .w(px(VIDEO_TIME_COL_W))
                                        .flex_shrink_0()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(rem_str),
                                )
                            }),
                    ),
            )
    }

    // =========================================================================
    // Page 3: Immersive Centered Saker Music Player (Scales Mini -> 900x560 -> 4K Maximized!)
    // =========================================================================
    fn render_music_view(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width);
        let win_h = f32::from(vp.height);
        let ml = MusicLayout::compute(win_w, win_h);

        let s = &self.snapshot;
        let show_controls = self.show_chrome
            || s.is_paused
            || self.is_dragging_seek
            || self.is_dragging_volume
            || self.active_popover != ActivePopover::None;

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
        let cur_str = format_timestamp_shared(display_secs, false, true);
        let rem_str = format_timestamp_shared((duration - display_secs).max(0.0), true, true);
        let vol_ratio = if s.is_muted {
            0.0_f32
        } else {
            (s.volume / 100.0).clamp(0.0, 1.0) as f32
        };

        let title = if s.title.is_empty() {
            SharedString::new_static("Saker")
        } else {
            s.title.clone()
        };
        let lang = self.config.lang();
        let subtitle: SharedString = match (s.artist.is_empty(), s.album.is_empty()) {
            (false, false) => self.cached_music_subtitle.2.clone(),
            (false, true) => s.artist.clone(),
            (true, false) => s.album.clone(),
            (true, true) => SharedString::new_static(lang.tr("本地音频", "Local Audio")),
        };
        let focus_t = self.album_focus_t;
        let focus_art_max = (win_h - 86.0).min(win_w - 64.0).clamp(160.0, 560.0);
        let base_art_max = ml.art_max + (focus_art_max - ml.art_max) * focus_t;
        let art_sz = (base_art_max * self.music_pause_scale).round();
        let art_radius = ml.art_radius + 6.0 * focus_t;
        let show_art = ml.show_art || focus_t > 0.05;
        let chrome_opacity = (1.0 - focus_t * 1.15).clamp(0.0, 1.0);
        let track_thick = self.is_dragging_seek || self.seek_hover_ratio.is_some();

        // Scheme C: Solid Amber Inversion for active Music controls (`Shuffle`, `Repeat`)
        let ib = |id: &'static str, path: &'static str, sz: f32, active: bool| {
            div()
                .id(id)
                .cursor_pointer()
                .w(px(32.0))
                .h(px(32.0))
                .rounded(px(8.0))
                .when(active, |st| {
                    st.bg(rgb(ACCENT_AMBER)).shadow(subtle_shadow())
                })
                .hover(|st| {
                    if active {
                        st.bg(rgb(0xFFC46B))
                    } else {
                        st.bg(rgba(0xFFFF_FF18))
                    }
                })
                .flex()
                .items_center()
                .justify_center()
                .child(icon(
                    path,
                    sz,
                    if active {
                        rgb(ACCENT_INK)
                    } else {
                        rgba(0xFFFF_FFE0)
                    },
                ))
        };

        div()
            .id("music-root")
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(linear_gradient(
                165.0,
                linear_color_stop(rgb(0x141722), 0.0),
                linear_color_stop(rgb(CANVAS_VOID), 1.0),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if this.active_popover == ActivePopover::ContextMenu {
                        this.active_popover = ActivePopover::None;
                        cx.notify();
                        return;
                    }
                    if this.active_popover == ActivePopover::None {
                        let scale = window.scale_factor();
                        this.canvas_drag = Some(CanvasDragState {
                            anchor_phys_x: (f32::from(ev.position.x) * scale).round() as i32,
                            anchor_phys_y: (f32::from(ev.position.y) * scale).round() as i32,
                            active: false,
                            toggle_pause_on_click: false,
                            press_seq: 0,
                            boost_activated: false,
                        });
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.context_menu_pos = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.active_popover = ActivePopover::ContextMenu;
                    this.wake_chrome(cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            // Fixed 36px Top Row (`←` Back & Win11 Caption Buttons)
            .child(
                div()
                    .h(px(36.0))
                    .w_full()
                    .flex_shrink_0()
                    .pl(px(8.0))
                    .flex()
                    .items_center()
                    .opacity(if show_controls && focus_t < 0.7 {
                        1.0
                    } else if window.is_fullscreen() {
                        0.0
                    } else {
                        0.38
                    })
                    .child(
                        div()
                            .id("music-back-btn")
                            .cursor_pointer()
                            .w(px(30.0))
                            .h(px(30.0))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.return_to_welcome(cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(icon(icons::BACK, 15.0, rgba(0xFFFF_FFE0))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(31.0))
                            .mt(px(5.0))
                            .window_control_area(WindowControlArea::Drag)
                            .block_mouse_except_scroll(),
                    )
                    .child(self.render_caption_buttons(window, cx)),
            )
            // Centered Immersive Stage: Click Album Cover to toggle Pure Album-Centric Minimal Stage!
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .pb(px(ml.stage_pb * (1.0 - focus_t)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .when(show_art, |col| {
                                col.child(
                                    div()
                                        .w(px(base_art_max))
                                        .h(px(base_art_max))
                                        .mb(px(ml.art_mb * (1.0 - focus_t)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            div()
                                                .id("music-album-cover")
                                                .cursor_pointer()
                                                .w(px(art_sz))
                                                .h(px(art_sz))
                                                .rounded(px(art_radius))
                                                .overflow_hidden()
                                                .border_1()
                                                .border_color(if focus_t > 0.5 {
                                                    rgba(0xFFB5_4738)
                                                } else {
                                                    rgba(0xFFFF_FF1A)
                                                })
                                                .shadow(elevated_shadow())
                                                .bg(linear_gradient(
                                                    150.0,
                                                    linear_color_stop(rgb(SURFACE_RESUME), 0.0),
                                                    linear_color_stop(rgb(SURFACE_OBSIDIAN), 1.0),
                                                ))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.music_album_focus =
                                                            !this.music_album_focus;
                                                        let _ = this
                                                            .wake_tx
                                                            .try_send(WakeSignal::StateChanged);
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    }),
                                                )
                                                .when_some(self.album_art.clone(), |box_el, art| {
                                                    box_el.child(
                                                        img(ImageSource::Image(art))
                                                            .size_full()
                                                            .rounded(px(art_radius))
                                                            .object_fit(gpui::ObjectFit::Cover),
                                                    )
                                                })
                                                .when(self.album_art.is_none(), |box_el| {
                                                    box_el.child(icon(
                                                        icons::MUSIC,
                                                        (art_sz * 0.28).clamp(28.0, 112.0),
                                                        rgba(0xFFB5_4766),
                                                    ))
                                                }),
                                        ),
                                )
                            })
                            // Title + Unified Darkroom Optical Control Capsule (dissolves cleanly in Album Focus Mode!)
                            .when(chrome_opacity > 0.01, |col| {
                                let title_box_w = (win_w - 72.0).clamp(ml.col_w, 680.0);
                                col.child(
                                    div()
                                        .opacity(chrome_opacity)
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .child(
                                            div()
                                                .w(px(title_box_w))
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap(px(3.5))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_center()
                                                        .font(self.display_font.clone())
                                                        .text_size(px(ml.title_sz))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .truncate()
                                                        .child(title),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_center()
                                                        .text_size(px(ml.sub_sz))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .truncate()
                                                        .child(subtitle),
                                                ),
                                        )
                                        // Darkroom 120fps Synced Lyrics Stage (`.lrc` + embedded, click any line to seek!)
                                        .when(!self.synced_lyrics.is_empty() && win_h >= 420.0, |box_el| {
                                            let active_idx = self
                                                .synced_lyrics
                                                .active_index(self.snapshot.position);
                                            let cur_i = active_idx.unwrap_or(0);
                                            let prev_line = cur_i
                                                .checked_sub(1)
                                                .and_then(|i| self.synced_lyrics.lines.get(i));
                                            let active_line = self.synced_lyrics.lines.get(cur_i);
                                            let next_line = self.synced_lyrics.lines.get(cur_i + 1);
                                            let mut lyr_col = div()
                                                .mt(px(10.0))
                                                .w(px(title_box_w))
                                                .px(px(12.0))
                                                .py(px(6.0))
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap(px(4.0));
                                            if let Some(pl) = prev_line {
                                                let seek_t = pl.time_secs;
                                                lyr_col = lyr_col.child(
                                                    div()
                                                        .id("lrc-prev")
                                                        .cursor_pointer()
                                                        .w_full()
                                                        .text_center()
                                                        .text_size(px(12.0))
                                                        .text_color(rgba(0x94A3_B880))
                                                        .hover(|st| st.text_color(rgb(TEXT_SECONDARY)))
                                                        .truncate()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Some(eng) = this.engine() {
                                                                    eng.seek_exact(seek_t);
                                                                }
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(pl.text.clone()),
                                                );
                                            }
                                            if let Some(al) = active_line {
                                                let seek_t = al.time_secs;
                                                let is_started = active_idx.is_some();
                                                lyr_col = lyr_col.child(
                                                    div()
                                                        .id("lrc-active")
                                                        .cursor_pointer()
                                                        .w_full()
                                                        .flex()
                                                        .flex_col()
                                                        .items_center()
                                                        .gap(px(2.0))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Some(eng) = this.engine() {
                                                                    eng.seek_exact(seek_t);
                                                                }
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .text_center()
                                                                .text_size(px(14.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(if is_started {
                                                                    rgb(ACCENT_AMBER)
                                                                } else {
                                                                    rgb(TEXT_SECONDARY)
                                                                })
                                                                .truncate()
                                                                .child(al.text.clone()),
                                                        )
                                                        .when_some(
                                                            al.translation.clone(),
                                                            |c, tr| {
                                                                c.child(
                                                                    div()
                                                                        .w_full()
                                                                        .text_center()
                                                                        .text_size(px(11.5))
                                                                        .text_color(rgba(
                                                                            0xE2E8_F0B0,
                                                                        ))
                                                                        .truncate()
                                                                        .child(tr),
                                                                )
                                                            },
                                                        ),
                                                );
                                            }
                                            if let Some(nl) = next_line {
                                                let seek_t = nl.time_secs;
                                                lyr_col = lyr_col.child(
                                                    div()
                                                        .id("lrc-next")
                                                        .cursor_pointer()
                                                        .w_full()
                                                        .text_center()
                                                        .text_size(px(12.0))
                                                        .text_color(rgba(0x94A3_B880))
                                                        .hover(|st| st.text_color(rgb(TEXT_SECONDARY)))
                                                        .truncate()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Some(eng) = this.engine() {
                                                                    eng.seek_exact(seek_t);
                                                                }
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(nl.text.clone()),
                                                );
                                            }
                                            box_el.child(lyr_col)
                                        })
                                        // Optional 120fps Darkroom Amber FFT Spectrum + Stereo VU Meter (`0%` overhead when off!)
                                        .when(self.config.audio_visualizer, |box_el| {
                                            let (bands, vu_l, vu_r) = self.engine().map_or(
                                                ([0.0; crate::audio_dsp::VIS_BANDS], 0.0, 0.0),
                                                |e| e.visualizer_snapshot(),
                                            );
                                            box_el.child(
                                                div()
                                                    .mt(px(8.0))
                                                    .w(px(ml.col_w))
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(5.0))
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .h(px(28.0))
                                                            .px(px(6.0))
                                                            .flex()
                                                            .items_end()
                                                            .justify_between()
                                                            .gap(px(3.0))
                                                            .children(bands.into_iter().map(|v| {
                                                                let h_px = (2.0
                                                                    + v.clamp(0.0, 1.0) * 26.0)
                                                                    .clamp(2.0, 28.0);
                                                                div()
                                                                    .flex_1()
                                                                    .h(px(h_px))
                                                                    .rounded(px(2.0))
                                                                    .bg(if v > 0.72 {
                                                                        rgb(ACCENT_AMBER)
                                                                    } else {
                                                                        rgba(0xFFB5_47B8)
                                                                    })
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .px(px(6.0))
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .h(px(3.0))
                                                                    .rounded(px(2.0))
                                                                    .bg(rgba(0xFFFF_FF14))
                                                                    .child(
                                                                        div()
                                                                            .h_full()
                                                                            .w(gpui::relative(
                                                                                vu_l.clamp(0.0, 1.0),
                                                                            ))
                                                                            .rounded(px(2.0))
                                                                            .bg(rgb(ACCENT_AMBER)),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .h(px(3.0))
                                                                    .rounded(px(2.0))
                                                                    .bg(rgba(0xFFFF_FF14))
                                                                    .child(
                                                                        div()
                                                                            .h_full()
                                                                            .w(gpui::relative(
                                                                                vu_r.clamp(0.0, 1.0),
                                                                            ))
                                                                            .rounded(px(2.0))
                                                                            .bg(rgb(ACCENT_AMBER)),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                        })
                                        // Unified Darkroom Optical Capsule (100% consistent with Video OSC!)
                                        .child(
                                            div()
                                                .mt(px(ml.seek_mt))
                                                .px(px(16.0))
                                                .pt(px(11.0))
                                                .pb(px(11.0))
                                                .rounded(px(12.0))
                                                .bg(rgba(GLASS_OBSIDIAN))
                                                .border_1()
                                                .border_color(rgba(GLASS_BORDER))
                                                .shadow(subtle_shadow())
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .child(
                                                    div()
                                                        .w(px(ml.col_w))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(ml.ctrl_gap.max(7.0)))
                                                        // Row 1: Current Time | Amber Seekbar | Remaining Time
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(MUSIC_SEEK_GAP))
                                                                .text_size(px(ml.time_sz))
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .child(
                                                                    div()
                                                                        .w(px(ml.time_col_w))
                                                                        .flex_shrink_0()
                                                                        .flex()
                                                                        .justify_end()
                                                                        .text_color(rgba(
                                                                            0xFFFF_FFE0,
                                                                        ))
                                                                        .child(cur_str),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id("music-seek-hit")
                                                                        .cursor_pointer()
                                                                        .flex_1()
                                                                        .h(px(20.0))
                                                                        .flex()
                                                                        .items_center()
                                                                        .on_hover(cx.listener(
                                                                            |this,
                                                                             hovered: &bool,
                                                                             _,
                                                                             cx| {
                                                                                if !*hovered
                                                                                    && !this
                                                                                        .is_dragging_seek
                                                                                {
                                                                                    this.seek_hover_ratio =
                                                                                        None;
                                                                                    cx.notify();
                                                                                }
                                                                            },
                                                                        ))
                                                                        .on_mouse_move(cx.listener(
                                                                            |this,
                                                                             ev: &MouseMoveEvent,
                                                                             window,
                                                                             cx| {
                                                                                if this
                                                                                    .is_dragging_seek
                                                                                {
                                                                                    return;
                                                                                }
                                                                                let vp = window
                                                                                    .viewport_size();
                                                                                this.seek_hover_ratio =
                                                                                    Some(
                                                                                        this.seek_ratio_from_window_x(
                                                                                            f32::from(
                                                                                                vp.width,
                                                                                            ),
                                                                                            f32::from(
                                                                                                vp.height,
                                                                                            ),
                                                                                            f32::from(
                                                                                                ev.position
                                                                                                    .x,
                                                                                            ),
                                                                                        ),
                                                                                    );
                                                                                this.wake_chrome(cx);
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .on_mouse_down(
                                                                            MouseButton::Left,
                                                                            cx.listener(
                                                                                |this,
                                                                                 ev: &MouseDownEvent,
                                                                                 window,
                                                                                 cx| {
                                                                                    let vp = window
                                                                                        .viewport_size();
                                                                                    let rel = this
                                                                                        .seek_ratio_from_window_x(
                                                                                            f32::from(
                                                                                                vp.width,
                                                                                            ),
                                                                                            f32::from(
                                                                                                vp.height,
                                                                                            ),
                                                                                            f32::from(
                                                                                                ev.position
                                                                                                    .x,
                                                                                            ),
                                                                                        );
                                                                                    this.begin_seek_drag(
                                                                                        rel, cx,
                                                                                    );
                                                                                    cx.stop_propagation();
                                                                                },
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .relative()
                                                                                .w_full()
                                                                                .h(px(
                                                                                    if track_thick {
                                                                                        5.5
                                                                                    } else {
                                                                                        4.0
                                                                                    },
                                                                                ))
                                                                                .rounded(px(3.0))
                                                                                .bg(rgba(0xFFFF_FF29))
                                                                                .child(
                                                                                    div()
                                                                                        .h_full()
                                                                                        .w(gpui::relative(
                                                                                            display_pct,
                                                                                        ))
                                                                                        .rounded(px(3.0))
                                                                                        .bg(rgb(
                                                                                            ACCENT_AMBER,
                                                                                        )),
                                                                                )
                                                                                .when(
                                                                                    track_thick,
                                                                                    |bar| {
                                                                                        bar.child(
                                                                                            div()
                                                                                                .absolute()
                                                                                                .top(px(
                                                                                                    -3.25,
                                                                                                ))
                                                                                                .left(
                                                                                                    gpui::relative(
                                                                                                        display_pct,
                                                                                                    ),
                                                                                                )
                                                                                                .ml(px(
                                                                                                    -6.0,
                                                                                                ))
                                                                                                .w(px(12.0))
                                                                                                .h(px(12.0))
                                                                                                .rounded(px(
                                                                                                    6.0,
                                                                                                ))
                                                                                                .bg(rgb(
                                                                                                    0xFFFFFF,
                                                                                                ))
                                                                                                .shadow(
                                                                                                    subtle_shadow(),
                                                                                                ),
                                                                                        )
                                                                                    },
                                                                                ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w(px(ml.time_col_w))
                                                                        .flex_shrink_0()
                                                                        .child(rem_str),
                                                                ),
                                                        )
                                                        // Row 2: Unified Transport (Shuffle · Prev · « · Solid Amber Hero Play · » · Next · Repeat)
                                                        .when(show_controls, |capsule| {
                                                            capsule
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .child(
                                                                            ib(
                                                                                "m-shuffle-btn",
                                                                                icons::SHUFFLE,
                                                                                ml.mode_icon_sz,
                                                                                self.music_shuffle,
                                                                            )
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.music_shuffle =
                                                                                            !this
                                                                                                .music_shuffle;
                                                                                        this.refresh_gapless_next();
                                                                                        cx.stop_propagation();
                                                                                        cx.notify();
                                                                                    },
                                                                                ),
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            ib(
                                                                                "m-prev-btn",
                                                                                icons::PREV,
                                                                                ml.prev_next_sz,
                                                                                false,
                                                                            )
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.play_playlist_delta(
                                                                                            -1, cx,
                                                                                        );
                                                                                        cx.stop_propagation();
                                                                                    },
                                                                                ),
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            self.render_speed_transport_button(
                                                                                "m-rew-btn",
                                                                                false,
                                                                                32.0,
                                                                                16.0,
                                                                                cx,
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            self.render_hero_play_button(
                                                                                "m-play-btn",
                                                                                ml.play_sz,
                                                                                ml.play_icon_sz,
                                                                                cx,
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            self.render_speed_transport_button(
                                                                                "m-fwd-btn",
                                                                                true,
                                                                                32.0,
                                                                                16.0,
                                                                                cx,
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            ib(
                                                                                "m-next-btn",
                                                                                icons::NEXT,
                                                                                ml.prev_next_sz,
                                                                                false,
                                                                            )
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.play_playlist_delta(
                                                                                            1, cx,
                                                                                        );
                                                                                        cx.stop_propagation();
                                                                                    },
                                                                                ),
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            ib(
                                                                                "m-repeat-btn",
                                                                                icons::REPEAT,
                                                                                ml.mode_icon_sz,
                                                                                self.music_repeat,
                                                                            )
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        this.music_repeat =
                                                                                            !this
                                                                                                .music_repeat;
                                                                                        this.refresh_gapless_next();
                                                                                        cx.stop_propagation();
                                                                                        cx.notify();
                                                                                    },
                                                                                ),
                                                                            ),
                                                                        ),
                                                                )
                                                                // Row 3: Unified Single-Mute-Icon Volume Bar + Right Playlist Queue Button
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(MUSIC_SEEK_GAP))
                                                                        .child(
                                                                            div()
                                                                                .id("m-mute-btn")
                                                                                .cursor_pointer()
                                                                                .w(px(ml.time_col_w))
                                                                                .h(px(26.0))
                                                                                .flex_shrink_0()
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_end()
                                                                                .on_mouse_down(
                                                                                    MouseButton::Left,
                                                                                    cx.listener(
                                                                                        |this,
                                                                                         _,
                                                                                         _,
                                                                                         cx| {
                                                                                            if let Some(
                                                                                                eng,
                                                                                            ) = this
                                                                                                .engine()
                                                                                            {
                                                                                                eng.toggle_mute();
                                                                                                this.snapshot
                                                                                                    .is_muted = !this
                                                                                                    .snapshot
                                                                                                    .is_muted;
                                                                                                cx.notify();
                                                                                            }
                                                                                            cx.stop_propagation();
                                                                                        },
                                                                                    ),
                                                                                )
                                                                                .child(icon(
                                                                                    volume_icon_for(
                                                                                        s.is_muted,
                                                                                        s.volume,
                                                                                    ),
                                                                                    15.5,
                                                                                    if s.is_muted {
                                                                                        rgb(0xF87171)
                                                                                    } else {
                                                                                        rgba(0xFFFF_FFD9)
                                                                                    },
                                                                                )),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .id("music-vol-slider")
                                                                                .cursor_pointer()
                                                                                .flex_1()
                                                                                .h(px(20.0))
                                                                                .flex()
                                                                                .items_center()
                                                                                .on_mouse_down(
                                                                                    MouseButton::Left,
                                                                                    cx.listener(
                                                                                        |this,
                                                                                         ev: &MouseDownEvent,
                                                                                         window,
                                                                                         cx| {
                                                                                            this.is_dragging_volume =
                                                                                                true;
                                                                                            let vp = window
                                                                                                .viewport_size();
                                                                                            this.apply_volume_from_mouse_x(
                                                                                                f32::from(
                                                                                                    vp.width,
                                                                                                ),
                                                                                                f32::from(
                                                                                                    vp.height,
                                                                                                ),
                                                                                                f32::from(
                                                                                                    ev.position
                                                                                                        .x,
                                                                                                ),
                                                                                                cx,
                                                                                            );
                                                                                            this.wake_chrome(
                                                                                                cx,
                                                                                            );
                                                                                            cx.stop_propagation();
                                                                                        },
                                                                                    ),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .relative()
                                                                                        .w_full()
                                                                                        .h(px(4.0))
                                                                                        .rounded(px(
                                                                                            2.0,
                                                                                        ))
                                                                                        .bg(rgba(
                                                                                            0xFFFF_FF26,
                                                                                        ))
                                                                                        .child(
                                                                                            div()
                                                                                                .h_full()
                                                                                                .w(gpui::relative(
                                                                                                    vol_ratio,
                                                                                                ))
                                                                                                .rounded(
                                                                                                    px(2.0),
                                                                                                )
                                                                                                .bg(rgb(
                                                                                                    ACCENT_AMBER,
                                                                                                )),
                                                                                        ),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .id("m-queue-btn")
                                                                                .cursor_pointer()
                                                                                .w(px(ml.time_col_w))
                                                                                .h(px(26.0))
                                                                                .flex_shrink_0()
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_start()
                                                                                .on_mouse_down(
                                                                                    MouseButton::Left,
                                                                                    cx.listener(
                                                                                        |this,
                                                                                         _,
                                                                                         _,
                                                                                         cx| {
                                                                                            this.drawer_tab =
                                                                                                DrawerTab::Queue;
                                                                                            this.toggle_drawer(
                                                                                                cx,
                                                                                            );
                                                                                            cx.stop_propagation();
                                                                                        },
                                                                                    ),
                                                                                )
                                                                                .child(icon(
                                                                                    icons::CHAPTERS,
                                                                                    15.5,
                                                                                    if self
                                                                                        .drawer_open
                                                                                    {
                                                                                        rgb(ACCENT_AMBER)
                                                                                    } else {
                                                                                        rgba(0xFFFF_FFB3)
                                                                                    },
                                                                                )),
                                                                        ),
                                                                )
                                                        }),
                                                ),
                                        ),
                                )
                            }),
                    ),
            )
            // Pure Album-Centric Minimal Stage: 2px whisper-thin bottom amber progress hairline
            .when(focus_t > 0.05, |root| {
                root.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .opacity(focus_t * 0.72)
                        .bg(rgba(0xFFFF_FF14))
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(display_pct))
                                .bg(rgb(ACCENT_AMBER)),
                        ),
                )
            })
            .when(self.drawer_open, |root| root.child(self.render_right_drawer(cx)))
    }

    // =========================================================================
    // Open URL Modal (`打开链接…` — Paste / Edit / Enter to Play)
    // =========================================================================
    fn render_library_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.config.lang();
        let tab = self.library_tab;
        let q = self.library_query.as_str();
        let q_display = if q.is_empty() {
            lang.tr(
                "输入歌名、歌手、专辑或格式 (FLAC / DSF / CUE) 搜索…",
                "Search tracks, artists, albums, or format (FLAC / DSF / CUE)…",
            )
            .to_string()
        } else {
            format!("{q}▏")
        };
        let queue_len = self.music_queue.len();
        let hits = crate::music_library::search_tracks(&self.library_tracks, q, 60);
        let albums = crate::music_library::group_albums(&self.library_tracks);

        div()
            .id("library-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(rgba(0x0000_0088))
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
                    .id("library-card")
                    .w(px(580.0))
                    .max_h(px(520.0))
                    .p(px(16.0))
                    .rounded(px(16.0))
                    .bg(rgba(0x0E12_1AF2))
                    .border_1()
                    .border_color(rgba(GLASS_BORDER))
                    .shadow(subtle_shadow())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Header: Title + Add Folder + Rescan
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(icon(icons::MUSIC, 15.0, rgb(ACCENT_AMBER)))
                                    .child(
                                        div()
                                            .font(self.display_font.clone())
                                            .text_size(px(14.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(format!(
                                                "{} ({})",
                                                lang.tr("闪电音乐库", "Lightning Library"),
                                                self.library_tracks.len()
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .id("lib-add-folder")
                                            .cursor_pointer()
                                            .h(px(26.0))
                                            .px(px(10.0))
                                            .rounded(px(7.0))
                                            .bg(rgba(0xFFB5_4722))
                                            .border_1()
                                            .border_color(rgba(0xFFB5_4755))
                                            .hover(|st| st.bg(rgba(0xFFB5_4738)))
                                            .flex()
                                            .items_center()
                                            .text_size(px(11.5))
                                            .text_color(rgb(ACCENT_AMBER))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    Self::pick_library_folder(
                                                        this.win_handle,
                                                        this.config.lang(),
                                                        cx,
                                                    );
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(lang.tr("+ 添加目录", "+ Add Folder")),
                                    )
                                    .child(
                                        div()
                                            .id("lib-rescan")
                                            .cursor_pointer()
                                            .h(px(26.0))
                                            .px(px(9.0))
                                            .rounded(px(7.0))
                                            .bg(rgba(0xFFFF_FF0C))
                                            .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                                            .flex()
                                            .items_center()
                                            .text_size(px(11.5))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.start_library_scan(cx);
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(if self.library_scanning {
                                                lang.tr("扫描中…", "Scanning…")
                                            } else {
                                                lang.tr("刷新", "Rescan")
                                            }),
                                    ),
                            ),
                    )
                    // Search Bar (`Ctrl+K`)
                    .child(
                        div()
                            .w_full()
                            .h(px(36.0))
                            .px(px(12.0))
                            .rounded(px(9.0))
                            .bg(rgba(0x0608_0DFF))
                            .border_1()
                            .border_color(rgba(0xFFB5_4755))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(if q.is_empty() {
                                        rgb(TEXT_MUTED)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .truncate()
                                    .child(q_display),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Ctrl+K"),
                            ),
                    )
                    // Tabs: Tracks / Albums / Up Next Queue
                    .child(
                        div().flex().items_center().gap(px(6.0)).children(
                            [
                                (LibraryTab::Tracks, lang.tr("全部歌曲", "Tracks").to_string()),
                                (
                                    LibraryTab::Albums,
                                    format!("{} ({})", lang.tr("专辑", "Albums"), albums.len()),
                                ),
                                (
                                    LibraryTab::Queue,
                                    format!("{} ({queue_len})", lang.tr("待播队列", "Queue")),
                                ),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(idx, (t_val, lbl))| {
                                let active = tab == t_val;
                                div()
                                    .id(("lib-tab", idx))
                                    .cursor_pointer()
                                    .h(px(26.0))
                                    .px(px(11.0))
                                    .rounded(px(7.0))
                                    .bg(if active {
                                        rgba(0xFFFF_FF1E)
                                    } else {
                                        rgba(0xFFFF_FF08)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgba(0xFFB5_4766)
                                    } else {
                                        rgba(0x0000_0000)
                                    })
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.5))
                                    .text_color(if active {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.library_tab = t_val;
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(lbl)
                            }),
                        ),
                    )
                    // Body List
                    .child(
                        div()
                            .id("lib-scroll-body")
                            .w_full()
                            .h(px(330.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .when(tab == LibraryTab::Tracks, |list| {
                                if hits.is_empty() {
                                    list.child(
                                        div()
                                            .py(px(40.0))
                                            .text_center()
                                            .text_size(px(12.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(lang.tr(
                                                "点击右上角「+ 添加目录」扫描你的本地或 NAS 音乐文件夹",
                                                "Click '+ Add Folder' above to index your local or NAS music",
                                            )),
                                    )
                                } else {
                                    list.children(hits.into_iter().enumerate().map(|(i, tr)| {
                                        let play_path = tr.path.clone();
                                        let queue_path = tr.path.clone();
                                        let q_title = tr.title.clone();
                                        let sub = if tr.artist.is_empty() {
                                            format!("{} · {}", tr.album, tr.ext)
                                        } else {
                                            format!("{} · {} · {}", tr.artist, tr.album, tr.ext)
                                        };
                                        div()
                                            .id(("lib-tr", i))
                                            .w_full()
                                            .px(px(10.0))
                                            .py(px(7.0))
                                            .rounded(px(8.0))
                                            .bg(rgba(0xFFFF_FF05))
                                            .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .id(("lib-tr-play", i))
                                                    .cursor_pointer()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(1.5))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.active_popover =
                                                                ActivePopover::None;
                                                            this.open_media_path(
                                                                &play_path, false, true, cx,
                                                            );
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .truncate()
                                                            .child(tr.title.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .truncate()
                                                            .child(sub),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(("lib-tr-q", i))
                                                    .cursor_pointer()
                                                    .h(px(22.0))
                                                    .px(px(8.0))
                                                    .rounded(px(5.0))
                                                    .bg(rgba(0xFFFF_FF0C))
                                                    .hover(|st| st.bg(rgba(0xFFB5_4733)))
                                                    .flex()
                                                    .items_center()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.enqueue_play_next(
                                                                queue_path.clone(),
                                                                &q_title,
                                                                cx,
                                                            );
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                                    .child(lang.tr("+ 下一首", "+ Next")),
                                            )
                                    }))
                                }
                            })
                            .when(tab == LibraryTab::Albums, |list| {
                                list.children(albums.into_iter().enumerate().map(|(i, alb)| {
                                    let p = alb.first_track_path;
                                    div()
                                        .id(("lib-alb", i))
                                        .cursor_pointer()
                                        .w_full()
                                        .px(px(10.0))
                                        .py(px(8.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(0xFFFF_FF05))
                                        .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.active_popover = ActivePopover::None;
                                                this.open_media_path(&p, false, true, cx);
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .truncate()
                                                .child(alb.name),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(ACCENT_AMBER))
                                                .child(format!(
                                                    "{} {}",
                                                    alb.track_count,
                                                    lang.tr("首", "tracks")
                                                )),
                                        )
                                }))
                            })
                            .when(tab == LibraryTab::Queue, |list| {
                                if self.music_queue.is_empty() {
                                    list.child(
                                        div()
                                            .py(px(40.0))
                                            .text_center()
                                            .text_size(px(12.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(lang.tr(
                                                "待播队列为空，可在曲库点击「+ 下一首」插队无缝播放",
                                                "Queue is empty — click '+ Next' on any track for gapless playback",
                                            )),
                                    )
                                } else {
                                    list.children(self.music_queue.iter().enumerate().map(
                                        |(i, qp)| {
                                            let name = Path::new(qp)
                                                .file_stem()
                                                .and_then(|s| s.to_str())
                                                .unwrap_or(qp)
                                                .to_string();
                                            div()
                                                .id(("lib-q-row", i))
                                                .w_full()
                                                .px(px(10.0))
                                                .py(px(7.0))
                                                .rounded(px(8.0))
                                                .bg(rgba(0xFFFF_FF06))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .truncate()
                                                        .child(format!("{}. {name}", i + 1)),
                                                )
                                                .child(
                                                    div()
                                                        .id(("lib-q-rm", i))
                                                        .cursor_pointer()
                                                        .px(px(7.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .bg(rgba(0xFFFF_FF0C))
                                                        .hover(|st| st.bg(rgba(0xFF44_4433)))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                let _ = this.music_queue.remove(i);
                                                                this.refresh_gapless_next();
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(lang.tr("移除", "Remove")),
                                                )
                                        },
                                    ))
                                }
                            }),
                    ),
            )
    }

    fn render_open_url_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.config.lang();
        let has_text = !self.url_input.is_empty();
        let display_text = if has_text {
            self.url_input.clone()
        } else {
            lang.tr(
                "粘贴或输入 http(s)://、rtsp:// 或 \\\\NAS 媒体链接…",
                "Paste or enter http(s)://, rtsp://, or \\\\NAS media URL…",
            )
            .into()
        };

        div()
            .id("open-url-backdrop")
            .occlude()
            .absolute()
            .top(px(36.0))
            .bottom_0()
            .left_0()
            .right_0()
            .bg(rgba(0x0406_0AC4))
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
                    .id("open-url-card")
                    .w(px(440.0))
                    .max_w(gpui::relative(0.92))
                    .p(px(20.0))
                    .rounded(px(14.0))
                    .bg(rgb(SURFACE_OBSIDIAN))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .shadow(elevated_shadow())
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(lang.tr("打开网络链接", "Open Network URL")),
                            )
                            .child(
                                div()
                                    .id("close-url-modal-btn")
                                    .cursor_pointer()
                                    .w(px(26.0))
                                    .h(px(26.0))
                                    .rounded(px(6.0))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF18)))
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
                                    .child(icon(icons::CLOSE, 12.0, rgb(TEXT_MUTED))),
                            ),
                    )
                    // Input Box
                    .child(
                        div()
                            .h(px(40.0))
                            .px(px(12.0))
                            .rounded(px(9.0))
                            .bg(rgb(SURFACE_SLATE))
                            .border_1()
                            .border_color(rgb(ACCENT_AMBER))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.5))
                                            .text_color(if has_text {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .child(SharedString::from(display_text)),
                                    )
                                    .when(has_text, |row| {
                                        row.child(
                                            div()
                                                .ml(px(1.5))
                                                .w(px(1.5))
                                                .h(px(16.0))
                                                .bg(rgb(ACCENT_AMBER)),
                                        )
                                    }),
                            )
                            .when(has_text, |box_el| {
                                box_el.child(
                                    div()
                                        .id("clear-url-input-btn")
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .hover(|s| s.bg(rgba(0xFFFF_FF16)))
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.url_input.clear();
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(lang.tr("清空", "Clear")),
                                )
                            }),
                    )
                    // Actions: Paste Clipboard | Cancel + Play
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .id("paste-url-btn")
                                    .cursor_pointer()
                                    .h(px(34.0))
                                    .px(px(13.0))
                                    .rounded(px(8.0))
                                    .bg(rgba(0xFFFF_FF12))
                                    .hover(|s| s.bg(rgba(0xFFFF_FF20)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(13.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(clip) = read_clipboard_trimmed(cx) {
                                                this.url_input = clip;
                                            } else {
                                                let msg = this
                                                    .config
                                                    .lang()
                                                    .tr("剪贴板为空", "Clipboard is empty");
                                                this.show_osd(icons::CLOSE, msg, cx);
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        lang.tr("粘贴剪贴板 (Ctrl+V)", "Paste Clipboard (Ctrl+V)"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("cancel-url-btn")
                                            .cursor_pointer()
                                            .h(px(34.0))
                                            .px(px(14.0))
                                            .rounded(px(8.0))
                                            .bg(rgba(0xFFFF_FF10))
                                            .hover(|s| s.bg(rgba(0xFFFF_FF1E)))
                                            .flex()
                                            .items_center()
                                            .text_size(px(13.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.active_popover = ActivePopover::None;
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                            .child(lang.tr("取消", "Cancel")),
                                    )
                                    .child(
                                        div()
                                            .id("play-url-btn")
                                            .cursor_pointer()
                                            .h(px(34.0))
                                            .px(px(18.0))
                                            .rounded(px(8.0))
                                            .bg(rgb(ACCENT_AMBER))
                                            .hover(|s| s.opacity(0.9))
                                            .flex()
                                            .items_center()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(ACCENT_INK))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.submit_url_dialog(cx);
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(lang.tr("播放", "Play")),
                                    ),
                            ),
                    ),
            )
    }

    // =========================================================================
    // Stage 3: Pure-Rust DirectWrite Crisp Vector Subtitle Overlay (`0` extra GPU passes!)
    // =========================================================================
    fn render_native_subtitle_overlay(
        &self,
        window: &Window,
        show_video_chrome: bool,
    ) -> impl IntoElement {
        use crate::rust_subtitle::SubtitleAlign;

        let vp = window.viewport_size();
        let win_h = f32::from(vp.height).max(240.0);
        let win_w = f32::from(vp.width).max(320.0);
        let base_font_px =
            (win_h * 0.033 * self.config.sub_scale.clamp(0.5, 2.0)).clamp(13.0, 54.0);
        let base_bottom_margin = if show_video_chrome {
            if self.is_pip { 78.0 } else { 116.0 }
        } else if self.is_pip {
            16.0
        } else {
            36.0
        };
        let sub_pos_offset = ((100 - self.config.sub_pos.clamp(50, 120)) as f32) * (win_h * 0.008);
        let bottom_margin = (base_bottom_margin + sub_pos_offset).clamp(6.0, win_h * 0.75);
        let top_margin = if show_video_chrome { 54.0 } else { 24.0 };
        let max_line_w = (win_w * 0.88).max(240.0);

        let top_cues = &self.sub_layout_cache.top;
        let mid_cues = &self.sub_layout_cache.mid;
        let bot_cues = &self.sub_layout_cache.bot;

        let render_cue_transparent = |cue: &CachedSubtitleCue, fpx: f32, max_w: f32| {
            let text_col = cue.color_rgb.map_or(rgb(0x00FA_FBFD), rgb);
            let align_row = match cue.align {
                SubtitleAlign::TopLeft | SubtitleAlign::MidLeft | SubtitleAlign::BottomLeft => {
                    div().w_full().flex().justify_start()
                }
                SubtitleAlign::TopRight | SubtitleAlign::MidRight | SubtitleAlign::BottomRight => {
                    div().w_full().flex().justify_end()
                }
                SubtitleAlign::TopCenter
                | SubtitleAlign::MidCenter
                | SubtitleAlign::BottomCenter => div().w_full().flex().justify_center(),
            };
            let align_mode = match cue.align {
                SubtitleAlign::TopLeft | SubtitleAlign::MidLeft | SubtitleAlign::BottomLeft => 0_u8,
                SubtitleAlign::TopRight | SubtitleAlign::MidRight | SubtitleAlign::BottomRight => {
                    2_u8
                }
                SubtitleAlign::TopCenter
                | SubtitleAlign::MidCenter
                | SubtitleAlign::BottomCenter => 1_u8,
            };
            let weight = if cue.bold {
                FontWeight::BOLD
            } else {
                FontWeight::SEMIBOLD
            };
            let italic = cue.italic;
            let make_text_layer = |line_text: SharedString, col: gpui::Rgba| {
                let mut el = div()
                    .text_size(px(fpx))
                    .line_height(px(fpx * 1.28))
                    .font_weight(weight)
                    .text_color(col);
                el = match align_mode {
                    0 => el.text_left(),
                    2 => el.text_right(),
                    _ => el.text_center(),
                };
                if italic {
                    el = el.italic();
                }
                el.child(line_text)
            };

            // 100% transparent background (no dark box) with crisp 4-direction cinema halo + drop shadow.
            // Zero per-frame String/Vec allocations: borrows pre-split `SharedString` lines from cache!
            let mut stack = div()
                .max_w(px(max_w))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.0));
            for shared in &cue.lines {
                let outline_col = rgba(0x0000_00B8);
                let shadow_col = rgba(0x0000_00E6);
                let line_box = div()
                    .relative()
                    .max_w(px(max_w))
                    .child(
                        make_text_layer(shared.clone(), shadow_col)
                            .absolute()
                            .top(px(1.8))
                            .left(px(1.2))
                            .w_full(),
                    )
                    .child(
                        make_text_layer(shared.clone(), outline_col)
                            .absolute()
                            .top(px(-1.0))
                            .left(px(-1.0))
                            .w_full(),
                    )
                    .child(
                        make_text_layer(shared.clone(), outline_col)
                            .absolute()
                            .top(px(-1.0))
                            .left(px(1.0))
                            .w_full(),
                    )
                    .child(
                        make_text_layer(shared.clone(), outline_col)
                            .absolute()
                            .top(px(1.0))
                            .left(px(-1.0))
                            .w_full(),
                    )
                    .child(
                        make_text_layer(shared.clone(), text_col)
                            .relative()
                            .w_full(),
                    );
                stack = stack.child(line_box);
            }
            align_row.child(stack)
        };

        div()
            .absolute()
            .inset_0()
            .when(!top_cues.is_empty(), |root| {
                let mut col = div()
                    .absolute()
                    .top(px(top_margin))
                    .left(px(28.0))
                    .right(px(28.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0));
                for c in top_cues {
                    col = col.child(render_cue_transparent(
                        c,
                        (base_font_px * 0.88).max(14.0),
                        max_line_w,
                    ));
                }
                root.child(col)
            })
            .when(!mid_cues.is_empty(), |root| {
                let mut col = div()
                    .absolute()
                    .inset_0()
                    .px(px(28.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0));
                for c in mid_cues {
                    col = col.child(render_cue_transparent(c, base_font_px, max_line_w));
                }
                root.child(col)
            })
            .when(!bot_cues.is_empty(), |root| {
                let mut col = div()
                    .absolute()
                    .bottom(px(bottom_margin))
                    .left(px(28.0))
                    .right(px(28.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0));
                for c in bot_cues {
                    col = col.child(render_cue_transparent(c, base_font_px, max_line_w));
                }
                root.child(col)
            })
    }

    // =========================================================================
    // Anchored Parallel Tracks & Speed Popover (Side-by-Side Subtitles | Audio + Speed)
    // =========================================================================
    fn render_tracks_popover(
        &self,
        dock_w: f32,
        win_h: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.config.lang();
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
        // Only show the parallel Audio Track column when the video actually has audio options!
        let show_audio_col = !audio.is_empty();
        let popover_w = if show_audio_col {
            dock_w.clamp(352.0, 504.0)
        } else {
            dock_w.min(284.0)
        };
        let col_scroll_h = (win_h - 210.0).clamp(132.0, 248.0);
        let no_sub_selected = !subs.iter().any(|t| t.selected);
        let cur_speed = self.snapshot.speed;
        let speeds = [0.75_f64, 1.0, 1.25, 1.5, 2.0];
        let win_handle = self.win_handle;

        div()
            .id("tracks-popover")
            .occlude()
            .absolute()
            .bottom(px(92.0))
            .right(px(0.0))
            .w(px(popover_w))
            .p(px(10.0))
            .rounded(px(12.0))
            .bg(rgba(GLASS_OBSIDIAN))
            .border_1()
            .border_color(rgba(GLASS_BORDER))
            .shadow(elevated_shadow())
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // Top Row: Parallel Two-Column Layout (`字幕` Left | `音轨` Right when `show_audio_col` is true!)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    // Left Column: Subtitles + `+ 加载…` + Independent Scroll List
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .px(px(8.0))
                                    .pt(px(2.0))
                                    .pb(px(3.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .child(icon(icons::SUBTITLES, 12.0, rgb(TEXT_MUTED)))
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(lang.tr("字幕", "Subtitles")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("load-ext-sub-btn")
                                            .cursor_pointer()
                                            .h(px(22.0))
                                            .px(px(7.0))
                                            .rounded(px(5.0))
                                            .bg(rgba(0xFFFF_FF0E))
                                            .hover(|st| st.bg(rgba(0xFFFF_FF20)))
                                            .flex()
                                            .items_center()
                                            .gap(px(3.5))
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |_, _, _, cx| {
                                                    Self::open_external_track_dialog(
                                                        win_handle, lang, false, cx,
                                                    );
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(icon(icons::PLUS, 10.0, rgb(ACCENT_AMBER)))
                                            .child(lang.tr("加载…", "Load…")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("tracks-sub-scroll")
                                    .max_h(px(col_scroll_h))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .id("sub-off-item")
                                            .cursor_pointer()
                                            .h(px(31.0))
                                            .px(px(9.0))
                                            .flex_shrink_0()
                                            .rounded(px(7.0))
                                            .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .text_size(px(12.5))
                                            .text_color(if no_sub_selected {
                                                rgb(ACCENT_AMBER)
                                            } else {
                                                rgb(TEXT_SECONDARY)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    if let Some(eng) = this.engine() {
                                                        eng.select_sub_track(0);
                                                        this.tracks = eng.query_tracks();
                                                        let (cg, tg) = eng.subtitle_state_gens();
                                                        this.last_sub_cue_gen = cg;
                                                        this.last_sub_tracks_gen = tg;
                                                        this.set_active_sub_cues(
                                                            eng.active_subtitle_cues(),
                                                        );
                                                    }
                                                    this.active_popover = ActivePopover::None;
                                                    let msg = this
                                                        .config
                                                        .lang()
                                                        .tr("关闭字幕", "Subtitles: Off");
                                                    this.show_osd(icons::SUBTITLES, msg, cx);
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(lang.tr("关闭", "Off"))
                                            .when(no_sub_selected, |r| {
                                                r.child(icon(icons::CHECK, 12.5, rgb(ACCENT_AMBER)))
                                            }),
                                    )
                                    .children(subs.into_iter().enumerate().map(|(i, t)| {
                                        let id = t.id;
                                        let sel = t.selected;
                                        div()
                                            .id(("sub-track", i))
                                            .cursor_pointer()
                                            .h(px(31.0))
                                            .px(px(9.0))
                                            .flex_shrink_0()
                                            .rounded(px(7.0))
                                            .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .text_size(px(12.5))
                                            .text_color(if sel {
                                                rgb(ACCENT_AMBER)
                                            } else {
                                                rgb(TEXT_PRIMARY)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    if let Some(eng) = this.engine() {
                                                        eng.select_sub_track(id);
                                                        this.tracks = eng.query_tracks();
                                                        let (cg, tg) = eng.subtitle_state_gens();
                                                        this.last_sub_cue_gen = cg;
                                                        this.last_sub_tracks_gen = tg;
                                                        this.set_active_sub_cues(
                                                            eng.active_subtitle_cues(),
                                                        );
                                                    }
                                                    this.active_popover = ActivePopover::None;
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(SharedString::from(t.label)),
                                            )
                                            .when(!sel, |r| {
                                                let is_sec = self.secondary_sub_id == id;
                                                r.child(
                                                    div()
                                                        .id(("sub-sec-btn", id as usize))
                                                        .cursor_pointer()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(if is_sec {
                                                            rgba(0xFFB5_4733)
                                                        } else {
                                                            rgba(0xFFFF_FF0C)
                                                        })
                                                        .hover(|st| st.bg(rgba(0xFFB5_4744)))
                                                        .text_size(px(10.0))
                                                        .text_color(if is_sec {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(TEXT_MUTED)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                let next_sec = if this.secondary_sub_id == id {
                                                                    0
                                                                } else {
                                                                    id
                                                                };
                                                                this.secondary_sub_id = next_sec;
                                                                if let Some(eng) = this.engine() {
                                                                    eng.set_secondary_subtitle_track(next_sec);
                                                                }
                                                                this.show_osd(
                                                                    icons::SUBTITLES,
                                                                    if next_sec > 0 {
                                                                        this.config.lang().tr(
                                                                            "双语副字幕已开启",
                                                                            "Secondary Subtitle ON",
                                                                        )
                                                                    } else {
                                                                        this.config.lang().tr(
                                                                            "双语副字幕已关闭",
                                                                            "Secondary Subtitle OFF",
                                                                        )
                                                                    },
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(lang.tr("副", "2nd")),
                                                )
                                            })
                                            .when(sel, |r| {
                                                r.child(icon(icons::CHECK, 12.5, rgb(ACCENT_AMBER)))
                                            })
                                    })),
                            ),
                    )
                    // Right Column: Parallel Audio Track Selector (ONLY rendered when `show_audio_col` is true!)
                    .when(show_audio_col, |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pl(px(8.0))
                                .border_l_1()
                                .border_color(rgba(0xFFFF_FF14))
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .px(px(8.0))
                                        .pt(px(2.0))
                                        .pb(px(3.0))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .child(icon(
                                                    icons::AUDIO_LINES,
                                                    12.0,
                                                    rgb(TEXT_MUTED),
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(lang.tr("音轨", "Audio Track")),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("load-ext-aud-btn")
                                                .cursor_pointer()
                                                .h(px(22.0))
                                                .px(px(7.0))
                                                .rounded(px(5.0))
                                                .bg(rgba(0xFFFF_FF0E))
                                                .hover(|st| st.bg(rgba(0xFFFF_FF20)))
                                                .flex()
                                                .items_center()
                                                .gap(px(3.5))
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |_, _, _, cx| {
                                                        Self::open_external_track_dialog(
                                                            win_handle, lang, true, cx,
                                                        );
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .child(icon(icons::PLUS, 10.0, rgb(ACCENT_AMBER)))
                                                .child(lang.tr("加载…", "Load…")),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("tracks-aud-scroll")
                                        .max_h(px(col_scroll_h))
                                        .overflow_y_scroll()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .children(audio.into_iter().enumerate().map(|(i, t)| {
                                            let id = t.id;
                                            let sel = t.selected;
                                            let label_for_osd = t.label.clone();
                                            div()
                                                .id(("aud-track", i))
                                                .cursor_pointer()
                                                .h(px(31.0))
                                                .px(px(9.0))
                                                .flex_shrink_0()
                                                .rounded(px(7.0))
                                                .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.0))
                                                .text_size(px(12.5))
                                                .text_color(if sel {
                                                    rgb(ACCENT_AMBER)
                                                } else {
                                                    rgb(TEXT_PRIMARY)
                                                })
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if let Some(eng) = this.engine() {
                                                            eng.select_audio_track(id);
                                                            this.tracks = eng.query_tracks();
                                                        }
                                                        this.active_popover = ActivePopover::None;
                                                        let msg = format!(
                                                            "{}: {label_for_osd}",
                                                            this.config.lang().tr("音轨", "Audio")
                                                        );
                                                        this.show_osd(icons::AUDIO_LINES, msg, cx);
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(SharedString::from(t.label)),
                                                )
                                                .when(sel, |r| {
                                                    r.child(icon(
                                                        icons::CHECK,
                                                        12.5,
                                                        rgb(ACCENT_AMBER),
                                                    ))
                                                })
                                        })),
                                ),
                        )
                    }),
            )
            // Subtitle Size Preset Row: Small / Medium / Large (synced with `sub_scale` + persisted!)
            .child(
                div()
                    .my(px(7.0))
                    .mx(px(6.0))
                    .h(px(1.0))
                    .bg(rgba(0xFFFF_FF14)),
            )
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(lang.tr("字幕大小", "Subtitle Size")),
                    )
                    .child(
                        div().flex().items_center().gap(px(4.0)).children(
                            [
                                (0_usize, 0.78_f32, lang.tr("小", "Small")),
                                (1_usize, 1.00_f32, lang.tr("中", "Medium")),
                                (2_usize, 1.30_f32, lang.tr("大", "Large")),
                            ]
                            .into_iter()
                            .map(|(idx, preset_scale, label)| {
                                let cur_s = self.config.sub_scale;
                                let active = match idx {
                                    0 => cur_s < 0.89,
                                    1 => (0.89..=1.14).contains(&cur_s),
                                    _ => cur_s > 1.14,
                                };
                                div()
                                    .id(("sub-size-preset", idx))
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(10.0))
                                    .rounded(px(6.0))
                                    .bg(if active {
                                        rgba(0xFFFF_FF1F)
                                    } else {
                                        rgba(0xFFFF_FF0C)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgba(0xFFB5_4766)
                                    } else {
                                        rgba(0x0000_0000)
                                    })
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.5))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.config.sub_scale = preset_scale;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_scale(preset_scale);
                                            }
                                            let msg = format!(
                                                "{}: {label}",
                                                this.config.lang().tr("字幕大小", "Subtitle")
                                            );
                                            this.show_osd(icons::SUBTITLES, msg, cx);
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(label)
                            }),
                        ),
                    ),
            )
            // Subtitle Vertical Position Row: Up / Reset (%) / Down / Black-Bar Preset (108%)
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(4.0))
                    .pb(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(lang.tr("字幕位置", "Subtitle Pos")),
                    )
                    .child({
                        let cur_pos = self.config.sub_pos.clamp(50, 120);
                        let is_bar = cur_pos >= 106;
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .id("sub-pos-up")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.5))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let next = (this.config.sub_pos - 2).clamp(50, 120);
                                            this.config.sub_pos = next;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_pos(next);
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{}: {next}%",
                                                    this.config
                                                        .lang()
                                                        .tr("字幕位置", "Sub Position")
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("↑"),
                            )
                            .child(
                                div()
                                    .id("sub-pos-reset")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(if cur_pos == 100 {
                                        rgba(0xFFFF_FF1F)
                                    } else {
                                        rgba(0xFFFF_FF0C)
                                    })
                                    .border_1()
                                    .border_color(if cur_pos == 100 {
                                        rgba(0xFFB5_4766)
                                    } else {
                                        rgba(0x0000_0000)
                                    })
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.0))
                                    .text_color(if cur_pos == 100 {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.config.sub_pos = 100;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_pos(100);
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{}: 100%",
                                                    this.config
                                                        .lang()
                                                        .tr("字幕位置", "Sub Position")
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(format!("{cur_pos}%")),
                            )
                            .child(
                                div()
                                    .id("sub-pos-down")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.5))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let next = (this.config.sub_pos + 2).clamp(50, 120);
                                            this.config.sub_pos = next;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_pos(next);
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{}: {next}%",
                                                    this.config
                                                        .lang()
                                                        .tr("字幕位置", "Sub Position")
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("↓"),
                            )
                            .child(
                                div()
                                    .id("sub-pos-blackbar")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(if is_bar {
                                        rgba(0xFFFF_FF1F)
                                    } else {
                                        rgba(0xFFFF_FF0C)
                                    })
                                    .border_1()
                                    .border_color(if is_bar {
                                        rgba(0xFFB5_4766)
                                    } else {
                                        rgba(0x0000_0000)
                                    })
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.0))
                                    .font_weight(if is_bar {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_bar {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.config.sub_pos = 108;
                                            save_config(&this.config);
                                            if let Some(eng) = this.engine() {
                                                eng.set_sub_pos(108);
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                this.config.lang().tr(
                                                    "字幕位置: 底部黑边 (108%)",
                                                    "Sub Position: Black Bar (108%)",
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(lang.tr("黑边", "Bar")),
                            )
                    }),
            )
            // Subtitle Delay Row: -0.1s / Reset / +0.1s (synced with Z/X shortcuts!)
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(2.0))
                    .pb(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(lang.tr("字幕延迟", "Sub Delay")),
                    )
                    .child({
                        let delay_s = self
                            .engine()
                            .map_or(0.0, |e| (e.sub_delay_ms() as f64) / 1000.0);
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .id("sub-delay-minus")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(eng) = this.engine()
                                                && let Some(secs) = eng.adjust_sub_delay_ms(-100)
                                            {
                                                this.show_osd(
                                                    icons::SUBTITLES,
                                                    format!(
                                                        "{}: {secs:+.1}s",
                                                        this.config.lang().tr("字幕延迟", "Sub Delay")
                                                    ),
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("-0.1s"),
                            )
                            .child(
                                div()
                                    .id("sub-delay-reset")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(if delay_s.abs() > 0.01 {
                                        rgb(ACCENT_AMBER)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(eng) = this.engine() {
                                                let _ = eng.reset_sub_delay();
                                            }
                                            this.show_osd(
                                                icons::SUBTITLES,
                                                format!(
                                                    "{}: 0.0s",
                                                    this.config.lang().tr("字幕延迟", "Sub Delay")
                                                ),
                                                cx,
                                            );
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(format!("{delay_s:+.1}s")),
                            )
                            .child(
                                div()
                                    .id("sub-delay-plus")
                                    .cursor_pointer()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xFFFF_FF0C))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(eng) = this.engine()
                                                && let Some(secs) = eng.adjust_sub_delay_ms(100)
                                            {
                                                this.show_osd(
                                                    icons::SUBTITLES,
                                                    format!(
                                                        "{}: {secs:+.1}s",
                                                        this.config.lang().tr("字幕延迟", "Sub Delay")
                                                    ),
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("+0.1s"),
                            )
                    }),
            )
            // Bottom Footer: Playback Speed Quick Pills
            .child(
                div()
                    .my(px(7.0))
                    .mx(px(6.0))
                    .h(px(1.0))
                    .bg(rgba(0xFFFF_FF14)),
            )
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(4.0))
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_MUTED))
                    .child(lang.tr("倍速", "Playback Speed")),
            )
            .child(div().px(px(4.0)).pb(px(2.0)).flex().gap(px(4.0)).children(
                speeds.into_iter().enumerate().map(|(i, sp)| {
                    let active = (cur_speed - sp).abs() < 0.05;
                    let clean_lbl = match i {
                        0 => "0.75×",
                        1 => "1.0×",
                        2 => "1.25×",
                        3 => "1.5×",
                        _ => "2.0×",
                    };
                    div()
                        .id(("sp-pill", i))
                        .flex_1()
                        .cursor_pointer()
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .bg(rgba(if active { 0xFFFF_FF1F } else { 0x0000_0000 }))
                        .hover(|s| s.bg(rgba(0xFFFF_FF16)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.0))
                        .text_color(if active {
                            rgb(ACCENT_AMBER)
                        } else {
                            rgb(TEXT_SECONDARY)
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.hold_boost_prev_speed = None;
                                if let Some(eng) = this.engine() {
                                    eng.set_speed(sp);
                                }
                                this.snapshot.speed = sp;
                                this.active_popover = ActivePopover::None;
                                let msg = format!(
                                    "{} {clean_lbl}",
                                    this.config.lang().tr("倍速", "Speed")
                                );
                                this.show_osd(icons::GAUGE, msg, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .child(clean_lbl)
                }),
            ))
    }

    // =========================================================================
    // Right Chapters & Playlist Sidebar (280px Obsidian Glass, True Scroll)
    // =========================================================================
    fn render_right_drawer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.config.lang();
        let tab = self.drawer_tab;
        let cur_ch = self.snapshot.current_chapter;

        div()
            .id("right-drawer")
            .occlude()
            .absolute()
            .top(px(44.0))
            .bottom(px(122.0))
            .right(px(12.0))
            .w(px(280.0))
            .p(px(10.0))
            .rounded(px(12.0))
            .bg(rgba(GLASS_OBSIDIAN))
            .border_1()
            .border_color(rgba(GLASS_BORDER))
            .shadow(elevated_shadow())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .p(px(2.0))
                    .rounded(px(8.0))
                    .bg(rgba(0x0000_0040))
                    .flex()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id("tab-chapters")
                            .flex_1()
                            .cursor_pointer()
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .bg(rgba(if tab == DrawerTab::Chapters {
                                0xFFFF_FF1F
                            } else {
                                0x0000_0000
                            }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.0))
                            .text_color(if tab == DrawerTab::Chapters {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_tab = DrawerTab::Chapters;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(lang.tr("章节", "Chapters")),
                    )
                    .child(
                        div()
                            .id("tab-queue")
                            .flex_1()
                            .cursor_pointer()
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .bg(rgba(if tab == DrawerTab::Queue {
                                0xFFFF_FF1F
                            } else {
                                0x0000_0000
                            }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.0))
                            .text_color(if tab == DrawerTab::Queue {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_tab = DrawerTab::Queue;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(lang.tr("播放列表", "Playlist")),
                    ),
            )
            .child(
                div()
                    .id("drawer-scroll-body")
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .when(tab == DrawerTab::Chapters, |el| {
                        let chs = self.chapters.clone();
                        el.when(chs.is_empty(), |inner| {
                            inner.child(
                                div()
                                    .py(px(28.0))
                                    .flex()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(
                                        lang.tr(
                                            "当前影片无章节信息",
                                            "No chapters in current media",
                                        ),
                                    ),
                            )
                        })
                        .children(chs.into_iter().map(|ch| {
                            let target_t = ch.time_secs;
                            let active = cur_ch >= 0 && cur_ch as usize == ch.index;
                            div()
                                .id(("drawer-ch", ch.index))
                                .cursor_pointer()
                                .h(px(40.0))
                                .px(px(10.0))
                                .flex_shrink_0()
                                .rounded(px(8.0))
                                .bg(rgba(if active { 0xFFFF_FF14 } else { 0x0000_0000 }))
                                .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.snapshot.position = target_t;
                                        this.seek_settle_target = Some((target_t, Instant::now()));
                                        if let Some(eng) = this.engine() {
                                            eng.hot()
                                                .position_bits
                                                .store(target_t.to_bits(), Ordering::Relaxed);
                                            eng.seek_exact(target_t);
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .w(px(20.0))
                                        .flex_shrink_0()
                                        .text_size(px(12.0))
                                        .text_color(if active {
                                            rgb(ACCENT_AMBER)
                                        } else {
                                            rgba(0xFFFF_FF59)
                                        })
                                        .child(SharedString::from(format!("{:02}", ch.index + 1))),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(13.0))
                                        .font_weight(if active {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if active {
                                            rgb(TEXT_PRIMARY)
                                        } else {
                                            rgb(TEXT_LIST)
                                        })
                                        .child(SharedString::from(ch.title)),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(12.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(SharedString::from(format_time(target_t))),
                                )
                        }))
                    })
                    .when(tab == DrawerTab::Queue, |el| {
                        let list = self.playlist.clone();
                        let cur_idx = self.playlist_index;
                        el.children(list.into_iter().enumerate().map(|(i, p)| {
                            let active = i == cur_idx;
                            let name = Path::new(&p)
                                .file_name()
                                .map_or_else(|| p.clone(), |n| n.to_string_lossy().into_owned());
                            div()
                                .id(("drawer-q", i))
                                .cursor_pointer()
                                .h(px(36.0))
                                .px(px(10.0))
                                .flex_shrink_0()
                                .rounded(px(8.0))
                                .bg(rgba(if active { 0xFFFF_FF14 } else { 0x0000_0000 }))
                                .hover(|st| st.bg(rgba(0xFFFF_FF12)))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.play_playlist_index(i, true, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(
                                    div()
                                        .w(px(20.0))
                                        .flex_shrink_0()
                                        .text_size(px(12.0))
                                        .text_color(if active {
                                            rgb(ACCENT_AMBER)
                                        } else {
                                            rgba(0xFFFF_FF59)
                                        })
                                        .child(SharedString::from(format!("{:02}", i + 1))),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(13.0))
                                        .font_weight(if active {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if active {
                                            rgb(TEXT_PRIMARY)
                                        } else {
                                            rgb(TEXT_LIST)
                                        })
                                        .child(SharedString::from(name)),
                                )
                        }))
                    }),
            )
            .when(tab == DrawerTab::Queue, |el| {
                el.child(
                    div()
                        .pt(px(6.0))
                        .border_t_1()
                        .border_color(rgba(0xFFFF_FF14))
                        .flex()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("queue-add-btn")
                                .flex_1()
                                .cursor_pointer()
                                .h(px(30.0))
                                .rounded(px(7.0))
                                .bg(rgba(0xFFFF_FF14))
                                .hover(|st| st.bg(rgba(0xFFFF_FF22)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(5.0))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        Self::add_files_to_queue_dialog(this.win_handle, lang, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(icon(icons::PLUS, 12.0, rgb(TEXT_PRIMARY)))
                                .child(lang.tr("添加", "Add")),
                        )
                        .child(
                            div()
                                .id("queue-clear-btn")
                                .cursor_pointer()
                                .px(px(12.0))
                                .h(px(30.0))
                                .rounded(px(7.0))
                                .bg(rgba(0xFFFF_FF0C))
                                .hover(|st| st.bg(rgba(0xFFFF_FF1C)))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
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
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child(icon(icons::TRASH, 12.0, rgb(TEXT_MUTED)))
                                .child(lang.tr("清空", "Clear")),
                        ),
                )
            })
    }

    // =========================================================================
    // Tabbed Preferences & About Modal (`⚙`, `Ctrl+,`, or Welcome version badge)
    // =========================================================================
    fn render_settings_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cfg = &self.config;
        let lang = cfg.lang();
        let tab = self.settings_tab;
        let has_history = !self.history.is_empty();

        div()
            .id("settings-modal-backdrop")
            .occlude()
            .absolute()
            .top(px(36.0))
            .bottom_0()
            .left_0()
            .right_0()
            .bg(rgba(0x0406_0AC4))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.active_popover = ActivePopover::None;
                    this.sync_subtitle_margin();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("settings-modal-card")
                    .w(px(472.0))
                    .max_w(gpui::relative(0.92))
                    .max_h(gpui::relative(0.97))
                    .overflow_y_scroll()
                    .p(px(13.0))
                    .rounded(px(14.0))
                    .bg(rgb(SURFACE_OBSIDIAN))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .shadow(elevated_shadow())
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Modal Header: Segmented Tabs (`常规设置 | 关于` / `General | About`) + Close `✕`
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .p(px(3.0))
                                    .rounded(px(9.0))
                                    .bg(rgb(SURFACE_SLATE))
                                    .border_1()
                                    .border_color(rgba(0xFFFF_FF10))
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .id("settings-tab-general")
                                            .cursor_pointer()
                                            .px(px(14.0))
                                            .h(px(28.0))
                                            .rounded(px(6.5))
                                            .bg(if tab == SettingsTab::General {
                                                rgba(0xFFFF_FF18)
                                            } else {
                                                rgba(0x0000_0000)
                                            })
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .text_size(px(12.5))
                                            .font_weight(if tab == SettingsTab::General {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if tab == SettingsTab::General {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.settings_tab = SettingsTab::General;
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                            .child(icon(
                                                icons::SETTINGS,
                                                13.0,
                                                if tab == SettingsTab::General {
                                                    rgb(ACCENT_AMBER)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                },
                                            ))
                                            .child(lang.tr("常规设置", "Preferences")),
                                    )
                                    .child(
                                        div()
                                            .id("settings-tab-about")
                                            .cursor_pointer()
                                            .px(px(14.0))
                                            .h(px(28.0))
                                            .rounded(px(6.5))
                                            .bg(if tab == SettingsTab::About {
                                                rgba(0xFFFF_FF18)
                                            } else {
                                                rgba(0x0000_0000)
                                            })
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .text_size(px(12.5))
                                            .font_weight(if tab == SettingsTab::About {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if tab == SettingsTab::About {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.settings_tab = SettingsTab::About;
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                            .child(icon(
                                                icons::UPDATE_ARROW,
                                                13.0,
                                                if tab == SettingsTab::About {
                                                    rgb(ACCENT_AMBER)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                },
                                            ))
                                            .child(lang.tr("关于与更新", "About & Updates")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("close-settings-btn")
                                    .cursor_pointer()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(7.0))
                                    .hover(|st| st.bg(rgba(0xFFFF_FF18)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.active_popover = ActivePopover::None;
                                            this.sync_subtitle_margin();
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(icon(icons::CLOSE, 13.0, rgb(TEXT_MUTED))),
                            ),
                    )
                    // TAB 1: General Preferences (Language Switcher + Engine Toggles)
                    .when(tab == SettingsTab::General, |card| {
                        card.child(
                            div()
                                .id("settings-general-scroll")
                                .max_h(px(396.0))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                // Language Switcher Row (`简体中文` | `English`)
                                .child(
                                    div()
                                        .px(px(12.0))
                                        .py(px(4.5))
                                        .rounded(px(10.0))
                                        .bg(rgb(SURFACE_SLATE))
                                        .border_1()
                                        .border_color(rgba(0xFFFF_FF0D))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(1.0))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(lang.tr(
                                                            "界面语言 / Language",
                                                            "Interface Language / 语言",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(lang.tr(
                                                            "默认跟随系统语言，点击可即时切换",
                                                            "Follows system language by default; switches immediately",
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .p(px(2.5))
                                                .rounded(px(8.0))
                                                .bg(rgb(SURFACE_OBSIDIAN))
                                                .border_1()
                                                .border_color(rgba(0xFFFF_FF14))
                                                .flex()
                                                .items_center()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .id("lang-zh-btn")
                                                        .cursor_pointer()
                                                        .px(px(10.0))
                                                        .h(px(24.0))
                                                        .rounded(px(6.0))
                                                        .bg(if lang == UiLang::ZhCn {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(SURFACE_OBSIDIAN)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(11.5))
                                                        .font_weight(if lang == UiLang::ZhCn {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(if lang == UiLang::ZhCn {
                                                            rgb(ACCENT_INK)
                                                        } else {
                                                            rgb(TEXT_MUTED)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.config.language =
                                                                    Some(UiLang::ZhCn);
                                                                save_config(&this.config);
                                                                cx.stop_propagation();
                                                                cx.notify();
                                                            }),
                                                        )
                                                        .child("简体中文"),
                                                )
                                                .child(
                                                    div()
                                                        .id("lang-en-btn")
                                                        .cursor_pointer()
                                                        .px(px(10.0))
                                                        .h(px(24.0))
                                                        .rounded(px(6.0))
                                                        .bg(if lang == UiLang::En {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(SURFACE_OBSIDIAN)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(11.5))
                                                        .font_weight(if lang == UiLang::En {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(if lang == UiLang::En {
                                                            rgb(ACCENT_INK)
                                                        } else {
                                                            rgb(TEXT_MUTED)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.config.language =
                                                                    Some(UiLang::En);
                                                                save_config(&this.config);
                                                                cx.stop_propagation();
                                                                cx.notify();
                                                            }),
                                                        )
                                                        .child("English"),
                                                ),
                                        ),
                                )
                                .child(self.setting_toggle_row(
                                    "sw-hq",
                                    icons::HQ_OPTICAL_ON,
                                    lang.tr(
                                        "影院 HQ 画质 (Lanczos + 去色带)",
                                        "Cinema HQ Upscaling (Lanczos + Deband)",
                                    ),
                                    lang.tr(
                                        "关闭时保持极速零拷贝最低功耗 (Q)",
                                        "Off keeps fastest zero-copy lowest power (Q)",
                                    ),
                                    cfg.hq_mode,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(eng) = this.engine() {
                                            let next = eng.toggle_hq_mode();
                                            this.config.hq_mode = next;
                                            this.snapshot.hq_mode = next;
                                            this.flash_top_badges();
                                        } else {
                                            this.config.hq_mode = !this.config.hq_mode;
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .when(self.snapshot.has_media && !self.snapshot.is_audio_only, |list| {
                                    list.child(
                                        div()
                                            .id("sw-capture-frame")
                                            .cursor_pointer()
                                            .px(px(12.0))
                                            .py(px(6.5))
                                            .rounded(px(10.0))
                                            .bg(rgb(SURFACE_SLATE))
                                            .hover(|st| st.bg(rgb(SURFACE_RESUME)))
                                            .border_1()
                                            .border_color(rgba(0xFFFF_FF0D))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(10.0))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    if let Some(eng) = this.engine() {
                                                        let msg = eng.screenshot(this.config.lang());
                                                        this.active_popover = ActivePopover::None;
                                                        this.show_osd(icons::CAPTURE, msg, cx);
                                                    }
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(10.0))
                                                    .child(icon(
                                                        icons::CAPTURE,
                                                        15.0,
                                                        rgb(ACCENT_AMBER),
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(1.0))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(TEXT_PRIMARY))
                                                                    .child(lang.tr(
                                                                        "截取当前原画帧",
                                                                        "Capture Original Video Frame",
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.0))
                                                                    .text_color(rgb(TEXT_MUTED))
                                                                    .child(lang.tr(
                                                                        "保存至 Pictures\\Saker 目录 (快捷键 S)",
                                                                        "Saves original frame to Pictures\\Saker (Key: S)",
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.5))
                                                    .rounded(px(5.0))
                                                    .bg(rgba(0xFFB5_4722))
                                                    .border_1()
                                                    .border_color(rgba(0xFFB5_4766))
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(ACCENT_AMBER))
                                                    .child(lang.tr("截图", "Capture")),
                                            ),
                                    )
                                })
                                .child(self.setting_toggle_row(
                                    "sw-dr",
                                    icons::GAUGE,
                                    lang.tr(
                                        "高刷屏无抖动锁帧 (Display-Resample)",
                                        "High-Refresh Jitter-Free Sync (Display-Resample)",
                                    ),
                                    lang.tr(
                                        "对齐 120Hz/144Hz VSync 消除 24p 抖动 (R)",
                                        "Aligns 24p cadence smoothly to 120Hz/144Hz VSync (R)",
                                    ),
                                    cfg.display_resample,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(eng) = this.engine() {
                                            let next = eng.toggle_display_resample();
                                            this.config.display_resample = next;
                                            this.snapshot.display_resample = next;
                                        } else {
                                            this.config.display_resample =
                                                !this.config.display_resample;
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(self.setting_toggle_row(
                                    "sw-wasapi",
                                    icons::AUDIO_LINES,
                                    lang.tr(
                                        "WASAPI 独占音频直通",
                                        "WASAPI Exclusive Bit-Perfect Audio",
                                    ),
                                    lang.tr(
                                        "绕过系统混音器输出无损原声 (E)",
                                        "Bypasses Windows mixer for lossless output (E)",
                                    ),
                                    cfg.audio_exclusive,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(eng) = this.engine() {
                                            let next = eng.toggle_audio_exclusive();
                                            this.config.audio_exclusive = next;
                                            this.snapshot.audio_exclusive = next;
                                        } else {
                                            this.config.audio_exclusive =
                                                !this.config.audio_exclusive;
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(self.setting_toggle_row(
                                    "sw-hdmi-atmos",
                                    icons::AUDIO_LINES,
                                    lang.tr(
                                        "HDMI 源码直通（Dolby Atmos / DTS:X）",
                                        "HDMI Bitstream Passthrough (Atmos / DTS:X)",
                                    ),
                                    lang.tr(
                                        "未解码直出 TrueHD / DTS-HD / EAC3 点亮功放与回音壁",
                                        "Bitstreams raw TrueHD / DTS-HD / EAC3 to AVR or Soundbar",
                                    ),
                                    cfg.hdmi_passthrough,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.config.hdmi_passthrough;
                                        this.config.hdmi_passthrough = next;
                                        save_config(&this.config);
                                        if let Some(eng) = this.engine() {
                                            eng.set_hdmi_passthrough(next);
                                        }
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                // Phase M1/M2 Pure-Rust Audiophile DSP: ReplayGain 2.0 + 10-Band PEQ / AutoEQ + Bauer Crossfeed
                                .child({
                                    let rg = cfg.replay_gain;
                                    div()
                                        .px(px(12.0))
                                        .py(px(8.0))
                                        .rounded(px(10.0))
                                        .bg(rgba(0xFFFF_FF06))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(lang.tr(
                                                            "ReplayGain 响度均衡",
                                                            "ReplayGain Loudness",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(lang.tr(
                                                            "统一专辑/单曲音量并带真峰值防削波",
                                                            "Balances track/album volume with peak guard",
                                                        )),
                                                ),
                                        )
                                        .child(div().flex().items_center().gap(px(4.0)).children(
                                            [
                                                (
                                                    0_usize,
                                                    crate::audio_dsp::ReplayGainMode::Off,
                                                    lang.tr("关", "Off"),
                                                ),
                                                (
                                                    1_usize,
                                                    crate::audio_dsp::ReplayGainMode::Track,
                                                    lang.tr("单曲", "Track"),
                                                ),
                                                (
                                                    2_usize,
                                                    crate::audio_dsp::ReplayGainMode::Album,
                                                    lang.tr("专辑", "Album"),
                                                ),
                                            ]
                                            .into_iter()
                                            .map(|(idx, mode, label)| {
                                                let active = rg == mode;
                                                div()
                                                    .id(("rg-mode", idx))
                                                    .cursor_pointer()
                                                    .h(px(24.0))
                                                    .px(px(8.0))
                                                    .rounded(px(6.0))
                                                    .bg(if active {
                                                        rgba(0xFFFF_FF1F)
                                                    } else {
                                                        rgba(0xFFFF_FF0C)
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgba(0xFFB5_4766)
                                                    } else {
                                                        rgba(0x0000_0000)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(11.0))
                                                    .text_color(if active {
                                                        rgb(ACCENT_AMBER)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.config.replay_gain = mode;
                                                            save_config(&this.config);
                                                            if let Some(eng) = this.engine() {
                                                                eng.update_audio_dsp(
                                                                    mode,
                                                                    this.config.peq.clone(),
                                                                    this.config.crossfeed,
                                                                );
                                                            }
                                                            cx.notify();
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                                    .child(label)
                                            }),
                                        ))
                                })
                                .child({
                                    let peq_on = cfg.peq.enabled;
                                    let is_harman = peq_on
                                        && cfg
                                            .peq
                                            .preset_name
                                            .eq_ignore_ascii_case("Harman Reference");
                                    let preset_sub = if peq_on && !cfg.peq.preset_name.is_empty() {
                                        format!("64-bit PEQ · {}", cfg.peq.preset_name)
                                    } else {
                                        lang.tr(
                                            "64-bit 10段参数均衡，支持导入 AutoEQ 耳机曲线",
                                            "64-bit 10-band PEQ with AutoEQ .txt import",
                                        )
                                        .to_string()
                                    };
                                    div()
                                        .px(px(12.0))
                                        .py(px(8.0))
                                        .rounded(px(10.0))
                                        .bg(rgba(0xFFFF_FF06))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(lang.tr(
                                                            "参数化均衡器 (PEQ)",
                                                            "Parametric EQ (PEQ)",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(preset_sub),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .id("peq-flat")
                                                        .cursor_pointer()
                                                        .h(px(24.0))
                                                        .px(px(8.0))
                                                        .rounded(px(6.0))
                                                        .bg(if peq_on {
                                                            rgba(0xFFFF_FF0C)
                                                        } else {
                                                            rgba(0xFFFF_FF1F)
                                                        })
                                                        .border_1()
                                                        .border_color(if peq_on {
                                                            rgba(0x0000_0000)
                                                        } else {
                                                            rgba(0xFFB5_4766)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(11.0))
                                                        .text_color(if peq_on {
                                                            rgb(TEXT_SECONDARY)
                                                        } else {
                                                            rgb(ACCENT_AMBER)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.config.peq =
                                                                    crate::audio_dsp::PeqConfig::flat();
                                                                save_config(&this.config);
                                                                if let Some(eng) = this.engine() {
                                                                    eng.update_audio_dsp(
                                                                        this.config.replay_gain,
                                                                        this.config.peq.clone(),
                                                                        this.config.crossfeed,
                                                                    );
                                                                }
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(lang.tr("平直", "Flat")),
                                                )
                                                .child(
                                                    div()
                                                        .id("peq-harman")
                                                        .cursor_pointer()
                                                        .h(px(24.0))
                                                        .px(px(8.0))
                                                        .rounded(px(6.0))
                                                        .bg(if is_harman {
                                                            rgba(0xFFFF_FF1F)
                                                        } else {
                                                            rgba(0xFFFF_FF0C)
                                                        })
                                                        .border_1()
                                                        .border_color(if is_harman {
                                                            rgba(0xFFB5_4766)
                                                        } else {
                                                            rgba(0x0000_0000)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(11.0))
                                                        .text_color(if is_harman {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(TEXT_SECONDARY)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.config.peq =
                                                                    crate::audio_dsp::PeqConfig::harman_reference();
                                                                save_config(&this.config);
                                                                if let Some(eng) = this.engine() {
                                                                    eng.update_audio_dsp(
                                                                        this.config.replay_gain,
                                                                        this.config.peq.clone(),
                                                                        this.config.crossfeed,
                                                                    );
                                                                }
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child("Harman"),
                                                )
                                                .child(
                                                    div()
                                                        .id("peq-autoeq")
                                                        .cursor_pointer()
                                                        .h(px(24.0))
                                                        .px(px(8.0))
                                                        .rounded(px(6.0))
                                                        .bg(if peq_on && !is_harman {
                                                            rgba(0xFFFF_FF1F)
                                                        } else {
                                                            rgba(0xFFFF_FF0C)
                                                        })
                                                        .border_1()
                                                        .border_color(if peq_on && !is_harman {
                                                            rgba(0xFFB5_4766)
                                                        } else {
                                                            rgba(0x0000_0000)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(11.0))
                                                        .text_color(if peq_on && !is_harman {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(TEXT_SECONDARY)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                Self::open_autoeq_dialog(
                                                                    this.win_handle,
                                                                    this.config.lang(),
                                                                    cx,
                                                                );
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child("AutoEQ…"),
                                                ),
                                        )
                                })
                                .child(self.setting_toggle_row(
                                    "sw-crossfeed",
                                    icons::AUDIO_LINES,
                                    lang.tr(
                                        "Bauer 耳机交叉馈送 (Crossfeed)",
                                        "Bauer Headphone Crossfeed",
                                    ),
                                    lang.tr(
                                        "700 Hz / 4.5 dB 消除耳机头中效应，久听不累",
                                        "700 Hz / 4.5 dB natural speaker soundstage on headphones",
                                    ),
                                    cfg.crossfeed,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.config.crossfeed;
                                        this.config.crossfeed = next;
                                        save_config(&this.config);
                                        if let Some(eng) = this.engine() {
                                            eng.update_audio_dsp(
                                                this.config.replay_gain,
                                                this.config.peq.clone(),
                                                next,
                                            );
                                        }
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(self.setting_toggle_row(
                                    "sw-visualizer",
                                    icons::HQ_OPTICAL_ON,
                                    lang.tr(
                                        "暗房实时频谱与 VU 电平表",
                                        "Darkroom FFT Spectrum & VU Meter",
                                    ),
                                    lang.tr(
                                        "音乐沉浸页 24 频段琥珀频谱与双声道 VU（关闭时 0% 占用）",
                                        "24-band amber FFT spectrum & stereo VU (0% overhead when off)",
                                    ),
                                    cfg.audio_visualizer,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.config.audio_visualizer;
                                        this.config.audio_visualizer = next;
                                        save_config(&this.config);
                                        if let Some(eng) = this.engine() {
                                            eng.set_visualizer_enabled(next);
                                        }
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(self.setting_toggle_row(
                                    "sw-auto-next",
                                    icons::NEXT,
                                    lang.tr("追剧自动连播下一集", "Auto-Next Episode"),
                                    lang.tr(
                                        "视频播完自动续播同目录下一集（Shift+N 一键跳片头 +85s）",
                                        "Auto-plays next video in folder (Shift+N skips intro +85s)",
                                    ),
                                    cfg.auto_next_episode,
                                    cx.listener(|this, _, _, cx| {
                                        this.config.auto_next_episode =
                                            !this.config.auto_next_episode;
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                // Video Color Equalizer (Brightness / Contrast / Saturation / Gamma)
                                .child({
                                    let b = self.video_brightness;
                                    let c = self.video_contrast;
                                    let s = self.video_saturation;
                                    let g = self.video_gamma;
                                    let dirty = b != 0 || c != 0 || s != 0 || g != 0;
                                    div()
                                        .px(px(12.0))
                                        .py(px(8.0))
                                        .rounded(px(10.0))
                                        .bg(rgba(0xFFFF_FF06))
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(lang.tr(
                                                            "画面色彩微调 (Video EQ)",
                                                            "Video Color Equalizer",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id("veq-reset")
                                                        .cursor_pointer()
                                                        .px(px(8.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .bg(rgba(0xFFFF_FF0C))
                                                        .hover(|st| st.bg(rgba(0xFFFF_FF1A)))
                                                        .text_size(px(10.5))
                                                        .text_color(if dirty {
                                                            rgb(ACCENT_AMBER)
                                                        } else {
                                                            rgb(TEXT_MUTED)
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.video_brightness = 0;
                                                                this.video_contrast = 0;
                                                                this.video_saturation = 0;
                                                                this.video_gamma = 0;
                                                                if let Some(eng) = this.engine() {
                                                                    eng.set_video_eq(0, 0, 0, 0);
                                                                }
                                                                cx.notify();
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                        .child(lang.tr("复位", "Reset")),
                                                ),
                                        )
                                        .child(div().flex().items_center().justify_between().gap(px(4.0)).children(
                                            [
                                                (0_usize, lang.tr("亮度", "Brt"), b),
                                                (1_usize, lang.tr("对比", "Con"), c),
                                                (2_usize, lang.tr("饱和", "Sat"), s),
                                                (3_usize, lang.tr("伽马", "Gam"), g),
                                            ]
                                            .into_iter()
                                            .map(|(idx, lbl, val)| {
                                                div()
                                                    .flex_1()
                                                    .px(px(6.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .bg(rgba(0x0608_0DFF))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .id(("veq-m", idx))
                                                            .cursor_pointer()
                                                            .px(px(4.0))
                                                            .text_size(px(11.0))
                                                            .text_color(rgb(TEXT_SECONDARY))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    match idx {
                                                                        0 => this.video_brightness = (this.video_brightness - 5).clamp(-50, 50),
                                                                        1 => this.video_contrast = (this.video_contrast - 5).clamp(-50, 50),
                                                                        2 => this.video_saturation = (this.video_saturation - 5).clamp(-50, 50),
                                                                        _ => this.video_gamma = (this.video_gamma - 5).clamp(-50, 50),
                                                                    }
                                                                    if let Some(eng) = this.engine() {
                                                                        eng.set_video_eq(
                                                                            this.video_brightness,
                                                                            this.video_contrast,
                                                                            this.video_saturation,
                                                                            this.video_gamma,
                                                                        );
                                                                    }
                                                                    cx.notify();
                                                                    cx.stop_propagation();
                                                                }),
                                                            )
                                                            .child("-"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(if val != 0 {
                                                                rgb(ACCENT_AMBER)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            })
                                                            .child(format!("{lbl}{val:+}")),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(("veq-p", idx))
                                                            .cursor_pointer()
                                                            .px(px(4.0))
                                                            .text_size(px(11.0))
                                                            .text_color(rgb(TEXT_SECONDARY))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    match idx {
                                                                        0 => this.video_brightness = (this.video_brightness + 5).clamp(-50, 50),
                                                                        1 => this.video_contrast = (this.video_contrast + 5).clamp(-50, 50),
                                                                        2 => this.video_saturation = (this.video_saturation + 5).clamp(-50, 50),
                                                                        _ => this.video_gamma = (this.video_gamma + 5).clamp(-50, 50),
                                                                    }
                                                                    if let Some(eng) = this.engine() {
                                                                        eng.set_video_eq(
                                                                            this.video_brightness,
                                                                            this.video_contrast,
                                                                            this.video_saturation,
                                                                            this.video_gamma,
                                                                        );
                                                                    }
                                                                    cx.notify();
                                                                    cx.stop_propagation();
                                                                }),
                                                            )
                                                            .child("+"),
                                                    )
                                            }),
                                        ))
                                })
                                .child(self.setting_toggle_row(
                                    "sw-auto-hdr",
                                    icons::HQ_OPTICAL_ON,
                                    lang.tr(
                                        "全屏自动开关 Windows HDR",
                                        "Auto Windows HDR Switch in Fullscreen",
                                    ),
                                    lang.tr(
                                        "HDR 影片全屏自动点亮系统 HDR，退出自动还原 SDR",
                                        "Enables Windows HDR for fullscreen HDR video and restores SDR on exit",
                                    ),
                                    cfg.auto_hdr_switch,
                                    cx.listener(|this, _, _, cx| {
                                        this.config.auto_hdr_switch = !this.config.auto_hdr_switch;
                                        if !this.config.auto_hdr_switch {
                                            let _ = this.display_ctrl.lock().restore_hdr();
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(self.setting_toggle_row(
                                    "sw-auto-rr",
                                    icons::GAUGE,
                                    lang.tr(
                                        "全屏自动匹配显示器刷新率",
                                        "Auto Fullscreen Refresh-Rate Match",
                                    ),
                                    lang.tr(
                                        "24p/50p 电影全屏自动切整数倍 Hz，消除 3:2 顿挫",
                                        "Matches monitor Hz to exact video FPS multiples (24/50/60/120Hz)",
                                    ),
                                    cfg.auto_refresh_rate,
                                    cx.listener(|this, _, _, cx| {
                                        this.config.auto_refresh_rate =
                                            !this.config.auto_refresh_rate;
                                        if !this.config.auto_refresh_rate {
                                            this.display_ctrl.lock().restore_refresh_rate();
                                        }
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .child(self.setting_toggle_row(
                                    "sw-resume",
                                    icons::CLOCK,
                                    lang.tr(
                                        "自动记忆并恢复上次播放进度",
                                        "Auto-Remember & Resume Playback Position",
                                    ),
                                    lang.tr(
                                        "下次打开媒体自动续播至离开位置",
                                        "Automatically resumes files where you left off",
                                    ),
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
                                    icons::LAYERS,
                                    lang.tr(
                                        "同目录媒体自动加入播放列表",
                                        "Auto-Queue Sibling Files in Folder",
                                    ),
                                    lang.tr(
                                        "打开本地视频或音乐时自动扫描同文件夹",
                                        "Scans folder for adjacent video or audio tracks",
                                    ),
                                    cfg.auto_folder_playlist,
                                    cx.listener(|this, _, _, cx| {
                                        this.config.auto_folder_playlist =
                                            !this.config.auto_folder_playlist;
                                        save_config(&this.config);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }),
                                ))
                                .when(self.snapshot.has_media, |list| {
                                    list.child(self.setting_toggle_row(
                                        "sw-stats-nerds",
                                        icons::ACTIVITY,
                                        lang.tr(
                                            "详细统计信息 (Stats for Nerds)",
                                            "Stats for Nerds Overlay",
                                        ),
                                        lang.tr(
                                            "显示实时码率、读取活动、缓冲健康与帧同步曲线 (右键 / I)",
                                            "Live bitrate, read activity, buffer health & sync (Right-Click / I)",
                                        ),
                                        self.show_stats,
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_stats_for_nerds(cx);
                                            cx.stop_propagation();
                                        }),
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .px(px(11.0))
                                .py(px(6.5))
                                .rounded(px(10.0))
                                .bg(rgb(SURFACE_SLATE))
                                .border_1()
                                .border_color(rgb(BORDER_HAIRLINE))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("jump-to-about-row")
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.settings_tab = SettingsTab::About;
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            img(ImageSource::Image(self.mark_amber.clone()))
                                                .w(px(26.0))
                                                .h(px(26.0)),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(SharedString::from(format!(
                                                            "Saker v{APP_VERSION}"
                                                        ))),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(ACCENT_AMBER))
                                                        .child(lang.tr(
                                                            "查看版本与检查更新 →",
                                                            "Version info & Check for updates →",
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .when(has_history, |row| {
                                            row.child(
                                                div()
                                                    .id("clear-history-settings-btn")
                                                    .cursor_pointer()
                                                    .px(px(10.0))
                                                    .py(px(6.0))
                                                    .rounded(px(7.0))
                                                    .bg(rgba(0xFFFF_FF12))
                                                    .hover(|s| s.bg(rgba(0xFFFF_FF20)))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.history.clear();
                                                            save_history(&this.history);
                                                            let msg = this.config.lang().tr(
                                                                "已清空播放记录",
                                                                "Cleared playback history",
                                                            );
                                                            this.show_osd(icons::TRASH, msg, cx);
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                                    .child(lang.tr("清空记录", "Clear History")),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("default-app-btn")
                                                .cursor_pointer()
                                                .px(px(11.0))
                                                .py(px(6.0))
                                                .rounded(px(7.0))
                                                .bg(rgb(ACCENT_AMBER))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(ACCENT_INK))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    open_external_url(
                                                        "ms-settings:defaultapps?registeredAppUser=Saker",
                                                    );
                                                    cx.stop_propagation();
                                                })
                                                .child(lang.tr("设为默认", "Set Default")),
                                        ),
                                ),
                        )
                    })
                    // TAB 2: About Page (Rich Version Metadata + Async Check for Updates)
                    .when(tab == SettingsTab::About, |card| {
                        card.child(self.render_about_tab_body(cx))
                    }),
            )
    }

    fn render_about_tab_body(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.config.lang();
        let upd = self.update_state.clone();

        let info_row = |label: &'static str, val: &'static str| {
            div()
                .py(px(6.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .text_xs()
                .child(div().text_color(rgb(TEXT_MUTED)).child(label))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(val),
                )
        };

        let store_pfn = crate::updater::msix_package_family_name();
        let (status_text, status_color) = if store_pfn.is_some() {
            (
                lang.tr(
                    "更新由 Microsoft Store 自动管理",
                    "Updates managed automatically by Microsoft Store",
                )
                .to_string(),
                rgb(0x34D399),
            )
        } else {
            match &upd {
                UpdateUiState::Idle => (
                    format!(
                        "{} · v{APP_VERSION}",
                        lang.tr("检查更新", "Check for Updates")
                    ),
                    rgb(TEXT_PRIMARY),
                ),
                UpdateUiState::Checking => (
                    lang.tr("正在校验最新版本…", "Checking latest build…")
                        .to_string(),
                    rgb(ACCENT_AMBER),
                ),
                UpdateUiState::UpToDate(v) => (
                    format!("{} · v{v}", lang.tr("已是最新版本", "Up to date")),
                    rgb(0x34D399),
                ),
                UpdateUiState::Available(avail) => {
                    let action = if avail.supports_in_app_self_update() {
                        lang.tr("一键更新", "Install Now")
                    } else {
                        lang.tr("点击下载", "Download")
                    };
                    (
                        format!(
                            "{} v{} · {action}",
                            lang.tr("发现新版本", "Update available"),
                            avail.version
                        ),
                        rgb(ACCENT_INK),
                    )
                }
                UpdateUiState::Downloading {
                    version,
                    downloaded,
                    total,
                } => {
                    let dl_mb = (*downloaded as f64) / (1024.0 * 1024.0);
                    let txt = if let Some(tot) = total.filter(|&t| t > 0) {
                        let tot_mb = (tot as f64) / (1024.0 * 1024.0);
                        let pct = ((*downloaded as f64 / tot as f64) * 100.0).clamp(0.0, 100.0);
                        format!(
                            "{} v{version} · {pct:.0}% ({dl_mb:.1} / {tot_mb:.1} MB)",
                            lang.tr("正在下载", "Downloading")
                        )
                    } else {
                        format!(
                            "{} v{version} · {dl_mb:.1} MB",
                            lang.tr("正在下载", "Downloading")
                        )
                    };
                    (txt, rgb(ACCENT_AMBER))
                }
                UpdateUiState::Verifying { version } => (
                    format!(
                        "{} v{version} (SHA-256)…",
                        lang.tr("正在校验签名", "Verifying")
                    ),
                    rgb(ACCENT_AMBER),
                ),
                UpdateUiState::Installing { version } => (
                    format!(
                        "{} v{version}…",
                        lang.tr("校验通过 · 正在安装并重启", "Verified · Installing")
                    ),
                    rgb(0x34D399),
                ),
                UpdateUiState::Offline(err) => (
                    format!(
                        "{} ({err})",
                        lang.tr("无法连接更新服务", "Update check unavailable")
                    ),
                    rgb(0xFCA5A5),
                ),
            }
        };

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            // Hero Brand Header
            .child(
                div()
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(rgb(SURFACE_SLATE))
                    .border_1()
                    .border_color(rgba(0xFFFF_FF12))
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(
                        div()
                            .w(px(54.0))
                            .h(px(54.0))
                            .flex_shrink_0()
                            .rounded(px(14.0))
                            .bg(rgb(SURFACE_OBSIDIAN))
                            .border_1()
                            .border_color(rgba(0xFFFF_FF22))
                            .shadow(subtle_shadow())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(ImageSource::Image(self.mark_amber.clone()))
                                    .w(px(34.0))
                                    .h(px(34.0)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .font(self.display_font.clone())
                                            .text_size(px(20.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Saker"),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(1.5))
                                            .rounded(px(999.0))
                                            .bg(rgba(0xFFB5_4724))
                                            .border_1()
                                            .border_color(rgba(0xFFB5_4766))
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(ACCENT_AMBER))
                                            .child(SharedString::from(format!("v{APP_VERSION}"))),
                                    )
                                    .child(
                                        div()
                                            .px(px(7.0))
                                            .py(px(1.5))
                                            .rounded(px(999.0))
                                            .bg(rgba(0xFFFF_FF10))
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(if store_pfn.is_some() {
                                                "Microsoft Store"
                                            } else {
                                                "x64 Native"
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(lang.tr(
                                        "零唤醒 · 零拷贝 4K HDR 原生影院与无损音乐播放器",
                                        "Zero-Wakeup, Zero-Copy 4K HDR Native Cinema & Music Player",
                                    )),
                            ),
                    ),
            )
            // Update 1: Mach Edge-Scan Full-Width Hardware Update Button (zero AI sparkles, no ✓!)
            .child({
                if let Some(pfn) = store_pfn {
                    let store_uri = format!("ms-windows-store://pdp/?PFN={pfn}");
                    div()
                        .id("open-ms-store-btn")
                        .cursor_pointer()
                        .h(px(38.0))
                        .px(px(14.0))
                        .rounded(px(8.0))
                        .bg(rgba(0x34D3_9914))
                        .border_1()
                        .border_color(rgba(0x34D3_997A))
                        .hover(|s| s.opacity(0.92))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(status_color)
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            open_external_url(&store_uri);
                            cx.stop_propagation();
                        })
                        .child(icon(icons::UPDATE_ARROW, 14.0, status_color))
                        .child(SharedString::from(status_text))
                } else {
                    let is_scanning = matches!(
                        upd,
                        UpdateUiState::Checking | UpdateUiState::Verifying { .. }
                    );
                    let is_uptodate = matches!(
                        upd,
                        UpdateUiState::UpToDate(_) | UpdateUiState::Installing { .. }
                    );
                    let dl_progress: Option<f32> = match &upd {
                        UpdateUiState::Downloading {
                            downloaded, total, ..
                        } => Some(total.filter(|&t| t > 0).map_or(0.15, |t| {
                            (*downloaded as f64 / t as f64).clamp(0.02, 1.0) as f32
                        })),
                        _ => None,
                    };
                    let avail_update = match &upd {
                        UpdateUiState::Available(avail) => Some(avail.clone()),
                        _ => None,
                    };
                    let has_avail = avail_update.is_some();
                    // Oscillating 2px amber laser-scan position (0.0 ..= 0.65) while Checking/Verifying
                    let laser_left = self.update_scan_started_at.map_or(0.0_f32, |t| {
                        let phase = (t.elapsed().as_secs_f32() / 0.68) % 2.0;
                        let tri = if phase <= 1.0 { phase } else { 2.0 - phase };
                        tri * 0.65
                    });

                    div()
                        .id("check-updates-btn")
                        .relative()
                        .overflow_hidden()
                        .cursor_pointer()
                        .h(px(38.0))
                        .px(px(14.0))
                        .rounded(px(8.0))
                        .bg(if has_avail {
                            rgba(0xFFB5_47FF)
                        } else if is_uptodate {
                            rgba(0x34D3_9914)
                        } else {
                            rgba(0x1519_24FF)
                        })
                        .border_1()
                        .border_color(if has_avail {
                            rgba(0xFFE4_ACFF)
                        } else if is_uptodate {
                            rgba(0x34D3_997A)
                        } else if is_scanning || dl_progress.is_some() {
                            rgba(0xFFB5_4773)
                        } else {
                            rgba(0xFFFF_FF21)
                        })
                        .hover(|s| s.opacity(0.94))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(status_color)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(ref avail) = avail_update {
                                    this.trigger_update_install(avail.clone(), cx);
                                } else {
                                    this.trigger_update_check(cx);
                                }
                                cx.stop_propagation();
                            }),
                        )
                        .child(icon(icons::UPDATE_ARROW, 14.0, status_color))
                        .child(SharedString::from(status_text))
                        .when_some(dl_progress, |btn, pct| {
                            btn.child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .w(gpui::relative(pct))
                                    .h(px(2.5))
                                    .bg(rgb(ACCENT_AMBER)),
                            )
                        })
                        .when(is_scanning, |btn| {
                            btn.child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left(gpui::relative(laser_left))
                                    .w(gpui::relative(0.35))
                                    .h(px(2.0))
                                    .bg(linear_gradient(
                                        90.0,
                                        linear_color_stop(rgba(0xFFB5_4700), 0.0),
                                        linear_color_stop(rgba(0xFFF4_D6FF), 0.5),
                                    )),
                            )
                        })
                }
            })
            // Version & Architecture Metadata Table
            .child(
                div()
                    .rounded(px(10.0))
                    .bg(rgb(SURFACE_SLATE))
                    .border_1()
                    .border_color(rgba(0xFFFF_FF0F))
                    .flex()
                    .flex_col()
                    .child(info_row(
                        lang.tr("应用版本", "Version"),
                        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
                            concat!(
                                env!("CARGO_PKG_VERSION"),
                                " (macOS Apple Silicon · Metal & NEON)"
                            )
                        } else if cfg!(target_arch = "aarch64") {
                            concat!(env!("CARGO_PKG_VERSION"), " (Windows ARM64 · NEON Fat-LTO)")
                        } else {
                            concat!(
                                env!("CARGO_PKG_VERSION"),
                                " (Windows x86_64 · Fat-LTO Release)"
                            )
                        },
                    ))
                    .child(div().h(px(1.0)).mx(px(12.0)).bg(rgba(0xFFFF_FF0B)))
                    .child(info_row(
                        lang.tr("图形引擎", "UI Engine"),
                        if cfg!(target_os = "macos") {
                            "Zed GPUI 0.2.2 (Apple Metal · VideoToolbox)"
                        } else {
                            "Zed GPUI 0.2.2 (Direct3D 11 / DirectComposition)"
                        },
                    ))
                    .child(div().h(px(1.0)).mx(px(12.0)).bg(rgba(0xFFFF_FF0B)))
                    .child(info_row(
                        lang.tr("媒体内核", "Media Core"),
                        "Pure-Rust MF/D3D11 Optical + libmpv Fallback",
                    ))
                    .child(div().h(px(1.0)).mx(px(12.0)).bg(rgba(0xFFFF_FF0B)))
                    .child(info_row(
                        lang.tr("音频输出", "Audio Output"),
                        "Windows WASAPI (Shared & Bit-Perfect Exclusive)",
                    ))
                    .child(div().h(px(1.0)).mx(px(12.0)).bg(rgba(0xFFFF_FF0B)))
                    .child(info_row(
                        lang.tr("开源许可", "License & Build"),
                        "GPL-3.0 · Rust 2024 Edition",
                    )),
            )
            // Footer Actions: Copy Diagnostic Version Info | GitHub & Releases
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("copy-about-info-btn")
                            .cursor_pointer()
                            .px(px(12.0))
                            .h(px(30.0))
                            .rounded(px(7.0))
                            .bg(rgba(0xFFFF_FF12))
                            .hover(|s| s.bg(rgba(0xFFFF_FF20)))
                            .flex()
                            .items_center()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    let summary = format!(
                                        "Saker v{APP_VERSION} (x86_64-pc-windows, Rust 2024, GPUI 0.2.2, libmpv vo=gpu-next d3d11va, WASAPI)"
                                    );
                                    cx.write_to_clipboard(ClipboardItem::new_string(summary));
                                    let msg = this.config.lang().tr(
                                        "已复制版本信息到剪贴板",
                                        "Copied version info to clipboard",
                                    );
                                    this.show_osd(icons::CHECK, msg, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(lang.tr("复制版本信息", "Copy Version Info")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("open-github-btn")
                                    .cursor_pointer()
                                    .px(px(12.0))
                                    .h(px(30.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(0xFFFF_FF10))
                                    .hover(|s| s.bg(rgba(0xFFFF_FF1E)))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        open_external_url(REPO_HOME_URL);
                                        cx.stop_propagation();
                                    })
                                    .child("GitHub"),
                            )
                            .child(
                                div()
                                    .id("open-releases-btn")
                                    .cursor_pointer()
                                    .px(px(12.0))
                                    .h(px(30.0))
                                    .rounded(px(7.0))
                                    .bg(rgba(0xFFFF_FF14))
                                    .hover(|s| s.bg(rgba(0xFFFF_FF22)))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        open_external_url(RELEASES_PAGE_URL);
                                        cx.stop_propagation();
                                    })
                                    .child(lang.tr("发行说明", "Release Notes")),
                            ),
                    ),
            )
    }

    fn setting_toggle_row(
        &self,
        id: &'static str,
        icon_path: &'static str,
        title: &'static str,
        subtitle: &'static str,
        is_on: bool,
        on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let _ = self;
        div()
            .id(id)
            .cursor_pointer()
            .px(px(12.0))
            .py(px(4.5))
            .rounded(px(10.0))
            .bg(rgb(SURFACE_SLATE))
            .border_1()
            .border_color(rgba(0xFFFF_FF0D))
            .hover(|st| st.bg(rgb(SURFACE_RESUME)))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .on_mouse_down(MouseButton::Left, on_click)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(icon(
                        icon_path,
                        15.0,
                        if is_on {
                            rgb(ACCENT_AMBER)
                        } else {
                            rgb(TEXT_MUTED)
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(subtitle),
                            ),
                    ),
            )
            // Toggle 2: Camera Hardware Detent Switch (48×22 darkroom trough + 3×10 amber LED + physical detent knob)
            .child(
                div()
                    .relative()
                    .w(px(48.0))
                    .h(px(22.0))
                    .flex_shrink_0()
                    .rounded(px(5.0))
                    .bg(rgb(0x0D1017))
                    .border_1()
                    .border_color(if is_on {
                        rgba(0xFFB5_478C)
                    } else {
                        rgba(0xFFFF_FF24)
                    })
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .ml(px(6.0))
                            .w(px(3.0))
                            .h(px(10.0))
                            .rounded(px(1.5))
                            .bg(if is_on {
                                rgb(ACCENT_AMBER)
                            } else {
                                rgba(0xFFFF_FF2E)
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(2.0))
                            .left(px(if is_on { 22.0 } else { 2.0 }))
                            .w(px(22.0))
                            .h(px(16.0))
                            .rounded(px(3.0))
                            .bg(if is_on {
                                rgb(ACCENT_AMBER)
                            } else {
                                rgb(0x2A3142)
                            })
                            .border_1()
                            .border_color(if is_on {
                                rgb(0xFFE4AC)
                            } else {
                                rgba(0xFFFF_FF29)
                            }),
                    ),
            )
    }

    // =========================================================================
    // Right-Click Context Menu (Clean & Minimal: Play/Pause, Open, PiP, Stats for Nerds)
    // =========================================================================
    fn render_context_menu(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.config.lang();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width);
        let win_h = f32::from(vp.height);
        let menu_w = 228.0_f32;
        let menu_h = if self.snapshot.is_audio_only {
            162.0_f32
        } else {
            196.0_f32
        };
        let x = self
            .context_menu_pos
            .0
            .clamp(8.0, (win_w - menu_w - 8.0).max(8.0));
        let y = self
            .context_menu_pos
            .1
            .clamp(38.0, (win_h - menu_h - 8.0).max(38.0));
        let is_paused = self.snapshot.is_paused;
        let is_audio = self.snapshot.is_audio_only;
        let stats_on = self.show_stats;
        let pip_on = self.is_pip;

        let item = |id: &'static str,
                    ic: &'static str,
                    label: &'static str,
                    hint: &'static str,
                    checked: bool| {
            div()
                .id(id)
                .cursor_pointer()
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .hover(|st| st.bg(rgba(0xFFFF_FF14)))
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(12.5))
                .text_color(if checked {
                    rgb(ACCENT_AMBER)
                } else {
                    rgb(TEXT_PRIMARY)
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.0))
                        .child(icon(
                            ic,
                            13.5,
                            if checked {
                                rgb(ACCENT_AMBER)
                            } else {
                                rgb(TEXT_SECONDARY)
                            },
                        ))
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .when(checked, |r| {
                            r.child(icon(icons::CHECK, 12.0, rgb(ACCENT_AMBER)))
                        })
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child(hint),
                        ),
                )
        };

        div()
            .id("player-context-menu")
            .occlude()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(menu_w))
            .p(px(6.0))
            .rounded(px(10.0))
            .bg(rgba(0x0E12_1BEB))
            .border_1()
            .border_color(rgba(0xFFFF_FF22))
            .shadow(elevated_shadow())
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                item(
                    "ctx-play-pause",
                    if is_paused { icons::PLAY } else { icons::PAUSE },
                    if is_paused {
                        lang.tr("继续播放", "Resume")
                    } else {
                        lang.tr("暂停播放", "Pause")
                    },
                    "Space",
                    false,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.active_popover = ActivePopover::None;
                        this.toggle_play_or_replay(cx);
                        cx.stop_propagation();
                    }),
                ),
            )
            .child(
                item(
                    "ctx-open-file",
                    icons::UPLOAD,
                    lang.tr("打开文件…", "Open File…"),
                    "O",
                    false,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.active_popover = ActivePopover::None;
                        Self::open_file_dialog(this.win_handle, lang, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
            )
            .child(
                item(
                    "ctx-open-url",
                    icons::PLUS,
                    lang.tr("打开网络链接…", "Open URL…"),
                    "Ctrl+U",
                    false,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.open_url_dialog(cx);
                        cx.stop_propagation();
                    }),
                ),
            )
            .when(!is_audio, |m| {
                m.child(
                    item(
                        "ctx-pip",
                        icons::PIP_ENTER,
                        lang.tr("画中画模式", "Picture in Picture"),
                        "P",
                        pip_on,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.active_popover = ActivePopover::None;
                            this.toggle_pip(window, cx);
                            cx.stop_propagation();
                        }),
                    ),
                )
            })
            .child(div().my(px(2.0)).h(px(1.0)).bg(rgba(0xFFFF_FF14)))
            .child(
                item(
                    "ctx-stats-nerds",
                    icons::ACTIVITY,
                    lang.tr("统计信息 (Stats for Nerds)", "Stats for Nerds"),
                    "I",
                    stats_on,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.active_popover = ActivePopover::None;
                        this.toggle_stats_for_nerds(cx);
                        cx.stop_propagation();
                    }),
                ),
            )
    }

    // =========================================================================
    // YouTube-Style High-Density `Stats for Nerds` Overlay (Right-Click or `I`)
    // =========================================================================
    fn render_stats_overlay(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        const LABEL_W: f32 = 126.0;
        const STRIP_W: f32 = 180.0; // 60 contiguous 3px columns = 180px solid chart!
        const STRIP_H: f32 = 13.0;

        let s = &self.snapshot;
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width).round() as i32;
        let vp_h = f32::from(vp.height).round() as i32;
        let scale = window.scale_factor();

        let file_name = Path::new(s.file_path.as_ref())
            .file_name()
            .map_or_else(|| s.title.to_string(), |n| n.to_string_lossy().into_owned());
        let pipeline = if s.is_audio_only {
            format!("vid=no · {}", s.current_ao)
        } else if s.is_zero_copy() {
            format!(
                "dcomp-1hwnd · {} · {} (Zero-Copy)",
                s.current_vo, s.hwdec_current
            )
        } else if !s.hwdec_current.is_empty() && s.hwdec_current.as_ref() != "no" {
            format!("dcomp-1hwnd · {} · {}", s.current_vo, s.hwdec_current)
        } else {
            format!("dcomp-1hwnd · {} · sw-decode", s.current_vo)
        };
        let media_id_line = format!("{file_name} / {pipeline}");

        let viewport_frames_line = if s.is_audio_only {
            format!("{vp_w}x{vp_h}*{scale:.2} / 0 video frames (0% video GPU)")
        } else {
            let total_frames = s.rendered_frames.max(s.dropped_frames);
            format!(
                "{vp_w}x{vp_h}*{scale:.2} / {} dropped of {total_frames}",
                s.dropped_frames
            )
        };

        let res_line = if s.is_audio_only {
            let sr = if s.audio_samplerate > 0 {
                format!("{} Hz", s.audio_samplerate)
            } else {
                "— Hz".into()
            };
            let ch = if s.audio_channels > 0 {
                format!("{}ch", s.audio_channels)
            } else {
                "2ch".into()
            };
            let fmt = if s.audio_format.is_empty() {
                "pcm"
            } else {
                &s.audio_format
            };
            format!(
                "Audio Stream / {sr} · {ch} ({fmt} · {})",
                if s.audio_exclusive {
                    "Exclusive"
                } else {
                    "Shared"
                }
            )
        } else {
            let phys_w = (vp_w as f32 * scale).round() as i32;
            let phys_h = (vp_h as f32 * scale).round() as i32;
            let disp_hz = if s.display_fps > 1.0 {
                s.display_fps
            } else {
                s.fps
            };
            format!(
                "{}x{}@{:.2} / {phys_w}x{phys_h}@{disp_hz:.2}",
                s.video_width, s.video_height, s.fps
            )
        };

        let vol_line = {
            let v_str = if s.is_muted {
                format!("0% (Muted from {:.0}%)", s.volume)
            } else {
                format!("{:.0}%", s.volume)
            };
            let khz = if s.audio_samplerate > 0 {
                format!("{:.1} kHz", f64::from(s.audio_samplerate) / 1000.0)
            } else {
                "— kHz".into()
            };
            format!(
                "{v_str} / {} ({khz} · A-V {:+.3}s · {:.2}x)",
                s.current_ao, s.av_sync, s.speed
            )
        };

        let codecs_line = {
            let vc = if s.is_audio_only {
                "none (vid=no)".to_string()
            } else if s.video_codec.is_empty() {
                "—".to_string()
            } else if !s.hwdec_current.is_empty() && s.hwdec_current.as_ref() != "no" {
                format!("{} ({})", s.video_codec, s.hwdec_current)
            } else {
                s.video_codec.to_string()
            };
            let ac = if s.audio_codec.is_empty() {
                "none".to_string()
            } else if s.audio_channels > 0 {
                format!("{} ({}ch)", s.audio_codec, s.audio_channels)
            } else {
                s.audio_codec.to_string()
            };
            format!("{vc} / {ac}")
        };

        let color_line = if s.is_audio_only {
            "sRGB / Audio-Only Stage".to_string()
        } else {
            let prim = if s.color_primaries.is_empty() {
                "bt.709"
            } else {
                &s.color_primaries
            };
            let trc = if s.color_gamma.is_empty() {
                "bt.709"
            } else {
                &s.color_gamma
            };
            let pix = if s.pixel_format.is_empty() {
                String::new()
            } else if s.is_hdr() {
                format!(" ({} · HDR)", s.pixel_format)
            } else {
                format!(" ({})", s.pixel_format)
            };
            format!("{prim} / {trc}{pix}")
        };

        let sync_mode = if s.display_resample {
            "display-resample"
        } else {
            "audio"
        };
        let system_line = format!(
            "CPU {:.1}% · RAM {:.1} MB · sync:{sync_mode} · pos:{:.2}/{:.2}s",
            s.cpu_percent, s.ram_mb, s.position, s.duration
        );
        let date_line = format_local_stats_date();

        let text_row = |label: &'static str, value: String| {
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(px(11.5))
                .line_height(px(15.5))
                .child(
                    div()
                        .w(px(LABEL_W))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xF1F5F9))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(rgb(0xE2E8F0))
                        .child(SharedString::from(value)),
                )
        };

        // Contiguous 0-gap YouTube-style two-tone area strip (`Stream Bitrate` & `Buffer Health`)
        // Zero heap allocations: reads lock-free `TelemetryRing<64>` straight onto stack `[f32; GRAPH_SAMPLES]`!
        let area_strip_row = |label: &'static str,
                              ring: &TelemetryRing<64>,
                              ceil_floor: f32,
                              base_hex: u32,
                              crest_hex: u32,
                              text: SharedString| {
            let mut raw = [0.0_f32; 64];
            let count = ring.copy_chronological(&mut raw);
            let window_start = count.saturating_sub(GRAPH_SAMPLES);
            let slice = &raw[window_start..count];
            let peak = slice.iter().copied().fold(ceil_floor, f32::max) * 1.15;
            let pad = GRAPH_SAMPLES.saturating_sub(slice.len());
            let seed_ratio = slice
                .first()
                .copied()
                .map_or(0.0, |v| (v / peak).clamp(0.0, 1.0));
            let mut ratios = [seed_ratio; GRAPH_SAMPLES];
            for (i, &v) in slice.iter().enumerate() {
                ratios[pad + i] = (v / peak).clamp(0.0, 1.0);
            }

            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(px(11.5))
                .line_height(px(15.5))
                .child(
                    div()
                        .w(px(LABEL_W))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xF1F5F9))
                        .child(label),
                )
                .child(
                    div()
                        .w(px(STRIP_W))
                        .h(px(STRIP_H))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .bg(rgb(0x090D14))
                        .flex()
                        .items_end()
                        .children(ratios.into_iter().map(|r| {
                            let total_h = if r <= 0.005 {
                                0.0
                            } else {
                                (r * STRIP_H).clamp(2.0, STRIP_H)
                            };
                            let crest_h = (total_h * 0.44).round();
                            let base_h = (total_h - crest_h).max(0.0);
                            div()
                                .w(px(4.0))
                                .h(px(total_h))
                                .flex()
                                .flex_col()
                                .when(crest_h > 0.5, |c| {
                                    c.child(div().w_full().h(px(crest_h)).bg(rgb(crest_hex)))
                                })
                                .when(base_h > 0.5, |c| {
                                    c.child(div().w_full().h(px(base_h)).bg(rgb(base_hex)))
                                })
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(rgb(0xF1F5F9))
                        .child(text),
                )
        };

        // Contiguous 0-gap dark activity pulse strip (`Network / Disk Activity`) — 100% stack-allocated!
        let activity_strip_row =
            |label: &'static str, ring: &TelemetryRing<64>, text: SharedString| {
                let mut raw = [0.0_f32; 64];
                let count = ring.copy_chronological(&mut raw);
                let window_start = count.saturating_sub(GRAPH_SAMPLES);
                let slice = &raw[window_start..count];
                let peak = slice.iter().copied().fold(64.0_f32, f32::max);
                let pad = GRAPH_SAMPLES.saturating_sub(slice.len());
                let mut heights = [0.0_f32; GRAPH_SAMPLES];
                for (i, &v) in slice.iter().enumerate() {
                    let h = if v <= 0.2 {
                        0.0
                    } else {
                        ((v / peak).clamp(0.0, 1.0).sqrt() * STRIP_H).clamp(3.0, STRIP_H)
                    };
                    heights[pad + i] = h;
                }

                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(11.5))
                    .line_height(px(15.5))
                    .child(
                        div()
                            .w(px(LABEL_W))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xF1F5F9))
                            .child(label),
                    )
                    .child(
                        div()
                            .w(px(STRIP_W))
                            .h(px(STRIP_H))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .bg(rgb(0x030508))
                            .flex()
                            .items_end()
                            .children(
                                heights
                                    .into_iter()
                                    .map(|bh| div().w(px(4.0)).h(px(bh)).bg(rgb(0x5EC2B7))),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(0xF1F5F9))
                            .child(text),
                    )
            };

        let bitrate_text = if s.total_bitrate_kbps > 0.5 {
            SharedString::from(format_u64_unit_stack(
                s.total_bitrate_kbps.round() as u64,
                " Kbps",
            ))
        } else {
            SharedString::new_static("0 Kbps")
        };
        let read_text = SharedString::from(format_u64_unit_stack(
            s.read_speed_kbs.max(0.0).round() as u64,
            " KB/s",
        ));
        let buf_text = SharedString::from(format_secs_2dp_stack(s.cache_ahead_secs));

        div()
            .id("stats-overlay")
            .occlude()
            .absolute()
            .left(px(self.stats_pos.0))
            .top(px(self.stats_pos.1))
            .w(px(504.0))
            .max_w(gpui::relative(0.95))
            .px(px(14.0))
            .py(px(10.0))
            .rounded(px(6.0))
            .bg(rgba(0x1013_19DF))
            .border_1()
            .border_color(rgba(0xFFFF_FF1A))
            .shadow(subtle_shadow())
            .cursor_grab()
            .flex()
            .flex_col()
            .gap(px(2.5))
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
            // Row 1: Media / Engine + inline `[X]` button (no bloated title bar!)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(11.5))
                    .line_height(px(15.5))
                    .child(
                        div()
                            .w(px(LABEL_W))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xF1F5F9))
                            .child("Media / Engine"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(0xE2E8F0))
                            .child(SharedString::from(media_id_line)),
                    )
                    .child(
                        div()
                            .id("close-stats-btn")
                            .cursor_pointer()
                            .px(px(4.0))
                            .rounded(px(4.0))
                            .hover(|st| st.bg(rgba(0xFFFF_FF1E)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xE2E8F0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.is_dragging_stats = false;
                                    this.show_stats = false;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child("[X]"),
                    ),
            )
            .child(text_row("Viewport / Frames", viewport_frames_line))
            .child(text_row("Current / Optimal Res", res_line))
            .child(text_row("Volume / Audio", vol_line))
            .child(text_row("Codecs", codecs_line))
            .child(text_row("Color", color_line))
            .child(area_strip_row(
                "Stream Bitrate",
                &self.bitrate_history,
                128.0,
                0x2B6CB0,
                0x5EC2B7,
                bitrate_text,
            ))
            .child(activity_strip_row(
                "Read Activity",
                &self.read_history,
                read_text,
            ))
            .child(area_strip_row(
                "Buffer Health",
                &self.buffer_history,
                10.0,
                0xE59856,
                0xDCE68B,
                buf_text,
            ))
            .child(text_row("System / Sync", system_line))
            .child(text_row("Date", date_line))
    }
}

impl Focusable for PlayerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Drain lock-free SPSC VRAM reclamation ring so evicted DirectXAtlas tiles free immediately!
        while let Some(evicted_tex) = self.thumbnailer.pop_evicted_texture() {
            let _ = window.drop_image(evicted_tex);
        }

        // Synchronize Auto Windows HDR & Fullscreen Refresh Rate (`0` syscalls unless state changed!)
        self.sync_display_hardware_for_window(window.is_fullscreen());

        // Cache Music Mode `"Artist · Album"` line once per track change (`0` allocs on 165Hz render!)
        if self.snapshot.is_audio_only
            && !self.snapshot.artist.is_empty()
            && !self.snapshot.album.is_empty()
            && (self.cached_music_subtitle.0 != self.snapshot.artist
                || self.cached_music_subtitle.1 != self.snapshot.album)
        {
            self.cached_music_subtitle = (
                self.snapshot.artist.clone(),
                self.snapshot.album.clone(),
                SharedString::from(format!(
                    "{} · {}",
                    self.snapshot.artist, self.snapshot.album
                )),
            );
        }

        let has_media = self.snapshot.has_media;
        let is_audio = self.snapshot.is_audio_only;
        let show_video_chrome = self.show_chrome
            || self.snapshot.is_paused
            || self.drawer_open
            || self.active_popover != ActivePopover::None;
        let osd = self.osd.clone();

        let pure_fullscreen_mpo = has_media
            && !is_audio
            && window.is_fullscreen()
            && !show_video_chrome
            && !self.show_stats
            && self.osd.is_none()
            && self.active_sub_cues.is_empty();

        let move_listener = cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
            // Direct 1:1 Win32 `SetWindowPos` dragging on the video canvas (Windowed, Maximized & PiP)
            if let Some(mut drag) = this.canvas_drag {
                if ev.pressed_button == Some(MouseButton::Left) && !window.is_fullscreen() {
                    if drag.boost_activated {
                        // Ignore slight hand tremor while holding Left-Button Speed Boost!
                        this.last_activity = Instant::now();
                        return;
                    }
                    let scale = window.scale_factor();
                    let cx_phys = (f32::from(ev.position.x) * scale).round() as i32;
                    let cy_phys = (f32::from(ev.position.y) * scale).round() as i32;
                    let dx = cx_phys - drag.anchor_phys_x;
                    let dy = cy_phys - drag.anchor_phys_y;
                    if drag.active {
                        if (dx != 0 || dy != 0)
                            && let Some(hwnd) = this.gpui_hwnd
                        {
                            step_hwnd_drag_by_client_delta(hwnd, dx, dy);
                        }
                        this.last_activity = Instant::now();
                        return;
                    } else if dx * dx + dy * dy >= 25 {
                        if let Some(hwnd) = this.gpui_hwnd {
                            if !this.is_pip && is_hwnd_maximized(hwnd) {
                                let (nax, nay) = restore_maximized_for_drag(hwnd, cx_phys, cy_phys);
                                drag.anchor_phys_x = nax;
                                drag.anchor_phys_y = nay;
                                drag.active = true;
                                this.canvas_drag = Some(drag);
                            } else {
                                drag.active = true;
                                this.canvas_drag = Some(drag);
                                step_hwnd_drag_by_client_delta(hwnd, dx, dy);
                            }
                        }
                        this.last_activity = Instant::now();
                        return;
                    }
                } else {
                    this.canvas_drag = None;
                }
            }
            // Guard against sticky drag if left button was released while cursor was outside the window!
            if ev.pressed_button != Some(MouseButton::Left) {
                if this.is_dragging_seek {
                    this.finish_seek_drag(cx);
                }
                this.is_dragging_volume = false;
                this.is_dragging_stats = false;
            }
            if this.is_dragging_seek {
                let vp = window.viewport_size();
                let rel = this.seek_ratio_from_window_x(
                    f32::from(vp.width),
                    f32::from(vp.height),
                    f32::from(ev.position.x),
                );
                this.update_seek_drag(rel, cx);
                return;
            }
            if this.is_dragging_volume {
                let vp = window.viewport_size();
                this.apply_volume_from_mouse_x(
                    f32::from(vp.width),
                    f32::from(vp.height),
                    f32::from(ev.position.x),
                    cx,
                );
                return;
            }
            if this.is_dragging_stats {
                let win_size = window.viewport_size();
                let max_x = (f32::from(win_size.width) - 512.0).max(8.0);
                let max_y = (f32::from(win_size.height) - 230.0).max(38.0);
                this.stats_pos = (
                    (f32::from(ev.position.x) - this.stats_drag_anchor.0).clamp(8.0, max_x),
                    (f32::from(ev.position.y) - this.stats_drag_anchor.1).clamp(38.0, max_y),
                );
                cx.notify();
                return;
            }
            if this.seek_hover_ratio.is_some() {
                let h = f32::from(window.viewport_size().height);
                let y = f32::from(ev.position.y);
                let outside = if this.snapshot.is_audio_only {
                    (y - h * 0.65).abs() > 90.0
                } else {
                    y < h - 96.0
                };
                if outside {
                    this.seek_hover_ratio = None;
                    cx.notify();
                }
            }
            if this.snapshot.has_media {
                this.wake_chrome(cx);
            }
        });
        let up_listener = cx.listener(|this, _: &MouseUpEvent, _, cx| {
            let boost_released = this.release_hold_speed_boost(cx);
            if let Some(drag) = this.canvas_drag.take()
                && !drag.active
                && !drag.boost_activated
                && !boost_released
            {
                // Released in place before hold-boost threshold without dragging => plain click
                if drag.toggle_pause_on_click {
                    this.toggle_play_or_replay(cx);
                } else {
                    this.wake_chrome(cx);
                }
            }
            if this.is_dragging_seek {
                this.finish_seek_drag(cx);
            }
            this.is_dragging_stats = false;
            this.is_dragging_volume = false;
        });

        div()
            .id("saker-root")
            .track_focus(&self.focus_handle)
            .font(self.ui_font.clone())
            .size_full()
            .relative()
            .bg(if has_media && !is_audio {
                if pure_fullscreen_mpo {
                    rgba(0x0000_0000)
                } else {
                    // Non-zero alpha (2/255 in BGRA8) ensures Windows DWM DirectComposition routes
                    // 100% of real physical mouse clicks & drags to `gpui_hwnd` in Windowed & PiP modes!
                    rgba(0x0000_0002)
                }
            } else {
                rgba(0x080A_0FFF)
            })
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(Self::handle_key_up))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.handle_drop(paths, cx);
            }))
            // Scheme C: Sub-50ms Cold-Boot Top-Edge 120ms Amber Horizon Flash (0 Hz once elapsed!)
            .when_some(self.boot_flash_at, |root, t| {
                let p = (t.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
                let alpha = if p < 0.45 {
                    1.0
                } else {
                    1.0 - (p - 0.45) / 0.55
                };
                let width_frac = (0.12 + 0.88 * (1.0 - (1.0 - p).powi(3))).clamp(0.12, 1.0);
                let left_frac = (1.0 - width_frac) * 0.5;
                root.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(gpui::relative(left_frac))
                        .w(gpui::relative(width_frac))
                        .h(px(2.0))
                        .opacity(alpha)
                        .bg(linear_gradient(
                            90.0,
                            linear_color_stop(rgba(0xFFB5_4700), 0.0),
                            linear_color_stop(rgba(0xFFF4_D6FF), 0.5),
                        )),
                )
            })
            // Window-wide capture listeners so `.occlude()` foreground overlays (`video-osc-capsule`,
            // `stats-overlay`, PiP controls) never block active seekbar, volume, or stats dragging!
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                move_listener(ev, window, cx);
                            }
                        });
                        window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Capture
                                && ev.button == MouseButton::Left
                            {
                                up_listener(ev, window, cx);
                            }
                        });
                    },
                )
                .absolute()
                .w(px(0.0))
                .h(px(0.0)),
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
                // Ctrl+Wheel: Smooth GPU video zoom (`-0.5 ..= +1.5`, Ctrl+0 resets to 100%)
                if ev.modifiers.control && !this.snapshot.is_audio_only {
                    let step = if dy > 0.0 { 0.05 } else { -0.05 };
                    this.video_zoom = (this.video_zoom + step).clamp(-0.5, 1.5);
                    if let Some(eng) = this.engine() {
                        eng.set_video_zoom(this.video_zoom);
                    }
                    let pct = (2.0_f64.powf(this.video_zoom) * 100.0).round();
                    this.show_osd(
                        icons::HQ_OPTICAL_ON,
                        format!(
                            "{}: {pct:.0}%",
                            this.config.lang().tr("画面缩放", "Video Zoom")
                        ),
                        cx,
                    );
                    cx.notify();
                    return;
                }
                if let Some(eng) = this.engine() {
                    let delta = if dy > 0.0 { 5.0 } else { -5.0 };
                    eng.adjust_volume(delta);
                    let v = eng.hot().volume();
                    this.snapshot.volume = v;
                    if delta > 0.0 {
                        this.snapshot.is_muted = false;
                    }
                    if this.snapshot.is_audio_only {
                        cx.notify();
                    } else {
                        let lbl = this.config.lang().tr("音量", "Volume");
                        this.show_osd_bar(
                            volume_icon_for(false, v),
                            format!("{lbl} {v:.0}%"),
                            (v / 100.0) as f32,
                            cx,
                        );
                    }
                }
            }))
            // Page 1: Minimal IINA-Inspired Welcome
            .when(!has_media, |el| el.child(self.render_welcome(window, cx)))
            // Page 3: Immersive Centered Music Mode
            .when(has_media && is_audio, |el| {
                el.child(self.render_music_view(window, cx))
            })
            // Page 2: Zero-Copy Video Playback Mode
            .when(has_media && !is_audio, |el| {
                el.when(
                    !show_video_chrome && !window.is_fullscreen() && !self.is_pip,
                    |v| {
                        // Invisible top drag strip when chrome is hidden so window dragging always works on pixel 1!
                        v.child(
                            div()
                                .absolute()
                                .top(px(5.0))
                                .left(px(44.0))
                                .right(px(172.0))
                                .h(px(31.0))
                                .window_control_area(WindowControlArea::Drag)
                                .block_mouse_except_scroll(),
                        )
                    },
                )
                .child(
                    div()
                        .id("video-hit-surface")
                        .absolute()
                        .when(self.is_pip, |s| {
                            // Full-canvas PiP surface (leaving 5px outer resize border). Press-and-drag
                            // moves the window natively via `SC_DRAGMOVE`; foreground controls occlude it.
                            s.top(px(5.0)).bottom(px(5.0)).left(px(5.0)).right(px(5.0))
                        })
                        .when(!self.is_pip, |s| {
                            s.top(px(36.0)).bottom_0().left_0().right_0()
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                if this.active_popover != ActivePopover::None {
                                    this.active_popover = ActivePopover::None;
                                    this.sync_subtitle_margin();
                                    cx.notify();
                                    return;
                                }
                                if this.drawer_open {
                                    this.drawer_open = false;
                                    this.sync_subtitle_margin();
                                    cx.notify();
                                    return;
                                }
                                if ev.click_count >= 2 {
                                    let _ = this.release_hold_speed_boost(cx);
                                    this.canvas_drag = None;
                                    if this.is_pip {
                                        this.toggle_pip(window, cx);
                                    } else {
                                        // Undo the first click's pause toggle so fullscreen entry never pauses playback!
                                        this.toggle_play_or_replay(cx);
                                        window.toggle_fullscreen();
                                        if let Some(h) = this.video_host() {
                                            h.sync_now();
                                        }
                                    }
                                    return;
                                }
                                this.press_seq_counter = this.press_seq_counter.wrapping_add(1);
                                let seq = this.press_seq_counter;
                                let scale = window.scale_factor();
                                this.canvas_drag = Some(CanvasDragState {
                                    anchor_phys_x: (f32::from(ev.position.x) * scale).round()
                                        as i32,
                                    anchor_phys_y: (f32::from(ev.position.y) * scale).round()
                                        as i32,
                                    active: false,
                                    toggle_pause_on_click: !this.is_pip,
                                    press_seq: seq,
                                    boost_activated: false,
                                });
                                if !this.is_pip && !this.snapshot.is_paused {
                                    let win_handle = this.win_handle;
                                    cx.spawn(async move |weak, cx| {
                                        cx.background_executor()
                                            .timer(Duration::from_millis(230))
                                            .await;
                                        let _ =
                                            update_view_safe(win_handle, &weak, cx, |view, cx| {
                                                if let Some(mut d) = view.canvas_drag
                                                    && d.press_seq == seq
                                                    && !d.active
                                                    && !view.snapshot.is_paused
                                                {
                                                    d.boost_activated = true;
                                                    view.canvas_drag = Some(d);
                                                    view.engage_hold_speed_boost(cx);
                                                }
                                            })
                                            .await;
                                    })
                                    .detach();
                                }
                                this.wake_chrome(cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                this.context_menu_pos =
                                    (f32::from(ev.position.x), f32::from(ev.position.y));
                                this.active_popover = ActivePopover::ContextMenu;
                                this.wake_chrome(cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
                .when(!self.active_sub_cues.is_empty(), |v| {
                    v.child(self.render_native_subtitle_overlay(window, show_video_chrome))
                })
                .when(show_video_chrome || self.chrome_alpha > 0.01, |v| {
                    v.child(self.render_video_osc(window, cx))
                })
                .when(self.drawer_open, |v| v.child(self.render_right_drawer(cx)))
                .when(show_video_chrome || self.chrome_alpha > 0.01, |v| {
                    v.child(self.render_video_top_bar(window, cx))
                })
            })
            // Stats for Nerds Overlay (works in BOTH Video & Music Mode!)
            .when(has_media && self.show_stats, |el| {
                el.child(self.render_stats_overlay(window, cx))
            })
            // Right-Click Player Context Menu
            .when(
                has_media && self.active_popover == ActivePopover::ContextMenu,
                |el| el.child(self.render_context_menu(window, cx)),
            )
            // Preferences Modal (`⚙` or Ctrl+,)
            .when(self.active_popover == ActivePopover::Settings, |el| {
                el.child(self.render_settings_modal(cx))
            })
            // Open URL Modal (`打开链接…` or Ctrl+U)
            .when(self.active_popover == ActivePopover::OpenUrl, |el| {
                el.child(self.render_open_url_modal(cx))
            })
            // Lightning Music Library & Play-Next Queue Modal (`Ctrl+K` or top-bar Music icon)
            .when(self.active_popover == ActivePopover::Library, |el| {
                el.child(self.render_library_modal(cx))
            })
            // Pinned Top-Center Amber Hold-to-Boost Capsule (`长按左键 / →` 瞬时倍速快进)
            .when(self.hold_boost_prev_speed.is_some(), |el| {
                let boost_tenths = (self.hold_boost_active_speed * 10.0).round() as i32;
                let boost_txt: SharedString = match (self.config.lang(), boost_tenths) {
                    (UiLang::ZhCn, 20) => SharedString::new_static("2.0× 倍速快进中"),
                    (UiLang::ZhCn, 25) => SharedString::new_static("2.5× 倍速快进中"),
                    (UiLang::ZhCn, 30) => SharedString::new_static("3.0× 倍速快进中"),
                    (UiLang::En, 20) => SharedString::new_static("2.0× Speed Boost"),
                    (UiLang::En, 25) => SharedString::new_static("2.5× Speed Boost"),
                    (UiLang::En, 30) => SharedString::new_static("3.0× Speed Boost"),
                    (UiLang::ZhCn, _) => SharedString::from(format!(
                        "{:.1}× 倍速快进中",
                        self.hold_boost_active_speed
                    )),
                    (UiLang::En, _) => SharedString::from(format!(
                        "{:.1}× Speed Boost",
                        self.hold_boost_active_speed
                    )),
                };
                el.child(
                    div()
                        .absolute()
                        .top(px(48.0))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .h(px(34.0))
                                .px(px(15.0))
                                .rounded(px(999.0))
                                .bg(rgba(0x0E12_1BE8))
                                .border_1()
                                .border_color(rgba(0xFFB5_47B8))
                                .shadow(subtle_shadow())
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .child(icon(icons::FORWARD, 13.0, rgb(ACCENT_AMBER)))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(ACCENT_AMBER))
                                        .child(boost_txt),
                                ),
                        ),
                )
            })
            // Centered Top Glass OSD Pill
            .when_some(
                osd.filter(|_| self.hold_boost_prev_speed.is_none()),
                |el, msg| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(48.0))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .h(px(36.0))
                                    .px(px(16.0))
                                    .rounded(px(999.0))
                                    .bg(rgba(GLASS_OBSIDIAN))
                                    .border_1()
                                    .border_color(rgba(GLASS_BORDER))
                                    .shadow(subtle_shadow())
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(icon(msg.icon_path, 14.0, rgb(ACCENT_AMBER)))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(SharedString::from(msg.text)),
                                    )
                                    .when_some(msg.bar_ratio, |pill, ratio| {
                                        pill.child(
                                            div()
                                                .w(px(56.0))
                                                .h(px(3.0))
                                                .rounded(px(2.0))
                                                .bg(rgba(0xFFFF_FF33))
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(gpui::relative(ratio))
                                                        .rounded(px(2.0))
                                                        .bg(rgb(ACCENT_AMBER)),
                                                ),
                                        )
                                    }),
                            ),
                    )
                },
            )
    }
}

// =============================================================================
// Font Scheme A (Segoe UI Variable + Noto Sans SC + Tabular Numerals `tnum`)
// =============================================================================

fn saker_ui_font() -> Font {
    Font {
        family: "Segoe UI Variable Text".into(),
        features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            "Noto Sans SC".into(),
            "Microsoft YaHei UI".into(),
        ])),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    }
}

fn saker_display_font() -> Font {
    Font {
        family: "Segoe UI Variable Display".into(),
        features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            "Noto Sans SC".into(),
            "Microsoft YaHei UI".into(),
        ])),
        weight: FontWeight::SEMIBOLD,
        style: FontStyle::Normal,
    }
}

/// Re-entrancy-proof async `PlayerView` update on GPUI 0.2.2!
///
/// Why this exists: GPUI's `AsyncApp::update_entity` (`WeakEntity::update`) calls
/// `app.borrow_mut()` directly, which panics (`BorrowMutError`) if Windows happens to dispatch
/// `WM_GPUI_TASK_DISPATCHED_ON_MAIN_THREAD` inside ANY nested Win32/COM/IME/resize modal pump
/// while an input handler already holds `AppCell`. By routing through `cx.update_window`, we use
/// GPUI's non-panicking `app.try_borrow_mut()?` and back off cleanly by 16ms if temporarily busy.
async fn update_view_safe<R>(
    win_handle: AnyWindowHandle,
    this: &WeakEntity<PlayerView>,
    cx: &mut AsyncApp,
    f: impl FnOnce(&mut PlayerView, &mut Context<PlayerView>) -> R,
) -> Option<R> {
    let mut f_opt = Some(f);
    for _ in 0..32 {
        let strong = this.upgrade()?;
        let mut out: Option<R> = None;
        let res = cx.update_window(win_handle, |_, _, app| {
            if let Some(cb) = f_opt.take() {
                out = Some(strong.update(app, cb));
            }
        });
        if res.is_ok() {
            return out;
        }
        cx.background_executor()
            .timer(Duration::from_millis(16))
            .await;
    }
    None
}

/// Non-panicking synchronous read of `PlayerView` inside async foreground loops (`app.try_borrow_mut()`).
fn try_read_view<R>(
    win_handle: AnyWindowHandle,
    this: &WeakEntity<PlayerView>,
    cx: &mut AsyncApp,
    f: impl FnOnce(&PlayerView, &App) -> R,
) -> Option<R> {
    let strong = this.upgrade()?;
    let mut f_opt = Some(f);
    let mut out: Option<R> = None;
    let _ = cx.update_window(win_handle, |_, _, app| {
        if let Some(cb) = f_opt.take() {
            out = Some(cb(strong.read(app), app));
        }
    });
    out
}

fn read_clipboard_trimmed(cx: &mut Context<PlayerView>) -> Option<String> {
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn is_remote_url(s: &str) -> bool {
    s.starts_with("http://")
        || s.starts_with("https://")
        || s.starts_with("rtsp://")
        || s.starts_with("rtmp://")
        || s.starts_with("mms://")
}

fn elevated_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, 0.62),
            offset: point(px(0.0), px(16.0)),
            blur_radius: px(40.0),
            spread_radius: px(-8.0),
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, 0.42),
            offset: point(px(0.0), px(4.0)),
            blur_radius: px(12.0),
            spread_radius: px(-2.0),
        },
    ]
}

fn subtle_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0.0, 0.0, 0.0, 0.48),
        offset: point(px(0.0), px(6.0)),
        blur_radius: px(18.0),
        spread_radius: px(-4.0),
    }]
}

fn volume_icon_for(muted: bool, volume: f64) -> &'static str {
    if muted || volume < 1.0 {
        icons::VOL_MUTE
    } else if volume <= 55.0 {
        icons::VOL_LOW
    } else {
        icons::VOL_HIGH
    }
}

fn extract_win32_hwnd(window: &Window) -> Result<isize, String> {
    let handle = HasWindowHandle::window_handle(window)
        .map_err(|e| format!("Failed to read raw window handle: {e}"))?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Ok(h.hwnd.get()),
        RawWindowHandle::AppKit(h) => Ok(h.ns_view.as_ptr() as isize),
        _ => Err("Unsupported window handle".into()),
    }
}

/// Holds the user's exact target seek position during `libmpv`'s asynchronous `hr-seek` decode
/// window (`<= 750ms`) so stale pre-seek or backward GOP keyframe `OBS_TIME_POS` updates never
/// cause a visual backward snap on mouse release.
fn settle_seek_position(
    live_pos: f64,
    duration: f64,
    is_paused: bool,
    guard: &mut Option<(f64, Instant)>,
    now: Instant,
) -> f64 {
    let Some((target, settled_at)) = *guard else {
        return live_pos;
    };
    let elapsed = now.saturating_duration_since(settled_at);
    if elapsed >= Duration::from_millis(750) {
        *guard = None;
        return live_pos;
    }
    let near_eof = duration > 0.5 && target >= duration - 0.5 && live_pos >= duration - 0.85;
    let caught_up = if is_paused {
        (live_pos - target).abs() <= 0.35 || near_eof
    } else {
        (live_pos >= target - 0.25 && live_pos <= target + 1.8) || near_eof
    };
    if caught_up {
        *guard = None;
        live_pos
    } else {
        target
    }
}

fn format_time(secs: f64) -> String {
    format_timestamp_stack(secs, false, false)
        .as_str()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_time_formatting() -> Result<(), &'static str> {
        if format_time(0.0) != "0:00" || format_time(65.9) != "1:05" {
            return Err("format_time sub-hour mismatch");
        }
        if format_time(3661.0) != "1:01:01" {
            return Err("format_time hour mismatch");
        }
        if format_timestamp_stack(5.0, false, true).as_str() != "00:05"
            || format_timestamp_stack(295.0, false, true).as_str() != "04:55"
        {
            return Err("format_timestamp_stack padded mismatch");
        }
        Ok(())
    }

    #[test]
    fn test_responsive_music_column_and_slider_math() -> Result<(), &'static str> {
        let std_ml = MusicLayout::compute(900.0, 560.0);
        if (std_ml.col_w - 324.0).abs() > 0.01 || (std_ml.art_max - 232.0).abs() > 0.01 {
            return Err("900x560 default music window should use 324px col and 232px cover");
        }
        let max_4k = MusicLayout::compute(2560.0, 1392.0);
        if (max_4k.art_max - 400.0).abs() > 0.01 || (max_4k.col_w - 472.0).abs() > 0.01 {
            return Err(
                "2560x1392 4K maximized music window should scale cover to 400px and col to 472px",
            );
        }
        let tiny = MusicLayout::compute(260.0, 270.0);
        if (tiny.col_w - 236.0).abs() > 0.01 || tiny.show_art {
            return Err("mini-player should clamp column to 236px and hide cover cleanly");
        }
        // Center of window should map to 0.50 ratio on symmetric music seek/volume track at 4K too
        let col_left = (2560.0 - max_4k.col_w) * 0.5;
        let track_left = col_left + max_4k.time_col_w + MUSIC_SEEK_GAP;
        let track_w = (max_4k.col_w - (max_4k.time_col_w + MUSIC_SEEK_GAP) * 2.0).max(1.0);
        let mid_ratio = ((1280.0 - track_left) / track_w).clamp(0.0, 1.0);
        if (mid_ratio - 0.5).abs() > 0.001 {
            return Err("4K maximized music slider midpoint should map to 50%");
        }
        let date_str = format_local_stats_date();
        if !date_str.contains("GMT") {
            return Err("Stats for Nerds date formatter should include GMT offset");
        }
        Ok(())
    }

    #[test]
    fn test_seek_settle_guard_prevents_backward_keyframe_snap() -> Result<(), &'static str> {
        if APP_VERSION != "1.4.0" {
            return Err("Expected Saker release version to be 1.4.0");
        }
        let t0 = Instant::now();
        let mut guard = Some((84.2_f64, t0));

        // 1. Stale pre-drag or preceding GOP keyframe (e.g. 78.0s while hr-seek decodes to 84.2s)
        // MUST be pinned to 84.2s so the seekbar never snaps backward on mouse release!
        let held = settle_seek_position(
            78.0,
            240.0,
            false,
            &mut guard,
            t0 + Duration::from_millis(45),
        );
        if (held - 84.2).abs() > 1e-6 || guard.is_none() {
            return Err("Guard failed to hold target against stale GOP keyframe");
        }

        // 2. Once libmpv hr-seek catches up to 84.25s, guard clears automatically and yields live time!
        let live = settle_seek_position(
            84.25,
            240.0,
            false,
            &mut guard,
            t0 + Duration::from_millis(120),
        );
        if (live - 84.25).abs() > 1e-6 || guard.is_some() {
            return Err("Guard did not release once hr-seek caught up");
        }

        // 3. Even if a malformed stream never reaches target, guard expires cleanly after 750ms.
        let mut timeout_guard = Some((120.0_f64, t0));
        let expired = settle_seek_position(
            110.0,
            240.0,
            true,
            &mut timeout_guard,
            t0 + Duration::from_millis(760),
        );
        if (expired - 110.0).abs() > 1e-6 || timeout_guard.is_some() {
            return Err("Guard should expire cleanly after 750ms");
        }
        Ok(())
    }

    /// Regression test for Bug #1 (`欢迎页打开按钮 不能用`):
    /// When the caller thread has COM initialized as MTA (`COINIT_MULTITHREADED`, like GPUI's
    /// `background_executor` worker pool), `CoInitializeEx(COINIT_APARTMENTTHREADED)` fails on the
    /// same thread (`RPC_E_CHANGED_MODE = 0x80010106 < 0`), whereas spawning a fresh OS thread
    /// allows `CoInitializeEx(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)` (used by `rfd`)
    /// to succeed with `S_OK` / `S_FALSE` (`>= 0`).
    #[cfg(target_os = "windows")]
    #[cfg(target_os = "windows")]
    #[test]
    fn test_sta_com_succeeds_on_dedicated_os_thread_from_mta_caller() -> Result<(), &'static str> {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

        type CoInitExFn = unsafe extern "system" fn(*const std::ffi::c_void, u32) -> i32;
        type CoUninitFn = unsafe extern "system" fn();

        const COINIT_MULTITHREADED: u32 = 0x0;
        const COINIT_APARTMENTTHREADED: u32 = 0x2;
        const COINIT_DISABLE_OLE1DDE: u32 = 0x4;

        let ole32_utf16: Vec<u16> = "ole32.dll\0".encode_utf16().collect();
        // SAFETY: Loads standard Windows `ole32.dll` and resolves `CoInitializeEx` / `CoUninitialize`.
        let (co_init, co_uninit): (CoInitExFn, CoUninitFn) = unsafe {
            let hmod = LoadLibraryW(ole32_utf16.as_ptr());
            if hmod.is_null() {
                return Err("Failed to load ole32.dll");
            }
            let Some(p_init) = GetProcAddress(hmod, c"CoInitializeEx".as_ptr().cast::<u8>()) else {
                return Err("Missing CoInitializeEx");
            };
            let Some(p_uninit) = GetProcAddress(hmod, c"CoUninitialize".as_ptr().cast::<u8>())
            else {
                return Err("Missing CoUninitialize");
            };
            (
                std::mem::transmute::<unsafe extern "system" fn() -> isize, CoInitExFn>(p_init),
                std::mem::transmute::<unsafe extern "system" fn() -> isize, CoUninitFn>(p_uninit),
            )
        };

        // Simulate GPUI MTA worker thread:
        // SAFETY: Standard per-thread COM MTA init + balanced uninit.
        let mta_hr = unsafe { co_init(std::ptr::null(), COINIT_MULTITHREADED) };
        // On this MTA thread, STA init MUST fail with RPC_E_CHANGED_MODE (< 0):
        // SAFETY: Verifies MTA->STA conflict on same thread.
        let same_thread_sta_hr = unsafe {
            co_init(
                std::ptr::null(),
                COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
            )
        };

        // Now spawn a dedicated fresh OS thread (our fix in `open_file_dialog`):
        let handle = std::thread::Builder::new()
            .name("test-sta-dialog".into())
            .spawn(move || {
                // SAFETY: Fresh thread has uninitialized COM apartment; STA init succeeds (`>= 0`).
                let hr = unsafe {
                    co_init(
                        std::ptr::null(),
                        COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
                    )
                };
                if hr >= 0 {
                    // SAFETY: Balanced `CoUninitialize` for successful `CoInitializeEx`.
                    unsafe { co_uninit() };
                }
                hr
            })
            .map_err(|_| "Failed to spawn dedicated STA thread")?;

        let dedicated_sta_hr = handle.join().map_err(|_| "Dedicated STA thread panicked")?;

        if mta_hr >= 0 {
            // SAFETY: Balanced `CoUninitialize` for initial MTA `CoInitializeEx`.
            unsafe { co_uninit() };
        }

        if same_thread_sta_hr >= 0 {
            return Err("Expected STA init on MTA thread to fail with RPC_E_CHANGED_MODE");
        }
        if dedicated_sta_hr < 0 {
            return Err("Dedicated OS thread STA COM initialization failed");
        }
        Ok(())
    }
}
