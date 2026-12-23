mod cinema;
mod music;
mod overlays;
mod popovers;
mod settings;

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
    PlaybackChoices, SakerConfig, UiLang, WatchHistoryEntry, is_audio_path, load_config,
    load_history, lookup_resume_position, record_watch_progress, save_config, save_history,
    save_history_async_eco,
};
use crate::thumbnailer::ThumbnailEngine;
use crate::updater::{
    APP_VERSION, AvailableUpdate, DISCUSSIONS_PAGE_URL, ISSUES_PAGE_URL, RELEASES_PAGE_URL,
    REPO_HOME_URL, UpdateCheckResult, UpdateDownloadEvent, check_github_updates_blocking,
    download_and_verify_update_blocking, launch_silent_installer, open_external_url,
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

// Video OSC & Music Bar Geometry (shared between layout and pixel-exact hit-testing)
const VIDEO_OSC_PAD_X: f32 = 24.0;
const VIDEO_TIME_COL_W: f32 = 54.0;
const VIDEO_SEEK_GAP: f32 = 12.0;

const MUSIC_OSC_PAD_X: f32 = 24.0;
const MUSIC_SEEK_GAP: f32 = 12.0;
const VOL_TRACK_W: f32 = 92.0;

/// Responsive Music Mode geometry shared across rendering & pixel-exact mouse hit-testing!
/// Smoothly adapts across 4 viewport regimes:
/// 1. Mini-Player (`460×270`) -> hides cover, crisp compact controls
/// 2. Compact (`600×350`) -> scaled cover, zero overlap
/// 3. Standard (`900×560`) -> Apple Music Split stage (`250px` cover + right lyrics)
/// 4. Maximized / 4K Fullscreen (`2560×1392`) -> `368px` cover + edge-to-edge 2-row transparent bar
#[derive(Clone, Copy, Debug)]
struct MusicLayout {
    time_col_w: f32,
    time_sz: f32,
    art_max: f32,
    art_radius: f32,
    art_mb: f32,
    show_art: bool,
    title_sz: f32,
    sub_sz: f32,
    prev_next_sz: f32,
    mode_icon_sz: f32,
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

        let prev_next_sz = (18.0 + 2.0 * expand_t).round();
        let mode_icon_sz = (15.5 + 2.0 * expand_t).round();

        Self {
            time_col_w,
            time_sz,
            art_max,
            art_radius,
            art_mb,
            show_art,
            title_sz,
            sub_sz,
            prev_next_sz,
            mode_icon_sz,
        }
    }
}

const MARK_AMBER_BYTES: &[u8] = include_bytes!("../../assets/brand/saker-mark-amber.png");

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
    ContextMenu,
    Diagnostics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DrawerTab {
    Chapters,
    Queue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsTab {
    General,
    Video,
    Audio,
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
    bitmaps: Vec<crate::rust_subtitle::SubtitleBitmap>,
}

impl CachedSubtitleLayout {
    fn clear(&mut self) {
        self.top.clear();
        self.mid.clear();
        self.bot.clear();
        self.bitmaps.clear();
    }

    fn rebuild_from(&mut self, cues: &[crate::rust_subtitle::ActiveSubtitleCue]) {
        self.clear();
        for c in cues {
            if let Some(ref bmp) = c.bitmap {
                self.bitmaps.push(bmp.clone());
                continue;
            }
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct EffectiveSubtitleLayout {
    pub(super) scale: f32,
    pub(super) pos: i32,
    pub(super) margin_y: i64,
}

impl Default for EffectiveSubtitleLayout {
    fn default() -> Self {
        Self {
            scale: 1.0,
            pos: 100,
            margin_y: 8,
        }
    }
}

/// Active drag mode for the macOS-parity On-Canvas Interactive Subtitle Editor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum SubtitleDragMode {
    #[default]
    None,
    Move,
    ResizeCorner {
        sign_x: f32,
        sign_y: f32,
    },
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
    pending_restore: Option<(String, PlaybackChoices, Instant)>,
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
    pub(super) effective_sub_layout: EffectiveSubtitleLayout,
    last_sub_fit_key: (u32, u32, u32, u32, bool),
    /// Retired `NativeVideoHost` instances kept strictly on the GPUI UI thread until their old
    /// `RustVideoEngine` Presenter confirms swapchain release (Win32 `DestroyWindow` thread rule!).
    retired_hosts: Vec<(
        Arc<crate::rust_video::RustVideoEngine>,
        Arc<NativeVideoHost>,
    )>,
    pending_host_sync: Arc<AtomicBool>,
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
    format_popup_until: Option<Instant>,
    last_format_sig: String,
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

    // OS System Media Transport Controls (Windows SMTC + macOS MPNowPlayingInfoCenter), lazily attached on first playback
    media_controls: Option<crate::platform::media_controls::SystemMediaController>,
    media_controls_tx: Sender<crate::platform::media_controls::MediaControlEvent>,

    // macOS-parity Direct-Manipulation On-Canvas Subtitle Editor & NAS/WebDAV/Jellyfin browser
    is_dragging_subtitle: bool,
    sub_drag_mode: SubtitleDragMode,
    sub_drag_moved: bool,
    sub_drag_start_x: f32,
    sub_drag_start_y: f32,
    sub_drag_start_pos: i32,
    sub_drag_start_scale: f32,
    sub_drag_start_margin: f32,
    sub_drag_start_lines: usize,
    sub_drag_start_native_gpui: bool,
    last_seen_sub_lines: usize,
    sub_wheel_accum: f32,
    sub_save_seq: u64,
    sub_direct_adjust_open: bool,
    open_request_id: u64,
    remote_browse_items: Vec<crate::media_server::RemoteMediaItem>,
    remote_browse_loading: bool,
    remote_browse_error: Option<String>,
    last_fallback_note: Option<&'static str>,
    cached_diagnostics: Option<crate::diagnostics::DiagnosticReport>,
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
        let init_sub_pos = config.sub_pos;
        let init_sub_scale = config.sub_scale;
        let history = load_history();
        let (wake_tx, wake_rx) = async_channel::bounded::<WakeSignal>(16);
        let (media_controls_tx, media_controls_rx) =
            async_channel::bounded::<crate::platform::media_controls::MediaControlEvent>(16);
        crate::video_host::register_device_change_waker(wake_tx.clone());
        let gpui_hwnd = extract_win32_hwnd(window).ok();
        if let Some(hwnd) = gpui_hwnd {
            // Route title-bar / drag-strip presses straight to native Win32 window moving.
            let _ = install_native_caption_drag(hwnd);
            // Guarantee cold-launched Saker rises cleanly in front of Explorer / active apps.
            bring_hwnd_to_front(hwnd);
        }

        let handles = SharedEngineHandles {
            video_host: Arc::new(Mutex::new(None)),
            engine: Arc::new(Mutex::new(None)),
        };
        let display_ctrl = Arc::new(Mutex::new(crate::display_ctrl::DisplayController::new()));
        let thumbnailer = Arc::new(ThumbnailEngine::new(wake_tx.clone()));

        // Wire OS-level window close (Alt+F4 / Taskbar Close / WM_CLOSE) with zero deadlock!
        let close_handles = handles.clone();
        let close_display = display_ctrl.clone();
        let close_thumbs = thumbnailer.clone();
        let close_hwnd = gpui_hwnd;
        window.on_window_should_close(cx, move |_window, cx| {
            close_thumbs.clear();
            // Synchronously restore desktop refresh rate & SDR BEFORE `process::exit(0)` bypasses `Drop`!
            close_display.lock().cancel_and_restore_all();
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
                        PlaybackChoices::capture(&eng.query_tracks(), eng.sub_delay_ms()),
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

        let init_sub_layout = EffectiveSubtitleLayout {
            scale: config.sub_scale,
            pos: config.sub_pos,
            margin_y: 8,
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
            pending_restore: None,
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
            effective_sub_layout: init_sub_layout,
            last_sub_fit_key: (0, 0, 0, 0, false),
            retired_hosts: Vec::new(),
            pending_host_sync: Arc::new(AtomicBool::new(false)),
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
            format_popup_until: None,
            last_format_sig: String::new(),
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
            display_ctrl,
            last_display_sync_key: (false, false, false, 0, false, false),
            ab_loop_ui: None,
            stats_pos: (14.0, 44.0),
            is_dragging_stats: false,
            stats_drag_anchor: (0.0, 0.0),
            bitrate_history: TelemetryRing::new(),
            read_history: TelemetryRing::new(),
            buffer_history: TelemetryRing::new(),
            context_menu_pos: (0.0, 0.0),
            media_controls: None,
            media_controls_tx,
            is_dragging_subtitle: false,
            sub_drag_mode: SubtitleDragMode::None,
            sub_drag_moved: false,
            sub_drag_start_x: 0.0,
            sub_drag_start_y: 0.0,
            sub_drag_start_pos: init_sub_pos,
            sub_drag_start_scale: init_sub_scale,
            sub_drag_start_margin: 8.0,
            sub_drag_start_lines: 1,
            sub_drag_start_native_gpui: false,
            last_seen_sub_lines: 0,
            sub_wheel_accum: 0.0,
            sub_save_seq: 0,
            sub_direct_adjust_open: false,
            open_request_id: 0,
            remote_browse_items: Vec::new(),
            remote_browse_loading: false,
            remote_browse_error: None,
            last_fallback_note: None,
            cached_diagnostics: None,
        };

        // Lazy engine rule: ONLY load libmpv + D3D11 backdrop right away if launched with a file!
        if let Some(file) = initial_file {
            view.open_media_path(&file, true, false, cx);
        } else {
            // Trim cold one-shot DirectWrite/GPUI startup pages once Welcome Screen settles
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(850))
                    .await;
                crate::video_host::trim_process_working_set();
            })
            .detach();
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

        // OS System Media Transport Controls listener (Windows SMTC & macOS hardware media keys)
        let mc_win = win_handle;
        cx.spawn(async move |this, cx| {
            use crate::platform::media_controls::MediaControlEvent;
            while let Ok(ev) = media_controls_rx.recv().await {
                if this.upgrade().is_none() {
                    break;
                }
                let _ = update_view_safe(mc_win, &this, cx, |view, cx| {
                    match ev {
                        MediaControlEvent::Play => {
                            if let Some(eng) = view.engine()
                                && view.snapshot.is_paused
                            {
                                eng.toggle_pause();
                            }
                        }
                        MediaControlEvent::Pause => {
                            if let Some(eng) = view.engine()
                                && !view.snapshot.is_paused
                            {
                                eng.toggle_pause();
                            }
                        }
                        MediaControlEvent::PlayPause => {
                            if let Some(eng) = view.engine() {
                                eng.toggle_pause();
                            }
                        }
                        MediaControlEvent::Next => view.play_playlist_delta(1, cx),
                        MediaControlEvent::Previous => view.play_playlist_delta(-1, cx),
                        MediaControlEvent::Stop => view.return_to_welcome(cx),
                    }
                    view.sync_system_media_controls();
                    cx.notify();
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
            let ep = cx
                .background_executor()
                .spawn(async { crate::video_host::query_default_audio_render_endpoint_id() })
                .await;
            let _ = update_view_safe(ep_win, &this, cx, |view, _cx| {
                if view.last_default_audio_endpoint.is_none() {
                    view.last_default_audio_endpoint = ep;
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
                    if view.pending_audio_reprobe.is_some() || view.pending_restore.is_some() {
                        return Some(150);
                    }
                    let has_osd = view.osd.is_some()
                        || view.top_badges_until.is_some()
                        || view.format_popup_until.is_some();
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
                        if !view.is_dragging_seek
                            && view.synced_lyrics.is_empty()
                            && !has_osd
                            && !view.show_stats
                        {
                            // Music deck displays mm:ss whole seconds: 1Hz tick matches foobar2000 CPU!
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
                    // Reclaim any retired video hosts strictly on this GPUI UI thread even when
                    // no active engine is present (e.g. Welcome / failed fallback / paused).
                    if !view.retired_hosts.is_empty() {
                        view.retired_hosts
                            .retain(|(old_eng, _)| !old_eng.is_presenter_released());
                    }
                    // Run `host.sync_now()` strictly on the UI thread after background display/HDR switch
                    // so `saker-disp-sync` NEVER holds a strong `Arc<NativeVideoHost>` off-thread!
                    if view.pending_host_sync.swap(false, Ordering::AcqRel)
                        && let Some(host) = view.video_host()
                    {
                        host.sync_now();
                    }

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
                                view.refresh_hw_format_caps();
                                // Debounce 300ms for Bluetooth A2DP sink activation (retries up to 3.2s)
                                view.pending_audio_reprobe =
                                    Some((Instant::now() + Duration::from_millis(300), 0));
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
                                // Retry schedule: 300ms -> +700ms -> +1100ms -> +1400ms (covers slow BT A2DP handshakes up to 3.5s)
                                let next_delay_ms = match attempt {
                                    0 => Some(700),
                                    1 if on_null || cur_ep.is_none() => Some(1100),
                                    2 if on_null || cur_ep.is_none() => Some(1400),
                                    _ => None,
                                };
                                if let Some(ms) = next_delay_ms {
                                    view.pending_audio_reprobe = Some((
                                        Instant::now() + Duration::from_millis(ms),
                                        attempt + 1,
                                    ));
                                } else {
                                    view.pending_audio_reprobe = None;
                                }
                            }
                        }

                        let old_gen = view.snapshot.cold_gen;
                        // Unconditionally consume RustVideo -> Mpv fallback even if failure happened
                        // before the first UI snapshot sync (prevents silent black screen on fast fail).
                        if !hot_has_media && let Some(fb) = eng.take_mpv_fallback_request() {
                            view.last_fallback_note = Some("RustVideo->libmpv");
                            let saved_speed = eng.hot().speed();
                            // Respect the exact recovery position from the failed session (including 0.0s
                            // if the user started from the beginning) instead of re-applying stale history!
                            let resume = if fb.position > 0.5 {
                                Some(fb.position)
                            } else {
                                None
                            };
                            drop(eng);
                            if let Some(mpv_backend) =
                                view.ensure_engine_for_path_inner(&fb.path, true)
                            {
                                if let Some(host) = view.video_host() {
                                    host.set_visible(true);
                                }
                                mpv_backend.load_file(&fb.path, resume);
                                if (saved_speed - 1.0).abs() > 1e-3 {
                                    mpv_backend.set_speed(saved_speed);
                                }
                                if fb.paused {
                                    mpv_backend.toggle_pause();
                                }
                                // Sync EOF/gapless baselines to the newly created fallback backend
                                // so `0 != prev_eof_count` can never falsely skip to the next episode!
                                view.last_eof_count =
                                    mpv_backend.hot().eof_count.load(Ordering::Acquire);
                                view.last_gapless_count = mpv_backend.gapless_transition_count();
                                let _ = mpv_backend.sync_snapshot(&mut view.snapshot);
                            }
                        } else if hot_has_media != view.snapshot.has_media {
                            if let Some(host) = view.video_host() {
                                host.set_visible(hot_has_media && !hot_audio);
                            }
                            let _ = eng.sync_snapshot(&mut view.snapshot);
                            view.apply_seek_settle_guard();
                            if !hot_has_media {
                                // Stream/codec load failure recovery: return cleanly to Welcome instead of black screen!
                                view.switch_window_mode(WindowMode::Welcome, true, cx);
                                if !view.snapshot.last_error.is_empty() {
                                    let prefix = view
                                        .config
                                        .lang()
                                        .tr("无法播放该媒体", "Failed to play media");
                                    let err_msg =
                                        format!("{prefix} ({})", view.snapshot.last_error);
                                    view.init_error = Some(err_msg.clone());
                                    view.show_osd(icons::CLOSE, err_msg, cx);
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

                            if !hot_audio && old_gen != view.snapshot.cold_gen {
                                view.tracks = eng.query_tracks();
                                if view.snapshot.last_error.as_ref() == "Audio switch failed" {
                                    view.show_osd(
                                        icons::CLOSE,
                                        view.config
                                            .lang()
                                            .tr(
                                                "音轨切换失败，已保留原轨",
                                                "Audio switch failed. Kept previous track.",
                                            )
                                            .to_string(),
                                        cx,
                                    );
                                }
                            }
                            if !hot_audio && view.pending_restore.is_some() {
                                view.restore_choices(&eng);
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
                                    // 8K / 5K+ NVDEC contention guard: keep 100% of hardware video
                                    // decoder slots dedicated to primary 8K60 playback!
                                    if view.snapshot.video_width < 5120 {
                                        view.thumbnailer.set_media(
                                            &view.snapshot.file_path,
                                            view.snapshot.duration,
                                        );
                                    }
                                    // Flash HW+ / HDR10 / HQ top badges for 2.6s once video stream metadata is live!
                                    view.flash_top_badges();
                                    // Auto-fit 2-line subtitles cleanly inside the bottom black letterbox bar
                                    view.apply_auto_subtitle_fit();
                                }
                            }
                            // Refresh real display HDR & audio hardware mix capabilities ONLY on
                            // new file load or OS device/HDR change (zero periodic COM/CCD polling!).
                            if view.last_format_sig.is_empty() {
                                view.refresh_hw_format_caps();
                            }
                            if view.maybe_trigger_format_popup() {
                                changed = true;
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
                        view.sync_system_media_controls();
                        cx.notify();
                    }
                })
                .await;
            }
        })
        .detach();

        view
    }

    fn sync_system_media_controls(&mut self) {
        if !self.snapshot.has_media && self.media_controls.is_none() {
            return;
        }
        if self.media_controls.is_none() {
            let hwnd = self.gpui_hwnd.unwrap_or(0);
            self.media_controls = Some(
                crate::platform::media_controls::SystemMediaController::attach(
                    hwnd,
                    self.media_controls_tx.clone(),
                ),
            );
        }
        if let Some(ref mut mc) = self.media_controls {
            let meta = crate::platform::media_controls::MediaMetadataUpdate {
                title: self.snapshot.title.to_string(),
                artist: self.snapshot.artist.to_string(),
                album: self.snapshot.album.to_string(),
                is_music: self.snapshot.is_audio_only,
                is_playing: self.snapshot.has_media && !self.snapshot.is_paused,
                has_media: self.snapshot.has_media,
                duration_secs: self.snapshot.duration.max(0.0) as u64,
                position_secs: self.snapshot.position.max(0.0) as u64,
            };
            mc.update(&meta);
        }
    }

    /// Pure geometric black-bar snap target (`Some(100..=120)`) when the active video genuinely
    /// creates top/bottom letterbox bars inside the viewport (`vid_ar > win_ar + 0.05`).
    /// Returns `None` on full-frame `16:9` or `21:9` ultrawide viewports with no bottom black bar
    /// so PGS bitmap subtitles are never falsely snapped off-screen to `113%`.
    #[must_use]
    pub(super) fn compute_black_bar_snap_target(
        win_w: f32,
        win_h: f32,
        vid_w: u32,
        vid_h: u32,
        is_bitmap: bool,
    ) -> Option<i32> {
        if vid_w == 0 || vid_h == 0 {
            return None;
        }
        let win_ar = if win_h > 1.0 {
            win_w / win_h
        } else {
            16.0 / 9.0
        };
        let vid_ar = vid_w as f32 / vid_h as f32;
        if vid_ar <= win_ar + 0.05 {
            return None;
        }
        let (_, pos, _) =
            crate::player::compute_auto_letterbox_subtitle(win_w, win_h, vid_w, vid_h, is_bitmap);
        Some(pos.clamp(100, 135))
    }

    #[must_use]
    pub(super) fn apply_magnetic_subtitle_snap(
        raw_pos: i32,
        snap_target: Option<i32>,
        is_bitmap: bool,
    ) -> (i32, bool) {
        let (min_p, max_p) = if is_bitmap { (50, 135) } else { (20, 100) };
        let clamped = raw_pos.clamp(min_p, max_p);
        if let Some(target) = snap_target
            && (clamped - target).abs() <= 2
        {
            (target.clamp(min_p, max_p), true)
        } else {
            (clamped, false)
        }
    }

    #[must_use]
    pub(super) fn compute_corner_resize_scale(
        start_scale: f32,
        dx: f32,
        dy: f32,
        sign_x: f32,
        sign_y: f32,
    ) -> f32 {
        let radial = dx * sign_x * 0.45 + dy * sign_y * 0.90;
        (((start_scale + radial / 140.0) * 100.0).round() / 100.0).clamp(0.45, 2.00)
    }

    /// Returns `(has_live_subtitle, effective_line_count)` for the active video renderer so the
    /// draggable guide box wraps and centers 1:1 on the actual subtitle block on screen (and shows
    /// a matching 1-line or 2-line WYSIWYG centered preview when paused on a silent gap).
    #[must_use]
    pub(super) fn current_subtitle_state(&self) -> (bool, usize) {
        if !self.active_sub_cues.is_empty() {
            if !self.sub_layout_cache.bitmaps.is_empty() {
                return (true, 2);
            }
            let bot_lines: usize = self
                .sub_layout_cache
                .bot
                .iter()
                .map(|c| c.lines.len())
                .sum();
            if bot_lines > 0 {
                return (true, bot_lines.clamp(1, 4));
            }
        }
        if let Some(MediaBackend::Mpv(mpv)) = self.engine() {
            let active = mpv.hot.sub_active_lines.load(Ordering::Acquire) as usize;
            if active > 0 {
                return (true, active.clamp(1, 4));
            }
            let recent = mpv.hot.sub_recent_lines.load(Ordering::Acquire) as usize;
            if recent > 0 {
                return (false, recent.clamp(1, 3));
            }
        }
        if self.last_seen_sub_lines > 0 {
            return (false, self.last_seen_sub_lines.clamp(1, 3));
        }
        (false, 1)
    }

    /// Computes `(box_h, min_anchor, mid_100_anchor, top_anchor)` so the draggable guide box
    /// wraps the rendered subtitle block (`lines` lines at `cur_scale`) with **equal top & bottom
    /// padding** — placing the actual rendered subtitle **dead-center** inside the guide box!
    #[inline]
    fn centered_guide_box_metrics(
        overlay_h: f32,
        win_h: f32,
        cur_scale: f32,
        base_margin: f32,
        lines: usize,
        is_bitmap: bool,
        is_native_gpui: bool,
    ) -> (f32, f32, f32, f32) {
        let scale = cur_scale.clamp(0.45, 2.00);
        if is_bitmap {
            let box_h = (58.0 * (scale / 0.85)).clamp(42.0, (overlay_h * 0.36).max(42.0));
            let min_b = 4.0_f32;
            let max_b = (overlay_h - box_h - 48.0).max(min_b + 16.0);
            let top_50 = (overlay_h * 0.44).clamp(min_b + 14.0, max_b);
            let anchor_100 = (overlay_h * 0.16 - box_h * 0.5).clamp(min_b + 6.0, top_50 - 6.0);
            return (box_h, min_b, anchor_100, top_50);
        }

        let scale_720 = win_h / 720.0;
        let margin_px = base_margin * scale_720;
        let line_h = if is_native_gpui {
            (win_h * 0.033 * scale).clamp(12.0, 54.0) * 1.28
        } else {
            38.0 * scale * scale_720 * 0.88
        };
        let sub_block_h = line_h * (lines.clamp(1, 4) as f32);
        // Symmetric vertical padding `pad_y <= margin_px - 1.0` ensures that even at `pos = 100%`
        // (`sub_bottom = margin_px`), `box_bottom = margin_px - pad_y >= 1.0px` never hits a floor
        // clamp, keeping the subtitle 100.0% dead-center inside the box at every position!
        let pad_y = (margin_px - 1.0).clamp(6.0, 14.0);
        let box_h = (sub_block_h + pad_y * 2.0).clamp(42.0, (overlay_h * 0.46).max(42.0));
        let half_box = box_h * 0.5;
        let half_sub = sub_block_h * 0.5;

        let min_b = 1.0_f32;
        // Toolbar automatically flips below the guide box when near the top edge, so full
        // `overlay_h - box_h - 4.0` headroom is available — keeping 720p..4K 100% unclamped!
        let max_b = (overlay_h - box_h - 4.0).max(min_b + 16.0);
        let usable_span = (win_h - margin_px).max(120.0);

        let raw_top_20 = margin_px + 0.80 * usable_span + half_sub - half_box;
        let top_20 = raw_top_20.clamp(min_b + 12.0, max_b);
        let raw_bot_100 = margin_px + half_sub - half_box;
        let bot_100 = raw_bot_100.clamp(min_b, top_20 - 8.0);
        (box_h, min_b, bot_100, top_20)
    }

    /// Computes `(box_bottom, box_h)` centered directly on the active subtitle block's true vertical center.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compute_centered_guide_box_geometry(
        overlay_h: f32,
        win_h: f32,
        cur_scale: f32,
        base_margin: f32,
        cur_pos: i32,
        lines: usize,
        is_bitmap: bool,
        is_native_gpui: bool,
    ) -> (f32, f32) {
        let (box_h, min_b, anchor_100, top_anchor) = Self::centered_guide_box_metrics(
            overlay_h,
            win_h,
            cur_scale,
            base_margin,
            lines,
            is_bitmap,
            is_native_gpui,
        );
        if is_bitmap {
            let pos = cur_pos.clamp(50, 135);
            let bot = if pos <= 100 {
                let t = ((100 - pos) as f32 / 50.0).clamp(0.0, 1.0);
                anchor_100 + t * (top_anchor - anchor_100)
            } else {
                let t = ((pos - 100) as f32 / 35.0).clamp(0.0, 1.0);
                anchor_100 * (1.0 - t) + min_b * t
            };
            (bot, box_h)
        } else {
            let pos = cur_pos.clamp(20, 100);
            let t = ((100 - pos) as f32 / 80.0).clamp(0.0, 1.0);
            (anchor_100 + t * (top_anchor - anchor_100), box_h)
        }
    }

    /// Exact inverse of [`Self::compute_centered_guide_box_geometry`], keeping both the guide box
    /// and the centered subtitle 1:1 cursor-locked throughout vertical dragging.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compute_pos_from_centered_guide_box_bottom(
        overlay_h: f32,
        win_h: f32,
        cur_scale: f32,
        base_margin: f32,
        target_bottom: f32,
        lines: usize,
        is_bitmap: bool,
        is_native_gpui: bool,
    ) -> i32 {
        let (_, min_b, anchor_100, top_anchor) = Self::centered_guide_box_metrics(
            overlay_h,
            win_h,
            cur_scale,
            base_margin,
            lines,
            is_bitmap,
            is_native_gpui,
        );
        if is_bitmap {
            if target_bottom >= anchor_100 {
                let span = (top_anchor - anchor_100).max(1.0);
                let t = ((target_bottom - anchor_100) / span).clamp(0.0, 1.0);
                (100.0 - t * 50.0).round().clamp(50.0, 100.0) as i32
            } else {
                let span = (anchor_100 - min_b).max(1.0);
                let t = ((anchor_100 - target_bottom) / span).clamp(0.0, 1.0);
                (100.0 + t * 35.0).round().clamp(100.0, 135.0) as i32
            }
        } else {
            let span = (top_anchor - anchor_100).max(1.0);
            let t = ((target_bottom - anchor_100) / span).clamp(0.0, 1.0);
            (100.0 - t * 80.0).round().clamp(20.0, 100.0) as i32
        }
    }

    /// Computes the ideal black-bar vertical `sub_pos` target (`Some(100..=120)`) when a geometric
    /// bottom black bar exists for the current window & video dimensions.
    #[must_use]
    pub(super) fn compute_black_bar_snap_pos(&self) -> Option<i32> {
        let is_bitmap = self
            .engine()
            .is_some_and(|eng| eng.active_subtitle_is_bitmap());
        let (win_w, win_h) = self
            .video_host()
            .map_or((1920.0, 1080.0), |host| host.client_size());
        Self::compute_black_bar_snap_target(
            win_w,
            win_h,
            self.snapshot.video_width,
            self.snapshot.video_height,
            is_bitmap,
        )
    }

    pub(super) fn close_interactive_subtitle_editor(&mut self, cx: &mut Context<Self>) {
        if self.is_dragging_subtitle {
            let moved = self.sub_drag_moved;
            self.is_dragging_subtitle = false;
            self.sub_drag_mode = SubtitleDragMode::None;
            self.sub_drag_moved = false;
            if moved {
                crate::storage::save_config(&self.config);
            }
        }
        self.sub_wheel_accum = 0.0;
        self.sub_direct_adjust_open = false;
        self.sync_subtitle_margin();
        cx.notify();
    }

    pub(super) fn toggle_interactive_subtitle_editor(&mut self, cx: &mut Context<Self>) {
        if self.sub_direct_adjust_open {
            self.close_interactive_subtitle_editor(cx);
            return;
        }
        self.sub_wheel_accum = 0.0;
        self.sub_direct_adjust_open = true;
        self.active_popover = ActivePopover::None;
        self.drawer_open = false;
        self.sync_subtitle_margin();
        cx.notify();
    }

    pub(super) fn apply_subtitle_style_preset(&mut self, preset: u8, cx: &mut Context<Self>) {
        let spec = crate::storage::subtitle_style_spec(preset);
        self.config.sub_style_preset = spec.index;
        self.config.sub_color = spec.hex_rgb.to_string();
        if let Some(eng) = self.engine() {
            eng.set_sub_style_preset(spec.index);
        }
        crate::storage::save_config(&self.config);
        let label = self.config.lang().tr(spec.zh_label, spec.en_label);
        let msg = if self.config.lang() == UiLang::ZhCn {
            format!("字幕外观：{label}")
        } else {
            format!("Subtitle Style: {label}")
        };
        self.show_osd(icons::SUBTITLES, msg, cx);
        cx.notify();
    }

    pub(super) fn toggle_subtitle_bold(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.sub_bold;
        self.config.sub_bold = next;
        if let Some(eng) = self.engine() {
            eng.set_sub_bold(next);
        }
        crate::storage::save_config(&self.config);
        let msg = if next {
            self.config
                .lang()
                .tr("字幕加粗：已开启", "Bold Subtitles: On")
        } else {
            self.config
                .lang()
                .tr("字幕加粗：已关闭", "Bold Subtitles: Off")
        };
        self.show_osd(icons::SUBTITLES, msg, cx);
        cx.notify();
    }

    pub(super) fn snap_subtitle_to_black_bar(&mut self, cx: &mut Context<Self>) {
        let snap_opt = self.compute_black_bar_snap_pos();
        let target = snap_opt.unwrap_or(100);
        let eff_scale = self.effective_sub_layout().scale;
        self.config.sub_auto_fit = false;
        self.config.sub_scale = eff_scale;
        self.config.sub_pos = target;
        if let Some(eng) = self.engine() {
            eng.set_sub_scale(eff_scale);
            eng.set_sub_pos(target);
            if !self.last_sub_margin_lifted {
                eng.set_sub_margin_y(8);
            }
        }
        crate::storage::save_config(&self.config);
        let msg = if snap_opt.is_some() {
            format!(
                "{} ({target}%)",
                self.config
                    .lang()
                    .tr("字幕已吸附至黑边", "Subtitles Snapped to Black Bar")
            )
        } else {
            format!(
                "{} ({target}%)",
                self.config.lang().tr(
                    "当前无几何黑边 · 已贴齐画面底部",
                    "No Geometric Black Bar · Aligned to Bottom"
                )
            )
        };
        self.show_osd(icons::SUBTITLES, msg, cx);
        cx.notify();
    }

    fn schedule_debounced_config_save(&mut self, cx: &mut Context<Self>) {
        self.sub_save_seq = self.sub_save_seq.wrapping_add(1);
        let seq = self.sub_save_seq;
        let win_handle = self.win_handle;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(320))
                .await;
            let _ = update_view_safe(win_handle, &weak, cx, |view, _| {
                if view.sub_save_seq == seq {
                    crate::storage::save_config(&view.config);
                }
            })
            .await;
        })
        .detach();
    }

    pub(super) fn scale_subtitle_by_wheel_delta(&mut self, raw_delta: f32, cx: &mut Context<Self>) {
        if (self.sub_wheel_accum > 0.0 && raw_delta < 0.0)
            || (self.sub_wheel_accum < 0.0 && raw_delta > 0.0)
        {
            self.sub_wheel_accum = 0.0;
        }
        self.sub_wheel_accum += raw_delta;
        if self.sub_wheel_accum.abs() < 0.01 {
            return;
        }
        let steps = (self.sub_wheel_accum * 100.0).trunc();
        let step_delta = steps / 100.0;
        self.sub_wheel_accum -= step_delta;

        let cur = self.effective_sub_layout().scale;
        let cur_pos = self.effective_sub_layout().pos;
        let next = (((cur + step_delta) * 100.0).round() / 100.0).clamp(0.45, 2.00);
        if (next - cur).abs() < 0.005 {
            return;
        }
        self.config.sub_auto_fit = false;
        self.config.sub_scale = next;
        self.config.sub_pos = cur_pos;
        if let Some(eng) = self.engine() {
            eng.set_sub_scale(next);
            eng.set_sub_pos(cur_pos);
            if !self.last_sub_margin_lifted {
                eng.set_sub_margin_y(8);
            }
        }
        self.schedule_debounced_config_save(cx);
        if !self.sub_direct_adjust_open {
            let msg = format!(
                "{}: {next:.2}×",
                self.config.lang().tr("字幕大小", "Subtitle Size")
            );
            self.show_osd(icons::SUBTITLES, msg, cx);
        }
        cx.notify();
    }

    pub(super) fn begin_subtitle_drag(&mut self, mouse_y: f32, cx: &mut Context<Self>) {
        self.begin_subtitle_interaction(0.0, mouse_y, SubtitleDragMode::Move, cx);
    }

    pub(super) fn begin_subtitle_interaction(
        &mut self,
        mouse_x: f32,
        mouse_y: f32,
        mode: SubtitleDragMode,
        cx: &mut Context<Self>,
    ) {
        let is_bitmap = self
            .engine()
            .is_some_and(|eng| eng.active_subtitle_is_bitmap());
        let (min_p, max_p) = if is_bitmap { (50, 135) } else { (20, 100) };
        let effective = self.effective_sub_layout();
        let (_, eff_lines) = self.current_subtitle_state();
        let mut start_pos = effective.pos.clamp(min_p, max_p);
        let mut start_margin = (effective.margin_y as f32).clamp(6.0, 48.0);

        // Normalize any active lift (`108`) or 16:9 auto-fit margin (`20`) into manual `margin_y = 8`
        // pixel-equivalently on drag start so neither libmpv nor the guide box ever desyncs or jumps!
        let active_visual_margin = if !self.sub_direct_adjust_open && self.last_sub_margin_lifted {
            108.0_f32
        } else {
            start_margin
        };
        if !is_bitmap && mode == SubtitleDragMode::Move && (active_visual_margin - 8.0).abs() > 0.5
        {
            let (_, win_h) = self
                .video_host()
                .map_or((1920.0, 1080.0), |host| host.client_size());
            let vh = win_h.max(240.0);
            let scale_720 = vh / 720.0;
            let cur_m_px = active_visual_margin * scale_720;
            let target_m_px = 8.0 * scale_720;
            let cur_bot = cur_m_px + ((100 - start_pos) as f32 * 0.01) * (vh - cur_m_px).max(120.0);
            let equiv_pos = (100.0
                - ((cur_bot - target_m_px) / (vh - target_m_px).max(120.0)) * 100.0)
                .round() as i32;
            start_pos = equiv_pos.clamp(min_p, max_p);
            start_margin = 8.0;
            self.config.sub_auto_fit = false;
            self.config.sub_scale = effective.scale.clamp(0.45, 2.0);
            self.config.sub_pos = start_pos;
            if let Some(eng) = self.engine() {
                eng.set_sub_scale(self.config.sub_scale);
                eng.set_sub_pos(start_pos);
                eng.set_sub_margin_y(8);
            }
        }

        self.is_dragging_subtitle = true;
        self.sub_drag_mode = mode;
        self.sub_drag_moved = false;
        self.sub_drag_start_x = mouse_x;
        self.sub_drag_start_y = mouse_y;
        self.sub_drag_start_pos = start_pos;
        self.sub_drag_start_scale = effective.scale.clamp(0.45, 2.0);
        self.sub_drag_start_margin = start_margin;
        self.sub_drag_start_lines = eff_lines.clamp(1, 4);
        self.sub_drag_start_native_gpui = !self.active_sub_cues.is_empty();
        self.canvas_drag = None;
        self.sync_subtitle_margin();
        cx.notify();
    }

    pub(super) fn update_subtitle_drag(
        &mut self,
        mouse_x: f32,
        mouse_y: f32,
        win_h: f32,
        is_fullscreen: bool,
        cx: &mut Context<Self>,
    ) {
        match self.sub_drag_mode {
            SubtitleDragMode::None => {}
            SubtitleDragMode::Move => {
                if !self.sub_drag_moved && (mouse_y - self.sub_drag_start_y).abs() < 2.0 {
                    return;
                }
                self.sub_drag_moved = true;
                self.config.sub_auto_fit = false;
                self.config.sub_scale = self.sub_drag_start_scale;
                let is_bitmap = self
                    .engine()
                    .is_some_and(|eng| eng.active_subtitle_is_bitmap());
                let raw_pos = if self.sub_direct_adjust_open {
                    let vh = win_h.max(240.0);
                    let top_inset = if is_fullscreen { 0.0 } else { 36.0 };
                    let overlay_h = (vh - top_inset).max(200.0);
                    let (start_bottom, _) = Self::compute_centered_guide_box_geometry(
                        overlay_h,
                        vh,
                        self.sub_drag_start_scale,
                        self.sub_drag_start_margin,
                        self.sub_drag_start_pos,
                        self.sub_drag_start_lines,
                        is_bitmap,
                        self.sub_drag_start_native_gpui,
                    );
                    let target_bottom = start_bottom - (mouse_y - self.sub_drag_start_y);
                    Self::compute_pos_from_centered_guide_box_bottom(
                        overlay_h,
                        vh,
                        self.sub_drag_start_scale,
                        self.sub_drag_start_margin,
                        target_bottom,
                        self.sub_drag_start_lines,
                        is_bitmap,
                        self.sub_drag_start_native_gpui,
                    )
                } else {
                    let vh = win_h.max(240.0);
                    let margin_px = 8.0 * (vh / 720.0);
                    let px_per_unit = if is_bitmap {
                        (vh * 0.0040).max(1.5)
                    } else {
                        ((vh - margin_px).max(120.0) * 0.01).max(2.0)
                    };
                    let delta = ((mouse_y - self.sub_drag_start_y) / px_per_unit).round() as i32;
                    self.sub_drag_start_pos + delta
                };
                let snap_target = self.compute_black_bar_snap_pos();
                let (next, _) = Self::apply_magnetic_subtitle_snap(raw_pos, snap_target, is_bitmap);
                if next != self.config.sub_pos {
                    self.config.sub_pos = next;
                    if let Some(eng) = self.engine() {
                        eng.set_sub_scale(self.config.sub_scale);
                        eng.set_sub_pos(next);
                        if !self.last_sub_margin_lifted {
                            eng.set_sub_margin_y(8);
                        }
                    }
                    if !self.sub_direct_adjust_open {
                        let msg = if self.config.lang() == UiLang::ZhCn {
                            format!("字幕位置 {next}%")
                        } else {
                            format!("Subtitle Pos {next}%")
                        };
                        self.show_osd(icons::SUBTITLES, msg, cx);
                    }
                    cx.notify();
                }
            }
            SubtitleDragMode::ResizeCorner { sign_x, sign_y } => {
                let raw_dx = mouse_x - self.sub_drag_start_x;
                let raw_dy = mouse_y - self.sub_drag_start_y;
                if !self.sub_drag_moved && raw_dx.hypot(raw_dy) < 2.5 {
                    return;
                }
                self.sub_drag_moved = true;
                self.config.sub_auto_fit = false;
                self.config.sub_pos = self.sub_drag_start_pos;
                let next_scale = Self::compute_corner_resize_scale(
                    self.sub_drag_start_scale,
                    raw_dx,
                    raw_dy,
                    sign_x,
                    sign_y,
                );
                if (next_scale - self.config.sub_scale).abs() >= 0.005 {
                    self.config.sub_scale = next_scale;
                    if let Some(eng) = self.engine() {
                        eng.set_sub_scale(next_scale);
                        eng.set_sub_pos(self.config.sub_pos);
                        if !self.last_sub_margin_lifted {
                            eng.set_sub_margin_y(8);
                        }
                    }
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn finish_subtitle_drag(&mut self, cx: &mut Context<Self>) {
        if self.is_dragging_subtitle {
            let moved = self.sub_drag_moved;
            self.is_dragging_subtitle = false;
            self.sub_drag_mode = SubtitleDragMode::None;
            self.sub_drag_moved = false;
            if moved {
                crate::storage::save_config(&self.config);
            }
            self.sync_subtitle_margin();
            cx.notify();
        }
    }

    pub(super) fn trigger_remote_server_browse(&mut self, raw_input: &str, cx: &mut Context<Self>) {
        let trimmed = raw_input.trim().to_string();
        if trimmed.is_empty() || self.remote_browse_loading {
            return;
        }
        self.remote_browse_loading = true;
        self.remote_browse_error = None;
        self.remote_browse_items.clear();
        let win = self.win_handle;
        let (tx, rx) = async_channel::bounded(1);
        let _ = std::thread::Builder::new()
            .name("saker-remote-browse".into())
            .spawn(move || {
                let bm = if trimmed.starts_with(r"\\")
                    || (trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':')
                {
                    crate::storage::MediaServerBookmark {
                        name: trimmed.clone(),
                        kind: "smb".to_string(),
                        base_url: trimmed.clone(),
                        username: String::new(),
                        token_or_password: String::new(),
                    }
                } else if trimmed.contains(":8096")
                    || trimmed.contains("jellyfin")
                    || trimmed.contains("emby")
                {
                    crate::storage::MediaServerBookmark {
                        name: trimmed.clone(),
                        kind: "jellyfin".to_string(),
                        base_url: trimmed.clone(),
                        username: String::new(),
                        token_or_password: String::new(),
                    }
                } else {
                    crate::storage::MediaServerBookmark {
                        name: trimmed.clone(),
                        kind: "webdav".to_string(),
                        base_url: trimmed.clone(),
                        username: String::new(),
                        token_or_password: String::new(),
                    }
                };
                let res = crate::media_server::browse_bookmark(&bm, "");
                let _ = tx.send_blocking(res);
            });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = update_view_safe(win, &this, cx, |view, cx| {
                    view.remote_browse_loading = false;
                    match res {
                        Ok(items) => {
                            view.remote_browse_items = items;
                        }
                        Err(e) => {
                            view.remote_browse_error = Some(e);
                        }
                    }
                    cx.notify();
                })
                .await;
            }
        })
        .detach();
        cx.notify();
    }

    fn video_host(&self) -> Option<Arc<NativeVideoHost>> {
        self.handles.video_host.lock().clone()
    }

    fn engine(&self) -> Option<MediaBackend> {
        self.handles.engine.lock().clone()
    }

    pub(super) fn open_diagnostics_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cached_diagnostics = Some(self.build_current_diagnostics(window));
        self.active_popover = ActivePopover::Diagnostics;
        window.focus(&self.focus_handle);
        self.sync_subtitle_margin();
        cx.notify();
    }

    pub(super) fn refresh_diagnostics_modal(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.cached_diagnostics = Some(self.build_current_diagnostics(window));
        cx.notify();
    }

    pub(super) fn close_diagnostics_modal(&mut self, cx: &mut Context<Self>) {
        self.active_popover = ActivePopover::None;
        self.cached_diagnostics = None;
        self.sync_subtitle_margin();
        cx.notify();
    }

    #[must_use]
    pub(super) fn build_current_diagnostics(
        &self,
        window: &Window,
    ) -> crate::diagnostics::DiagnosticReport {
        use crate::diagnostics::{
            ActiveEngineKind, DiagnosticInput, WindowDisplayMode, build_diagnostic_report,
        };

        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width).round() as i32;
        let vp_h = f32::from(vp.height).round() as i32;
        let dpi_scale = window.scale_factor();
        let window_mode = if self.is_pip {
            WindowDisplayMode::PictureInPicture
        } else if window.is_fullscreen() {
            WindowDisplayMode::Fullscreen
        } else {
            WindowDisplayMode::Windowed
        };

        let eng_opt = self.engine();
        let engine_kind = match eng_opt.as_ref() {
            None => ActiveEngineKind::Idle,
            Some(MediaBackend::RustVideo(_)) => ActiveEngineKind::RustVideo,
            Some(MediaBackend::RustAudio(_)) => ActiveEngineKind::RustAudio,
            Some(MediaBackend::Mpv(_)) => ActiveEngineKind::Mpv,
        };
        let active_sub_is_bitmap = eng_opt
            .as_ref()
            .is_some_and(MediaBackend::active_subtitle_is_bitmap);
        let sub_delay_ms = eng_opt.as_ref().map_or(0, MediaBackend::sub_delay_ms);
        let gpui_sub_lines: usize = self
            .sub_layout_cache
            .bot
            .iter()
            .chain(&self.sub_layout_cache.mid)
            .chain(&self.sub_layout_cache.top)
            .map(|c| c.lines.len())
            .sum();
        let mpv_sub_lines = eng_opt.as_ref().map_or(0, |e| {
            e.hot().sub_active_lines.load(Ordering::Relaxed) as usize
        });
        let active_sub_lines = gpui_sub_lines.max(mpv_sub_lines);
        let sub_layout = self.effective_sub_layout();

        build_diagnostic_report(&DiagnosticInput {
            snapshot: &self.snapshot,
            config: &self.config,
            tracks: &self.tracks,
            active_sub_is_bitmap,
            active_sub_lines,
            sub_delay_ms,
            effective_sub_scale: sub_layout.scale,
            effective_sub_pos: sub_layout.pos,
            sub_editor_open: self.sub_direct_adjust_open,
            engine_kind,
            viewport_width: vp_w,
            viewport_height: vp_h,
            dpi_scale,
            window_mode,
            init_error: self.init_error.as_deref(),
            fallback_note: self.last_fallback_note,
        })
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
        let force_swdec =
            self.config.force_software_decode || std::env::var_os("SAKER_FORCE_SWDEC").is_some();
        let want_rust_video = !force_mpv
            && !force_swdec
            && !want_rust_audio
            && RustVideoEngine::can_play_pure_rust_with_config(path, self.config.hdmi_passthrough);

        let mut carried_volume_mute: Option<(f64, bool)> = None;
        if let Some(existing) = self.engine() {
            let matches = match &existing {
                MediaBackend::RustAudio(_) => want_rust_audio,
                MediaBackend::RustVideo(_) => want_rust_video,
                MediaBackend::Mpv(_) => !want_rust_audio && !want_rust_video,
            };
            if matches {
                return Some(existing);
            }
            carried_volume_mute = Some((
                existing.hot().volume(),
                existing.hot().is_muted.load(Ordering::Acquire),
            ));
            // Drop old backend BEFORE creating a new swapchain on `host.wid()` (DXGI 1-swapchain-per-HWND rule!)
            existing.stop_for_exit();
            *self.handles.engine.lock() = None;
            if let MediaBackend::RustVideo(arc_v) = existing {
                let released = arc_v.shutdown_and_wait_for_presenter();
                if released {
                    drop(arc_v);
                } else {
                    // Old presenter still holds its DXGI swapchain after timeout: detach subclass
                    // and hide strictly on THIS GPUI UI thread, then retain `(arc_v, old_host)` on
                    // the UI thread until `is_presenter_released()` flips true (Win32 `DestroyWindow`
                    // must NEVER be called from a background thread!).
                    if let Some(old_host) = self.handles.video_host.lock().take() {
                        old_host.detach_subclass_on_ui_thread();
                        old_host.set_visible(false);
                        self.retired_hosts.push((arc_v, old_host));
                    } else {
                        drop(arc_v);
                    }
                }
            } else {
                drop(existing);
            }
        }

        let apply_carried_audio = |backend: &MediaBackend| {
            if let Some((vol, muted)) = carried_volume_mute {
                backend.set_volume(vol);
                if muted && !backend.hot().is_muted.load(Ordering::Acquire) {
                    backend.toggle_mute();
                }
            }
        };

        if want_rust_audio {
            let rust_eng = Arc::new(RustAudioEngine::new(self.wake_tx.clone(), &self.config));
            let backend = MediaBackend::RustAudio(rust_eng);
            apply_carried_audio(&backend);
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
            apply_carried_audio(&backend);
            *self.handles.engine.lock() = Some(backend.clone());
            self.init_error = None;
            return Some(backend);
        }

        match MpvEngine::new(host.wid(), self.wake_tx.clone(), &self.config) {
            Ok(eng) => {
                let backend = MediaBackend::Mpv(Arc::new(eng));
                apply_carried_audio(&backend);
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

    #[must_use]
    pub(super) fn effective_sub_layout(&self) -> EffectiveSubtitleLayout {
        if self.config.sub_auto_fit {
            self.effective_sub_layout
        } else {
            let is_bitmap = self
                .engine()
                .is_some_and(|eng| eng.active_subtitle_is_bitmap());
            let clamped_pos = if is_bitmap {
                self.config.sub_pos.clamp(50, 135)
            } else {
                self.config.sub_pos.clamp(20, 100)
            };
            EffectiveSubtitleLayout {
                scale: self.config.sub_scale,
                pos: clamped_pos,
                margin_y: 8,
            }
        }
    }

    /// Lifts subtitles above the floating Video OSC when visible, and settles them cleanly when hidden.
    /// When `sub_auto_fit` is enabled, automatically sizes & positions subtitles using the real
    /// video host viewport without overwriting the user's persisted manual subtitle settings.
    pub(super) fn apply_auto_subtitle_fit(&mut self) {
        if !self.snapshot.has_media || self.snapshot.is_audio_only {
            return;
        }
        if !self.config.sub_auto_fit {
            let manual = self.effective_sub_layout();
            self.effective_sub_layout = manual;
            self.last_sub_fit_key = (0, 0, 0, 0, false);
            if let Some(eng) = self.engine() {
                eng.set_sub_scale(manual.scale);
                eng.set_sub_pos(manual.pos);
                if !self.last_sub_margin_lifted {
                    eng.set_sub_margin_y(manual.margin_y);
                }
            }
            return;
        }
        let is_bitmap = self
            .engine()
            .is_some_and(|eng| eng.active_subtitle_is_bitmap());
        let (win_w, win_h) = self
            .video_host()
            .map_or((1920.0, 1080.0), |host| host.client_size());
        let (scale, pos, margin_y) = crate::player::compute_auto_letterbox_subtitle(
            win_w,
            win_h,
            self.snapshot.video_width,
            self.snapshot.video_height,
            is_bitmap,
        );
        self.effective_sub_layout = EffectiveSubtitleLayout {
            scale,
            pos,
            margin_y,
        };
        self.last_sub_fit_key = (
            win_w.round() as u32,
            win_h.round() as u32,
            self.snapshot.video_width,
            self.snapshot.video_height,
            is_bitmap,
        );
        if let Some(eng) = self.engine() {
            eng.set_sub_scale(scale);
            eng.set_sub_pos(pos);
            if !self.last_sub_margin_lifted {
                eng.set_sub_margin_y(margin_y);
            }
        }
    }

    fn sync_subtitle_margin(&mut self) {
        if self.snapshot.has_media && !self.snapshot.is_audio_only {
            if self.config.sub_auto_fit {
                let is_bitmap = self
                    .engine()
                    .is_some_and(|eng| eng.active_subtitle_is_bitmap());
                let (win_w, win_h) = self
                    .video_host()
                    .map_or((1920.0, 1080.0), |host| host.client_size());
                let cur_key = (
                    win_w.round() as u32,
                    win_h.round() as u32,
                    self.snapshot.video_width,
                    self.snapshot.video_height,
                    is_bitmap,
                );
                if cur_key != self.last_sub_fit_key {
                    self.apply_auto_subtitle_fit();
                }
            }
            let lifted = !self.sub_direct_adjust_open
                && !self.is_dragging_subtitle
                && (self.show_chrome
                    || self.snapshot.is_paused
                    || self.drawer_open
                    || self.active_popover != ActivePopover::None);
            if lifted != self.last_sub_margin_lifted {
                self.last_sub_margin_lifted = lifted;
                let settled_margin = self.effective_sub_layout().margin_y;
                if let Some(eng) = self.engine() {
                    eng.set_sub_margin_y(if lifted { 108 } else { settled_margin });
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

    /// Bulletproof graceful shutdown: saves progress, restores display Hz/HDR, silences & stops mpv, hides windows, quits cleanly.
    fn exit_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_current_progress();
        self.display_ctrl.lock().cancel_and_restore_all();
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

    fn restore_choices(&mut self, eng: &MediaBackend) {
        let Some((path, mut choices, deadline)) = self.pending_restore.take() else {
            return;
        };
        if Instant::now() >= deadline {
            return;
        }
        if self.snapshot.duration > 0.0 && self.snapshot.file_path.eq_ignore_ascii_case(&path) {
            self.tracks = eng.query_tracks();
            eng.restore_choices(&mut choices, &self.tracks);
            if choices.audio.is_none() && choices.subtitle.is_none() {
                return;
            }
        }
        self.pending_restore = Some((path, choices, deadline));
    }

    fn save_current_progress(&mut self) {
        if self.snapshot.has_media && !self.snapshot.file_path.is_empty() {
            let choices = self.engine().map_or_else(PlaybackChoices::default, |eng| {
                PlaybackChoices::capture(&eng.query_tracks(), eng.sub_delay_ms())
            });
            record_watch_progress(
                &mut self.history,
                &self.snapshot.file_path,
                &self.snapshot.title,
                self.snapshot.position,
                self.snapshot.duration,
                choices,
            );
        }
    }

    /// Updates in-memory watch history and flushes `history.json` on an `EcoQoS` E-Core thread
    /// (`0` synchronous disk syscalls on the GPUI 165Hz UI thread during playback).
    fn save_current_progress_eco(&mut self) {
        if self.snapshot.has_media && !self.snapshot.file_path.is_empty() {
            let choices = PlaybackChoices::capture(
                &self.tracks,
                self.engine().map_or(0, |e| e.sub_delay_ms()),
            );
            if crate::storage::merge_watch_progress(
                &mut self.history,
                self.snapshot.file_path.as_ref(),
                self.snapshot.title.as_ref(),
                self.snapshot.position,
                self.snapshot.duration,
                choices,
            ) {
                save_history_async_eco(self.history.clone());
            }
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
        // stalls or blacks out the mid-frame swapchain, then signal the UI thread to `host.sync_now()`
        // so `Arc<NativeVideoHost>` is NEVER owned or dropped on a background thread!
        let seq = self.display_ctrl.lock().issue_seq();
        let ctrl = self.display_ctrl.clone();
        let sync_flag = self.pending_host_sync.clone();
        let wake_tx = self.wake_tx.clone();
        let eng = self.engine();
        let _ = std::thread::Builder::new()
            .name("saker-disp-sync".into())
            .spawn(move || {
                let mut g = ctrl.lock();
                if !g.is_current_seq(seq) {
                    return;
                }
                let hdr_changed = g.sync_hdr_state(hwnd, want_hdr);
                let rr_changed = g.sync_refresh_rate(hwnd, want_fps).is_some();
                drop(g);
                if hdr_changed || rr_changed {
                    std::thread::sleep(Duration::from_millis(80));
                }
                sync_flag.store(true, Ordering::Release);
                let _ = wake_tx.try_send(WakeSignal::StateChanged);
                if let Some(e) = eng {
                    e.force_repaint();
                }
            });
    }

    /// Aggressive Music-Mode memory diet (chasing foobar2000 `< 50 MB` resident footprint):
    /// releases video-only buffers, clears video thumbnail cache, drops any idle D3D11/DirectComposition
    /// video backdrop, and trims cold one-shot GPUI/DirectWrite pages after the first frame paints.
    fn reclaim_music_mode_memory(&mut self, cx: &mut Context<Self>) {
        self.pending_restore = None;
        self.tracks.clear();
        self.tracks.shrink_to_fit();
        self.chapters.clear();
        self.chapters.shrink_to_fit();
        self.chapter_suffixes.clear();
        self.chapter_suffixes.shrink_to_fit();
        self.clear_active_sub_cues();
        self.last_seen_sub_lines = 0;
        self.is_dragging_subtitle = false;
        self.sub_drag_mode = SubtitleDragMode::None;
        self.sub_direct_adjust_open = false;
        self.remote_browse_items.clear();
        self.remote_browse_items.shrink_to_fit();
        self.thumbnailer.clear();
        if let Some(host) = self.handles.video_host.lock().take() {
            host.set_visible(false);
        }
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(650))
                .await;
            crate::video_host::trim_process_working_set();
        })
        .detach();
    }

    fn return_to_welcome(&mut self, cx: &mut Context<Self>) {
        self.save_current_progress();
        self.display_ctrl.lock().cancel_and_restore_all();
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
        self.format_popup_until = None;
        self.last_format_sig.clear();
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
        self.init_error = None;
        self.last_fallback_note = None;

        self.open_request_id = self.open_request_id.wrapping_add(1);
        let req_id = self.open_request_id;
        // Native `.cue` sheet interception: parse Red Book CDDA split tracks (UTF-8 / GBK)
        // off the UI thread when stored on a network/mapped share so slow NAS never blocks GPUI!
        let is_cue = Path::new(trimmed)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cue"));
        if is_cue && !crate::mmap_io::is_local_fixed_drive(Path::new(trimmed)) {
            let cue_path = PathBuf::from(trimmed);
            let win = self.win_handle;
            let (tx, rx) = async_channel::bounded(1);
            let _ = std::thread::Builder::new()
                .name("saker-cue-parse".into())
                .spawn(move || {
                    let _ = tx.send_blocking(crate::cue_sheet::parse_cue_file(&cue_path));
                });
            cx.spawn(async move |this, cx| {
                if let Ok(res) = rx.recv().await {
                    let _ = update_view_safe(win, &this, cx, |view, cx| {
                        if view.open_request_id != req_id {
                            return;
                        }
                        match res {
                            Ok(sheet) => {
                                if sheet.is_multi_file() {
                                    let files = sheet.distinct_track_files();
                                    if let Some(first_p) = files.first().cloned() {
                                        view.active_cue = None;
                                        view.playlist = files;
                                        view.playlist_index = 0;
                                        view.open_media_path_ext(
                                            &first_p,
                                            allow_resume,
                                            allow_resize,
                                            false,
                                            cx,
                                        );
                                    }
                                } else {
                                    let audio_p = sheet.audio_path.to_string_lossy().into_owned();
                                    view.active_cue = Some(sheet);
                                    view.open_media_path(&audio_p, allow_resume, allow_resize, cx);
                                }
                            }
                            Err(err) => view.show_osd(icons::CLOSE, err, cx),
                        }
                    })
                    .await;
                }
            })
            .detach();
            return;
        }
        let mut rebuild_playlist = rebuild_playlist;
        let cue_parsed = if is_cue {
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
        if let Some(sheet) = cue_parsed {
            if sheet.is_multi_file() {
                let files = sheet.distinct_track_files();
                if !files.is_empty() {
                    self.playlist = files;
                    self.playlist_index = 0;
                    rebuild_playlist = false;
                }
                self.active_cue = None;
            } else {
                self.active_cue = Some(sheet);
            }
        } else if !self
            .active_cue
            .as_ref()
            .is_some_and(|c| c.audio_path.to_string_lossy().eq_ignore_ascii_case(trimmed))
        {
            self.active_cue = None;
        }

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
            self.reclaim_music_mode_memory(cx);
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

        self.last_default_audio_endpoint =
            crate::video_host::query_default_audio_render_endpoint_id();
        self.pending_restore = if audio_only {
            None
        } else {
            crate::storage::find_inherited_choices(&self.history, media_path).map(|choices| {
                (
                    media_path.to_string(),
                    choices,
                    Instant::now() + Duration::from_secs(8),
                )
            })
        };
        let restore_subtitle = self
            .pending_restore
            .as_ref()
            .is_some_and(|(_, c, _)| c.subtitle.is_some());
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
                                let saved_paused = cur_eng.hot().is_paused.load(Ordering::Acquire);
                                let saved_speed = cur_eng.hot().speed();
                                drop(cur_eng);
                                if let Some(mpv_eng) =
                                    view.ensure_engine_for_path_inner(&expected_path, true)
                                {
                                    if let Some(host) = view.video_host() {
                                        host.set_visible(true);
                                    }
                                    mpv_eng.load_file(&expected_path, Some(live_pos));
                                    if (saved_speed - 1.0).abs() > 1e-3 {
                                        mpv_eng.set_speed(saved_speed);
                                    }
                                    if saved_paused {
                                        mpv_eng.toggle_pause();
                                    }
                                    Some(mpv_eng)
                                } else {
                                    None
                                }
                            } else {
                                Some(cur_eng)
                            };
                            if let Some(sub_eng) = target_eng {
                                for (si, sp) in ext_subs.iter().enumerate() {
                                    if si == 0 && !restore_subtitle {
                                        let _ = sub_eng.add_subtitle(sp);
                                    } else {
                                        let _ = sub_eng.add_subtitle_auto(sp);
                                    }
                                }
                                view.tracks = sub_eng.query_tracks();
                                view.apply_auto_subtitle_fit();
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
        self.last_seen_sub_lines = 0;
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
        self.seek_hover_ratio = None;
        self.thumb_smooth_ratio = None;
        self.thumbnailer.cancel_hover();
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
                self.pending_restore = None;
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
        let bot_lines: usize = self
            .sub_layout_cache
            .bot
            .iter()
            .map(|c| c.lines.len())
            .sum();
        if bot_lines > 0 {
            self.last_seen_sub_lines = bot_lines.clamp(1, 4);
        }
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
                        view.display_ctrl.lock().cancel_and_restore_all();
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
                    if let Some(host) = view.video_host() {
                        host.bring_to_front();
                    } else if let Some(hwnd) = view.gpui_hwnd {
                        bring_hwnd_to_front(hwnd);
                    }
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
        if let Some(clip) = read_clipboard_trimmed(cx) {
            let p = Path::new(&clip);
            let has_win_drive_prefix = clip.len() >= 3
                && clip.as_bytes()[0].is_ascii_alphabetic()
                && clip.as_bytes()[1] == b':'
                && matches!(clip.as_bytes()[2], b'\\' | b'/');
            let looks_like_media_path = is_remote_url(&clip)
                || clip.starts_with("\\\\")
                || (has_win_drive_prefix
                    && (!crate::mmap_io::is_local_fixed_drive(p) || p.exists()))
                || (crate::mmap_io::is_local_fixed_drive(p) && p.exists());
            if looks_like_media_path {
                self.open_media_path(&clip, true, true, cx);
                return;
            }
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
            let saved_paused = engine.hot().is_paused.load(Ordering::Acquire);
            let saved_speed = engine.hot().speed();
            drop(engine);
            if let Some(mpv_eng) = self.ensure_engine_for_path_inner(&cur_media, true) {
                if let Some(host) = self.video_host() {
                    host.set_visible(true);
                }
                mpv_eng.load_file(&cur_media, Some(cur_pos));
                if (saved_speed - 1.0).abs() > 1e-3 {
                    mpv_eng.set_speed(saved_speed);
                }
                if saved_paused {
                    mpv_eng.toggle_pause();
                }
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
            win_w.max(200.0)
        } else {
            win_w.max(280.0)
        }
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

    fn active_audio_track_title(&self) -> Option<&str> {
        self.tracks
            .iter()
            .find(|t| t.kind == "audio" && t.selected)
            .map(|t| t.label.as_str())
            .filter(|s| !s.is_empty())
    }

    fn current_premium_badges(&self) -> Vec<crate::player::FormatBadge> {
        self.snapshot
            .detect_premium_badges(self.active_audio_track_title())
    }

    /// Queries real Windows display HDR state (`DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO`) and
    /// active audio endpoint mix format `(channels, sample_rate)` so format badges strictly reflect
    /// modes ACTUALLY active on the user's current hardware.
    fn refresh_hw_format_caps(&mut self) {
        let hdr_on = self
            .gpui_hwnd
            .is_some_and(crate::display_ctrl::is_hdr_active_for_hwnd);
        let (hw_ch, hw_sr) = crate::video_host::query_default_audio_mix_caps();
        self.snapshot.hdr_output_active = hdr_on;
        self.snapshot.audio_hw_channels = hw_ch;
        self.snapshot.audio_hw_samplerate = hw_sr;
    }

    /// Triggers a 4.2s cinema-grade monochrome white top-right format popup whenever a new
    /// hardware-active mode (`DOLBY VISION`, `DOLBY ATMOS`, `HLG HDR`, `HDR10+`, `HDR10`,
    /// `TRUEHD`, `DTS:X`, `DTS-HD MA`, `DSD`, `HI-RES LOSSLESS`) engages.
    fn maybe_trigger_format_popup(&mut self) -> bool {
        if !self.snapshot.has_media || self.snapshot.file_path.is_empty() {
            return false;
        }
        let badges = self.current_premium_badges();
        if badges.is_empty() {
            if !self.last_format_sig.is_empty() {
                self.last_format_sig.clear();
                self.format_popup_until = None;
                return true;
            }
            return false;
        }
        let mut sig = String::with_capacity(self.snapshot.file_path.len() + 48);
        sig.push_str(self.snapshot.file_path.as_ref());
        for b in &badges {
            sig.push('|');
            sig.push_str(b.label.as_ref());
            sig.push(':');
            sig.push_str(b.detail.as_ref());
        }
        if sig == self.last_format_sig {
            return false;
        }
        self.last_format_sig = sig;
        self.format_popup_until = Some(Instant::now() + Duration::from_millis(4200));
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        true
    }

    fn format_popup_alpha(&self) -> f32 {
        let Some(until) = self.format_popup_until else {
            return 0.0;
        };
        let now = Instant::now();
        if now >= until {
            return 0.0;
        }
        let rem_ms = until.duration_since(now).as_secs_f32() * 1000.0;
        (rem_ms / 550.0).clamp(0.0, 1.0)
    }

    fn render_format_popup_banner(&self, alpha: f32) -> impl IntoElement {
        let badges = self.current_premium_badges();
        div()
            .absolute()
            .top(px(52.0))
            .right(px(20.0))
            .opacity(alpha)
            .flex()
            .items_center()
            .gap(px(8.0))
            .children(badges.into_iter().map(|b| {
                div()
                    .h(px(28.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0x0A0C_12D8))
                    .border_1()
                    .border_color(rgba(0xFFFF_FF38))
                    .shadow(subtle_shadow())
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgba(0xFFFF_FFF2))
                            .child(b.label),
                    )
                    .when(!b.detail.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgba(0xFFFF_FF99))
                                .child(b.detail),
                        )
                    })
            }))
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
        if let Some(until) = self.format_popup_until
            && until <= now + Duration::from_millis(580)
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
        if (self.album_focus_t - target_focus).abs() > 0.0 {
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

        if let Some(until) = self.format_popup_until {
            if now >= until {
                self.format_popup_until = None;
                changed = true;
            } else if until <= now + Duration::from_millis(580) {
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
                    .bg(rgba(0xFFB5_4728))
                    .hover(|st| st.bg(rgba(0xFFB5_4748)).border_color(rgb(ACCENT_AMBER)))
                    .border_1()
                    .border_color(rgba(0xFFB5_4799))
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
                        rgb(TEXT_PRIMARY),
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
            .w(px(btn_h))
            .h(px(btn_h))
            .when(active_speed.is_some(), |b| {
                b.bg(rgba(0xFFB5_4726))
                    .border_1()
                    .border_color(rgba(0xFFB5_478C))
            })
            .rounded(px(8.0))
            .hover(|st| st.bg(rgba(0xFFFF_FF18)))
            .flex()
            .items_center()
            .justify_center()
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
                el.child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(ACCENT_AMBER))
                        .child(label),
                )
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
            let track_left = MUSIC_OSC_PAD_X + ml.time_col_w + MUSIC_SEEK_GAP;
            let track_w = (win_w - track_left * 2.0).max(1.0);
            ((mouse_x - track_left) / track_w).clamp(0.0, 1.0)
        } else {
            let dock_w = self.video_osc_width(win_w);
            let dock_left = (win_w - dock_w) * 0.5;
            let side = if self.is_pip {
                12.0
            } else {
                VIDEO_OSC_PAD_X + VIDEO_TIME_COL_W + VIDEO_SEEK_GAP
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
        self.seek_hover_ratio = None;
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
                    // Keyframes are previews only. Commit the exact target on release.
                    eng.seek_exact(target);
                }
            }
        }
        let _ = self.wake_tx.try_send(WakeSignal::StateChanged);
        cx.notify();
    }

    /// Exact pixel-accurate volume slider ratio (`0.0..1.0` -> `0%..100%`) for click-to-jump AND drag!
    fn volume_ratio_from_window_x(&self, win_w: f32, _win_h: f32, mouse_x: f32) -> f32 {
        if self.snapshot.is_audio_only {
            // Music Mode: right-aligned 92px compact volume track flush with MUSIC_OSC_PAD_X
            let track_left = win_w - MUSIC_OSC_PAD_X - VOL_TRACK_W;
            ((mouse_x - track_left) / VOL_TRACK_W).clamp(0.0, 1.0)
        } else {
            // Video Mode (Netflix Left-Aligned): Play(48) + gap(8) + Rew(34) + gap(8) + Fwd(34) + gap(8) + ml(6) + Mute(32) + gap(6) = 184px
            let dock_w = self.video_osc_width(win_w);
            let dock_left = (win_w - dock_w) * 0.5;
            let track_left = dock_left + VIDEO_OSC_PAD_X + 184.0;
            ((mouse_x - track_left) / VOL_TRACK_W).clamp(0.0, 1.0)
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

        if self.active_popover == ActivePopover::Diagnostics {
            match key {
                "escape" => self.close_diagnostics_modal(cx),
                "c" if ctrl => {
                    if let Some(ref rep) = self.cached_diagnostics {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            rep.clipboard_markdown.clone(),
                        ));
                        let msg = self.config.lang().tr(
                            "已复制脱敏诊断快照到剪贴板",
                            "Copied sanitized diagnostic snapshot",
                        );
                        self.show_osd(icons::CHECK, msg, cx);
                    }
                }
                "q" if ctrl => self.exit_app(window, cx),
                "f4" if alt => self.exit_app(window, cx),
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
                    self.config.sub_auto_fit = false;
                    let next = (self.config.sub_scale + 0.10).clamp(0.50, 2.00);
                    self.config.sub_scale = (next * 100.0).round() / 100.0;
                    save_config(&self.config);
                    self.apply_auto_subtitle_fit();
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
                    self.config.sub_auto_fit = false;
                    let next = (self.config.sub_scale - 0.10).clamp(0.50, 2.00);
                    self.config.sub_scale = (next * 100.0).round() / 100.0;
                    save_config(&self.config);
                    self.apply_auto_subtitle_fit();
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
                let next = (self.config.sub_pos - 2).clamp(50, 135);
                self.config.sub_auto_fit = false;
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
                let next = (self.config.sub_pos + 2).clamp(50, 135);
                self.config.sub_auto_fit = false;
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
                if self.sub_direct_adjust_open {
                    self.close_interactive_subtitle_editor(cx);
                } else if self.active_popover != ActivePopover::None {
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
                    self.album_focus_t = 0.0;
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
                            lang.tr("已请求独占输出", "Exclusive output requested")
                        } else {
                            lang.tr("已请求共享输出", "Shared output requested")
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
        let is_pip = self.is_pip;

        div()
            .h_full()
            .flex()
            .items_center()
            .when(!is_pip, |row| {
                row.child(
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
                        .w(px(1.0))
                        .h(px(14.0))
                        .mx(px(4.0))
                        .bg(rgba(0xFFFF_FF1F)),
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
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_xs()
                                        .text_color(rgb(0xFCA5A5))
                                        .child(SharedString::from(msg)),
                                )
                                .child(
                                    div()
                                        .id("welcome-error-report-btn")
                                        .cursor_pointer()
                                        .flex_shrink_0()
                                        .h(px(24.0))
                                        .px(px(9.0))
                                        .rounded(px(6.0))
                                        .bg(rgba(0xFFFF_FF16))
                                        .hover(|s| s.bg(rgba(0xFFFF_FF26)))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_diagnostics_modal(window, cx);
                                        }))
                                        .child(icon(icons::ACTIVITY, 11.5, rgb(ACCENT_AMBER)))
                                        .child(lang.tr("诊断与反馈…", "Report Issue…")),
                                ),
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

        let format_popup_alpha = self.format_popup_alpha();
        let pure_fullscreen_mpo = has_media
            && !is_audio
            && window.is_fullscreen()
            && !show_video_chrome
            && !self.show_stats
            && self.osd.is_none()
            && format_popup_alpha <= 0.01
            && self.active_sub_cues.is_empty()
            && !self.sub_direct_adjust_open;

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
                if this.is_dragging_subtitle {
                    this.finish_subtitle_drag(cx);
                }
                this.is_dragging_volume = false;
                this.is_dragging_stats = false;
            }
            if this.is_dragging_subtitle {
                let vp = window.viewport_size();
                this.update_subtitle_drag(
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                    f32::from(vp.height),
                    window.is_fullscreen(),
                    cx,
                );
                return;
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
            if this.is_dragging_subtitle {
                this.finish_subtitle_drag(cx);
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
                // macOS-parity Alt+Wheel (or bare Wheel while On-Canvas Subtitle Editor is open): live subtitle resize (0.45x..2.00x)
                if !this.snapshot.is_audio_only && (this.sub_direct_adjust_open || ev.modifiers.alt)
                {
                    if dy.abs() > 0.001 {
                        let step = (dy * 0.04).clamp(-0.12, 0.12);
                        this.scale_subtitle_by_wheel_delta(step, cx);
                    }
                    return;
                }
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
                                if ev.modifiers.alt {
                                    this.begin_subtitle_drag(f32::from(ev.position.y), cx);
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
                    v.child(self.render_native_subtitle_overlay(
                        window,
                        (show_video_chrome || self.chrome_alpha > 0.01)
                            && !self.sub_direct_adjust_open,
                        cx,
                    ))
                })
                .when(self.sub_direct_adjust_open && !self.is_pip, |v| {
                    v.child(self.render_interactive_subtitle_editor(window, cx))
                })
                .when(
                    (show_video_chrome || self.chrome_alpha > 0.01) && !self.sub_direct_adjust_open,
                    |v| v.child(self.render_video_osc(window, cx)),
                )
                .when(self.drawer_open, |v| v.child(self.render_right_drawer(cx)))
                .when(show_video_chrome || self.chrome_alpha > 0.01, |v| {
                    v.child(self.render_video_top_bar(window, cx))
                })
            })
            .when(
                self.snapshot.output_missing()
                    && !self.is_pip
                    && self.active_popover == ActivePopover::None
                    && !self.show_stats,
                |el| {
                    let lang = self.config.lang();
                    let notice = if self.snapshot.is_audio_only {
                        lang.tr(
                            "暂无音频输出 · 连接设备后继续",
                            "No audio output · Waiting for a device",
                        )
                    } else {
                        lang.tr(
                            "暂无音频输出 · 视频将静音继续",
                            "No audio output · Playing video silently",
                        )
                    };
                    el.child(
                        div()
                            .absolute()
                            .top(px(44.))
                            .left(px(16.))
                            .px_3()
                            .py(px(5.0))
                            .rounded_md()
                            .bg(rgba(0x10141CEE))
                            .border_1()
                            .border_color(rgba(0xFFFF_FF1A))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_sm()
                            .child(notice)
                            .child(
                                div()
                                    .id("missing-audio-report-btn")
                                    .cursor_pointer()
                                    .h(px(22.0))
                                    .px(px(8.0))
                                    .rounded(px(5.0))
                                    .bg(rgba(0xFFB5_471F))
                                    .border_1()
                                    .border_color(rgba(0xFFB5_4748))
                                    .hover(|s| s.bg(rgba(0xFFB5_4733)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(ACCENT_AMBER))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_diagnostics_modal(window, cx);
                                    }))
                                    .child(lang.tr("诊断与反馈…", "Report…")),
                            ),
                    )
                },
            )
            // Stats for Nerds Overlay (works in BOTH Video & Music Mode!)
            .when(has_media && self.show_stats && !self.is_pip, |el| {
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
            // Zero-Telemetry Local Diagnostic Preview & Feedback Modal
            .when(self.active_popover == ActivePopover::Diagnostics, |el| {
                el.child(self.render_diagnostics_modal(window, cx))
            })
            // Cinema / Audiophile Premium Format Pop-up Banner (Dolby Vision / Atmos / HLG / HDR10+ / TrueHD / DTS-HD / DSD)
            .when(
                has_media && !self.is_pip && format_popup_alpha > 0.01,
                |el| el.child(self.render_format_popup_banner(format_popup_alpha)),
            )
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
        if (std_ml.art_max - 232.0).abs() > 0.01 {
            return Err("900x560 default music window should compute 232px base cover");
        }
        let max_4k = MusicLayout::compute(2560.0, 1392.0);
        if (max_4k.art_max - 400.0).abs() > 0.01 {
            return Err("2560x1392 4K maximized music window should scale base cover to 400px");
        }
        let tiny = MusicLayout::compute(260.0, 270.0);
        if tiny.show_art {
            return Err("mini-player should hide cover cleanly");
        }
        // Center of window should map to 0.50 ratio on symmetric music seekbar at 4K too
        let track_left = MUSIC_OSC_PAD_X + max_4k.time_col_w + MUSIC_SEEK_GAP;
        let track_w = (2560.0 - track_left * 2.0).max(1.0);
        let mid_ratio = ((1280.0 - track_left) / track_w).clamp(0.0, 1.0);
        if (mid_ratio - 0.5).abs() > 0.001 {
            return Err("4K maximized music seekbar midpoint should map to 50%");
        }
        // Right-aligned 92px Music volume slider midpoint should map to 50%
        let vol_left = 2560.0 - MUSIC_OSC_PAD_X - VOL_TRACK_W;
        let vol_mid = (((vol_left + VOL_TRACK_W * 0.5) - vol_left) / VOL_TRACK_W).clamp(0.0, 1.0);
        if (vol_mid - 0.5).abs() > 0.001 {
            return Err("Music 92px right-aligned volume slider midpoint should map to 50%");
        }
        let date_str = format_local_stats_date();
        if !date_str.contains("GMT") {
            return Err("Stats for Nerds date formatter should include GMT offset");
        }
        Ok(())
    }

    #[test]
    fn test_seek_settle_guard_prevents_backward_keyframe_snap() -> Result<(), &'static str> {
        let is_plain_semver = APP_VERSION.split('.').count() == 3
            && APP_VERSION
                .split('.')
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        if !is_plain_semver {
            return Err("APP_VERSION should be a plain MAJOR.MINOR.PATCH release version");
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

    #[test]
    fn test_interactive_subtitle_editor_geometry_and_styles() -> Result<(), &'static str> {
        // 1. Call production `compute_corner_resize_scale` directly across all 4 corners & clamp boundaries.
        let corners = [
            (-1.0_f32, -1.0_f32, -40.0_f32, -20.0_f32), // Top-Left pulled outward
            (1.0, -1.0, 40.0, -20.0),                   // Top-Right pulled outward
            (-1.0, 1.0, -40.0, 20.0),                   // Bottom-Left pulled outward
            (1.0, 1.0, 40.0, 20.0),                     // Bottom-Right pulled outward
        ];
        for (sx, sy, dx, dy) in corners {
            let grown = PlayerView::compute_corner_resize_scale(0.78, dx, dy, sx, sy);
            if (grown - 1.04).abs() > 0.02 {
                return Err(
                    "Outward corner drag failed to increase subtitle scale via production formula",
                );
            }
            let shrunk = PlayerView::compute_corner_resize_scale(0.78, -dx, -dy, sx, sy);
            if (shrunk - 0.52).abs() > 0.02 {
                return Err(
                    "Inward corner drag failed to decrease subtitle scale via production formula",
                );
            }
        }
        // Verify 1.99 -> 2.00 and 0.46 -> 0.45 reach exact bounds without f32 threshold lockout.
        let max_s = PlayerView::compute_corner_resize_scale(1.99, 20.0, 10.0, 1.0, 1.0);
        let min_s = PlayerView::compute_corner_resize_scale(0.46, -20.0, -10.0, 1.0, 1.0);
        if (max_s - 2.00).abs() >= 0.005 || (min_s - 0.45).abs() >= 0.005 {
            return Err("Corner resize failed to reach exact 0.45x / 2.00x bounds");
        }

        // 2. Call production `compute_black_bar_snap_target` & `apply_magnetic_subtitle_snap`:
        // Full-frame 16:9 on 16:9 and 2.39:1 on 21:9 ultrawide MUST return `None` (no fake 113% PGS snap!).
        if PlayerView::compute_black_bar_snap_target(1920.0, 1080.0, 3840, 2160, true).is_some()
            || PlayerView::compute_black_bar_snap_target(3440.0, 1440.0, 3840, 1600, true).is_some()
            || PlayerView::compute_black_bar_snap_target(1920.0, 1080.0, 0, 0, false).is_some()
        {
            return Err("Non-letterboxed video must not invent a black-bar snap target");
        }
        let pgs_snap = PlayerView::compute_black_bar_snap_target(1920.0, 1080.0, 1920, 804, true);
        let Some(target) = pgs_snap else {
            return Err("2.39:1 video on 16:9 viewport must expose a black-bar snap target");
        };
        if !(110..=118).contains(&target) {
            return Err("Expected PGS Cinemascope 2.39:1 snap target in 110..=118");
        }
        for raw_pos in [target - 2, target, target + 2] {
            let (out, snapped) = PlayerView::apply_magnetic_subtitle_snap(raw_pos, pgs_snap, true);
            if out != target || !snapped {
                return Err("Expected ±2% proximity to snap to golden black-bar alignment line");
            }
        }
        let (free_pos, snapped) =
            PlayerView::apply_magnetic_subtitle_snap(target - 3, pgs_snap, true);
        if free_pos != target - 3 || snapped {
            return Err("Outside ±2% threshold should release magnetic snap");
        }
        // Text subtitles clamp strictly to 20..=100 so >100% never pushes text off-screen to BLANK.
        let (text_clamped, _) = PlayerView::apply_magnetic_subtitle_snap(118, None, false);
        if text_clamped != 100 {
            return Err("Text subtitle position must clamp at 100% to prevent off-screen blanking");
        }

        // 3. Verify `compute_centered_guide_box_geometry`:
        // (a) Matches measured 1080p libmpv 1-line & 2-line SRT/ASS pixel centers within <= 2.0px!
        let (b1_100, h1_100) = PlayerView::compute_centered_guide_box_geometry(
            1044.0, 1080.0, 0.85, 8.0, 100, 1, false, false,
        );
        let (b2_100, h2_100) = PlayerView::compute_centered_guide_box_geometry(
            1044.0, 1080.0, 0.85, 8.0, 100, 2, false, false,
        );
        let (b2_50, h2_50) = PlayerView::compute_centered_guide_box_geometry(
            1044.0, 1080.0, 0.85, 8.0, 50, 2, false, false,
        );
        let c1_100 = b1_100 + h1_100 * 0.5; // measured libmpv 1-line center = 33.5px
        let c2_100 = b2_100 + h2_100 * 0.5; // measured libmpv 2-line SRT/ASS center = 54.5px
        let c2_50 = b2_50 + h2_50 * 0.5; // measured libmpv 2-line pos=50 center = 588.5px
        if (c1_100 - 33.5).abs() > 2.0 || (c2_100 - 54.5).abs() > 2.0 || (c2_50 - 588.5).abs() > 2.0
        {
            return Err(
                "Guide box vertical center drifted from ground-truth libmpv subtitle center",
            );
        }
        // Verify 720p windowed (overlay_h=684, win_h=720) 2-line scale=1.0 pos=20 stays 100% unclamped & centered!
        let (b720_20, h720_20) = PlayerView::compute_centered_guide_box_geometry(
            684.0, 720.0, 1.0, 8.0, 20, 2, false, false,
        );
        let expected_720_center = 8.0 + 0.80 * (720.0 - 8.0) + 38.0 * 0.88;
        if ((b720_20 + h720_20 * 0.5) - expected_720_center).abs() > 0.05 {
            return Err("720p windowed 2-line pos=20 guide box clipped off exact subtitle center");
        }

        // (b) Strictly decreasing + exact inverse roundtrip across full text (20..=100) & PGS (50..=135) ranges!
        for (overlay_h, win_h) in [(204.0_f32, 240.0_f32), (1044.0, 1080.0), (2160.0, 2160.0)] {
            for base_margin in [8.0_f32, 20.0_f32] {
                for lines in [1_usize, 2_usize] {
                    for is_bmp in [false, true] {
                        let (p_min, p_max) = if is_bmp { (50, 135) } else { (20, 100) };
                        let (mut prev, box_h) = PlayerView::compute_centered_guide_box_geometry(
                            overlay_h,
                            win_h,
                            0.85,
                            base_margin,
                            p_min,
                            lines,
                            is_bmp,
                            false,
                        );
                        let inv_first = PlayerView::compute_pos_from_centered_guide_box_bottom(
                            overlay_h,
                            win_h,
                            0.85,
                            base_margin,
                            prev,
                            lines,
                            is_bmp,
                            false,
                        );
                        if inv_first != p_min {
                            return Err("Exact inverse roundtrip failed at top range boundary");
                        }
                        for p in (p_min + 1)..=p_max {
                            let (cur, _) = PlayerView::compute_centered_guide_box_geometry(
                                overlay_h,
                                win_h,
                                0.85,
                                base_margin,
                                p,
                                lines,
                                is_bmp,
                                false,
                            );
                            if !(cur < prev && cur >= 1.0) {
                                return Err(
                                    "Guide box bottom must decrease strictly on every 1% step",
                                );
                            }
                            let inv = PlayerView::compute_pos_from_centered_guide_box_bottom(
                                overlay_h,
                                win_h,
                                0.85,
                                base_margin,
                                cur,
                                lines,
                                is_bmp,
                                false,
                            );
                            if inv != p {
                                return Err("Exact inverse guide-box drag roundtrip failed");
                            }
                            prev = cur;
                        }
                        let (b100, _) = PlayerView::compute_centered_guide_box_geometry(
                            overlay_h,
                            win_h,
                            0.85,
                            base_margin,
                            100,
                            lines,
                            is_bmp,
                            false,
                        );
                        let (b_end_low, _) = PlayerView::compute_centered_guide_box_geometry(
                            overlay_h,
                            win_h,
                            0.85,
                            base_margin,
                            p_max,
                            lines,
                            is_bmp,
                            false,
                        );
                        let start_center_y = win_h - (b100 + box_h * 0.5);
                        let end_y_low = start_center_y + (b100 - b_end_low);
                        if end_y_low >= win_h {
                            return Err("Bottom drag range unreachable from guide-box center");
                        }
                    }
                }
            }
        }

        // 4. Verify 4 Cinema & HDR style presets match macOS specs (zero rainbow dots).
        let white = crate::storage::subtitle_style_spec(0);
        let hdr = crate::storage::subtitle_style_spec(1);
        let gold = crate::storage::subtitle_style_spec(2);
        let glass_box = crate::storage::subtitle_style_spec(3);
        let clamped = crate::storage::subtitle_style_spec(99);
        if white.has_glass_box
            || hdr.rgb_u32 != 0x00CF_D6E0
            || gold.rgb_u32 != 0x00FD_E047
            || !glass_box.has_glass_box
            || glass_box.mpv_border_size > 0.001
            || clamped.index != 0
        {
            return Err("Cinema & HDR subtitle style presets diverged from macOS specification");
        }
        Ok(())
    }
}
