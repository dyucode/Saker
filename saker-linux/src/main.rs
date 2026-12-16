mod engine;
mod gst_nvdec;
mod mpv_gl;
mod storage;

use engine::PlayerEngine;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use storage::{
    HistoryItem, LinuxConfig, ProcMetrics, display_title_for_path, format_time, is_audio_path,
    load_config, load_history, lookup_resume, save_config, upsert_history,
};

const APP_ID: &str = "io.github.dyucode.Saker";

struct AppState {
    engine: Rc<PlayerEngine>,
    config: RefCell<LinuxConfig>,
    history: RefCell<Vec<HistoryItem>>,
    current_path: RefCell<String>,
    is_audio_mode: Cell<bool>,
    in_player_view: Cell<bool>,
    gl_ready: Cell<bool>,
    pending_open: RefCell<Option<(String, Option<f64>)>>,
    stats_visible: Cell<bool>,
    chrome_visible: Cell<bool>,
    is_seeking_slider: Cell<bool>,
    seek_target: Cell<f64>,
    seek_timer: RefCell<Option<glib::SourceId>>,
    applied_letterbox_for: RefCell<String>,
    whisper_shown_for: RefCell<String>,
    hide_timer: RefCell<Option<glib::SourceId>>,
    whisper_timer: RefCell<Option<glib::SourceId>>,
    tick_timer: RefCell<Option<glib::SourceId>>,
    metrics: RefCell<ProcMetrics>,
    window: adw::ApplicationWindow,
    root_stack: gtk4::Stack,
    welcome_content: gtk4::Box,
    gl_area: gtk4::GLArea,
    cinema_header: adw::HeaderBar,
    cinema_title: gtk4::Label,
    cinema_osc: gtk4::Box,
    stats_box: gtk4::Box,
    stats_body: gtk4::Label,
    whisper_label: gtk4::Label,
    subtitle_label: gtk4::Label,
    music_overlay: gtk4::Box,
    music_title: gtk4::Label,
    music_sub: gtk4::Label,
    play_btn: gtk4::Button,
    mute_btn: gtk4::Button,
    seek_scale: gtk4::Scale,
    vol_scale: gtk4::Scale,
    elapsed_lbl: gtk4::Label,
    remaining_lbl: gtk4::Label,
    speed_btn: gtk4::MenuButton,
    audio_btn: gtk4::MenuButton,
    sub_btn: gtk4::MenuButton,
    stats_btn: gtk4::Button,
    fs_btn: gtk4::Button,
    audio_popover_box: gtk4::Box,
    sub_popover_box: gtk4::Box,
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    let state_slot: Rc<RefCell<Option<Rc<AppState>>>> = Rc::new(RefCell::new(None));

    app.connect_startup(|_| {
        // Ensure `LC_NUMERIC=C` after GTK initializes locale and before `mpv_create()`.
        // SAFETY: Called once on main thread during GTK startup before mpv/worker threads exist.
        unsafe {
            let res = libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
            if res.is_null() {
                eprintln!("[saker] warning: failed to set LC_NUMERIC=C");
            }
        }
        // Force GNOME dark color scheme so there is NEVER a bright white titlebar!
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);

        let provider = gtk4::CssProvider::new();
        provider.load_from_string(include_str!("style.css"));
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });

    {
        let slot = Rc::clone(&state_slot);
        app.connect_activate(move |app| {
            let state = ensure_window(app, &slot);
            state.window.present();
        });
    }

    {
        let slot = Rc::clone(&state_slot);
        app.connect_open(move |app, files, _| {
            let state = ensure_window(app, &slot);
            state.window.present();
            if let Some(first) = files.first() {
                let path = first
                    .path()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| first.uri().to_string());
                open_media(&state, &path, true);
            }
        });
    }

    app.run()
}

fn ensure_window(
    app: &adw::Application,
    slot: &Rc<RefCell<Option<Rc<AppState>>>>,
) -> Rc<AppState> {
    if let Some(existing) = slot.borrow().as_ref() {
        return Rc::clone(existing);
    }

    let cfg = load_config();
    let history = load_history();
    let engine = match PlayerEngine::new(cfg.hwdec_enabled, cfg.volume, cfg.sub_scale) {
        Ok(e) => Rc::new(e),
        Err(err) => {
            eprintln!("[saker] fatal playback engine init error: {err}");
            std::process::exit(1);
        }
    };

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Saker")
        .default_width(1060)
        .default_height(640)
        .build();
    window.add_css_class("saker-window");

    let root_stack = gtk4::Stack::builder()
        .transition_type(gtk4::StackTransitionType::Crossfade)
        .transition_duration(160)
        .build();

    // =========================================================================
    // PAGE 1: WELCOME (Single native dark AdwHeaderBar — zero double titlebar!)
    // =========================================================================
    let welcome_page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    welcome_page.add_css_class("welcome-canvas");

    let welcome_header = adw::HeaderBar::new();
    welcome_header.add_css_class("welcome-header");
    welcome_header.set_title_widget(Some(&gtk4::Label::new(Some("Saker"))));

    let welcome_prefs_btn = gtk4::Button::builder()
        .icon_name("emblem-system-symbolic")
        .tooltip_text("设置")
        .build();
    welcome_header.pack_end(&welcome_prefs_btn);

    let welcome_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .build();
    let welcome_clamp = adw::Clamp::builder()
        .maximum_size(760)
        .margin_top(28)
        .margin_bottom(32)
        .margin_start(28)
        .margin_end(28)
        .build();
    let welcome_content = gtk4::Box::new(gtk4::Orientation::Vertical, 20);
    welcome_clamp.set_child(Some(&welcome_content));
    welcome_scroll.set_child(Some(&welcome_clamp));

    welcome_page.append(&welcome_header);
    welcome_page.append(&welcome_scroll);
    root_stack.add_named(&welcome_page, Some("welcome"));

    // =========================================================================
    // PAGE 2: CINEMA / MUSIC PLAYER (GtkOverlay over GtkGLArea — true Alpha!)
    // =========================================================================
    let overlay = gtk4::Overlay::new();
    overlay.add_css_class("cinema-root");

    let gl_area = gtk4::GLArea::new();
    gl_area.set_hexpand(true);
    gl_area.set_vexpand(true);
    gl_area.set_auto_render(false);
    gl_area.set_has_depth_buffer(false);
    gl_area.set_has_stencil_buffer(false);
    overlay.set_child(Some(&gl_area));

    // Overlay 4: Music Stage (shown only for audio-only files)
    let music_overlay = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    music_overlay.add_css_class("music-stage");
    music_overlay.set_hexpand(true);
    music_overlay.set_vexpand(true);
    music_overlay.set_halign(gtk4::Align::Fill);
    music_overlay.set_valign(gtk4::Align::Fill);
    music_overlay.set_visible(false);

    let music_center = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    music_center.set_valign(gtk4::Align::Center);
    music_center.set_halign(gtk4::Align::Center);
    music_center.set_vexpand(true);
    music_center.set_margin_bottom(84);

    let music_disc = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    music_disc.add_css_class("music-disc-card");
    music_disc.set_halign(gtk4::Align::Center);
    music_disc.set_valign(gtk4::Align::Center);
    let music_icon = gtk4::Image::builder()
        .icon_name("audio-x-generic-symbolic")
        .pixel_size(72)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .vexpand(true)
        .build();
    music_disc.append(&music_icon);

    let music_title = gtk4::Label::new(Some(""));
    music_title.add_css_class("music-track-title");
    music_title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    music_title.set_max_width_chars(44);

    let music_sub = gtk4::Label::new(Some(""));
    music_sub.add_css_class("music-track-sub");

    music_center.append(&music_disc);
    music_center.append(&music_title);
    music_center.append(&music_sub);
    music_overlay.append(&music_center);
    overlay.add_overlay(&music_overlay);

    // Overlay 1 (Top): Single floating dark AdwHeaderBar (native GNOME - □ ×!)
    let cinema_header = adw::HeaderBar::new();
    cinema_header.add_css_class("cinema-header");
    cinema_header.set_valign(gtk4::Align::Start);
    cinema_header.set_halign(gtk4::Align::Fill);

    let back_btn = gtk4::Button::builder()
        .icon_name("go-previous-symbolic")
        .tooltip_text("返回主页 (Esc)")
        .build();
    cinema_header.pack_start(&back_btn);

    let cinema_title = gtk4::Label::new(Some("Saker"));
    cinema_title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    cinema_title.set_max_width_chars(56);
    cinema_header.set_title_widget(Some(&cinema_title));

    let stats_btn = gtk4::Button::builder()
        .icon_name("utilities-system-monitor-symbolic")
        .tooltip_text("统计信息 (I)")
        .build();
    let player_prefs_btn = gtk4::Button::builder()
        .icon_name("emblem-system-symbolic")
        .tooltip_text("设置")
        .build();
    cinema_header.pack_end(&player_prefs_btn);
    cinema_header.pack_end(&stats_btn);
    overlay.add_overlay(&cinema_header);

    // Overlay 2 (Top-Left): Floating Stats for Nerds HUD (true Alpha over video!)
    let stats_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    stats_box.add_css_class("stats-hud");
    stats_box.set_halign(gtk4::Align::Start);
    stats_box.set_valign(gtk4::Align::Start);
    stats_box.set_can_target(false);
    stats_box.set_visible(false);

    let stats_title = gtk4::Label::new(Some("SAKER · STATS FOR NERDS (I)"));
    stats_title.add_css_class("stats-title");
    stats_title.set_halign(gtk4::Align::Start);
    let stats_body = gtk4::Label::new(Some("Loading telemetry..."));
    stats_body.add_css_class("stats-body");
    stats_body.set_halign(gtk4::Align::Start);
    stats_body.set_xalign(0.0);
    stats_box.append(&stats_title);
    stats_box.append(&stats_body);
    overlay.add_overlay(&stats_box);

    // Overlay 3 (Top-Right): 2.5s calm white whisper format badge
    let whisper_label = gtk4::Label::new(Some(""));
    whisper_label.add_css_class("whisper-badge");
    whisper_label.set_halign(gtk4::Align::End);
    whisper_label.set_valign(gtk4::Align::Start);
    whisper_label.set_can_target(false);
    whisper_label.set_visible(false);
    overlay.add_overlay(&whisper_label);

    // Overlay 4 (Bottom-Center): Native HiDPI subtitle overlay for Jetson NVDEC
    let subtitle_label = gtk4::Label::new(Some(""));
    subtitle_label.add_css_class("saker-subtitle");
    subtitle_label.set_halign(gtk4::Align::Center);
    subtitle_label.set_valign(gtk4::Align::End);
    subtitle_label.set_justify(gtk4::Justification::Center);
    subtitle_label.set_wrap(true);
    subtitle_label.set_max_width_chars(68);
    subtitle_label.set_can_target(false);
    subtitle_label.set_visible(false);
    overlay.add_overlay(&subtitle_label);

    // Overlay 5 (Bottom): Floating gradient OSC with The Saker Line
    let cinema_osc = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    cinema_osc.add_css_class("cinema-osc");
    cinema_osc.set_valign(gtk4::Align::End);
    cinema_osc.set_halign(gtk4::Align::Fill);

    let time_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    let elapsed_lbl = gtk4::Label::new(Some("00:00"));
    elapsed_lbl.add_css_class("time-label");
    let time_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    time_spacer.set_hexpand(true);
    let remaining_lbl = gtk4::Label::new(Some("-00:00"));
    remaining_lbl.add_css_class("time-label-dim");
    time_row.append(&elapsed_lbl);
    time_row.append(&time_spacer);
    time_row.append(&remaining_lbl);

    let seek_adj = gtk4::Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0);
    let seek_scale = gtk4::Scale::new(gtk4::Orientation::Horizontal, Some(&seek_adj));
    seek_scale.set_draw_value(false);
    seek_scale.set_hexpand(true);
    seek_scale.add_css_class("saker-seek");

    let transport = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);

    let seek_back_btn = gtk4::Button::builder()
        .icon_name("media-seek-backward-symbolic")
        .tooltip_text("后退 10 秒 (←)")
        .build();
    seek_back_btn.add_css_class("osc-btn");

    let play_btn = gtk4::Button::builder()
        .icon_name("media-playback-pause-symbolic")
        .tooltip_text("播放 / 暂停 (Space)")
        .build();
    play_btn.add_css_class("osc-btn");

    let seek_fwd_btn = gtk4::Button::builder()
        .icon_name("media-seek-forward-symbolic")
        .tooltip_text("前进 10 秒 (→)")
        .build();
    seek_fwd_btn.add_css_class("osc-btn");

    let mute_btn = gtk4::Button::builder()
        .icon_name("audio-volume-high-symbolic")
        .tooltip_text("静音 (M)")
        .build();
    mute_btn.add_css_class("osc-btn");

    let vol_adj = gtk4::Adjustment::new(cfg.volume, 0.0, 150.0, 5.0, 10.0, 0.0);
    let vol_scale = gtk4::Scale::new(gtk4::Orientation::Horizontal, Some(&vol_adj));
    vol_scale.set_draw_value(false);
    vol_scale.set_width_request(96);
    vol_scale.add_css_class("saker-vol");

    let transport_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    transport_spacer.set_hexpand(true);

    // Speed popover
    let speed_popover = gtk4::Popover::new();
    let speed_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    speed_box.set_margin_top(6);
    speed_box.set_margin_bottom(6);
    speed_box.set_margin_start(6);
    speed_box.set_margin_end(6);
    speed_popover.set_child(Some(&speed_box));
    let speed_btn = gtk4::MenuButton::builder()
        .label("1.0×")
        .popover(&speed_popover)
        .tooltip_text("播放速度")
        .build();
    speed_btn.add_css_class("osc-btn");

    // Audio track popover
    let audio_popover = gtk4::Popover::new();
    let audio_popover_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    audio_popover_box.set_margin_top(8);
    audio_popover_box.set_margin_bottom(8);
    audio_popover_box.set_margin_start(8);
    audio_popover_box.set_margin_end(8);
    audio_popover.set_child(Some(&audio_popover_box));
    let audio_btn = gtk4::MenuButton::builder()
        .icon_name("audio-speakers-symbolic")
        .popover(&audio_popover)
        .tooltip_text("音轨")
        .build();
    audio_btn.add_css_class("osc-btn");

    // Subtitle track popover
    let sub_popover = gtk4::Popover::new();
    let sub_popover_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    sub_popover_box.set_margin_top(8);
    sub_popover_box.set_margin_bottom(8);
    sub_popover_box.set_margin_start(8);
    sub_popover_box.set_margin_end(8);
    sub_popover.set_child(Some(&sub_popover_box));
    let sub_btn = gtk4::MenuButton::builder()
        .icon_name("media-view-subtitles-symbolic")
        .popover(&sub_popover)
        .tooltip_text("字幕")
        .build();
    sub_btn.add_css_class("osc-btn");

    let fs_btn = gtk4::Button::builder()
        .icon_name("view-fullscreen-symbolic")
        .tooltip_text("全屏 (F)")
        .build();
    fs_btn.add_css_class("osc-btn");

    transport.append(&seek_back_btn);
    transport.append(&play_btn);
    transport.append(&seek_fwd_btn);
    transport.append(&mute_btn);
    transport.append(&vol_scale);
    transport.append(&transport_spacer);
    transport.append(&speed_btn);
    transport.append(&audio_btn);
    transport.append(&sub_btn);
    transport.append(&fs_btn);

    cinema_osc.append(&time_row);
    cinema_osc.append(&seek_scale);
    cinema_osc.append(&transport);
    overlay.add_overlay(&cinema_osc);

    root_stack.add_named(&overlay, Some("player"));
    root_stack.set_visible_child_name("welcome");
    window.set_content(Some(&root_stack));

    let state = Rc::new(AppState {
        engine,
        config: RefCell::new(cfg),
        history: RefCell::new(history),
        current_path: RefCell::new(String::new()),
        is_audio_mode: Cell::new(false),
        in_player_view: Cell::new(false),
        gl_ready: Cell::new(false),
        pending_open: RefCell::new(None),
        stats_visible: Cell::new(false),
        chrome_visible: Cell::new(true),
        is_seeking_slider: Cell::new(false),
        seek_target: Cell::new(0.0),
        seek_timer: RefCell::new(None),
        applied_letterbox_for: RefCell::new(String::new()),
        whisper_shown_for: RefCell::new(String::new()),
        hide_timer: RefCell::new(None),
        whisper_timer: RefCell::new(None),
        tick_timer: RefCell::new(None),
        metrics: RefCell::new(ProcMetrics::new()),
        window: window.clone(),
        root_stack,
        welcome_content,
        gl_area: gl_area.clone(),
        cinema_header,
        cinema_title,
        cinema_osc,
        stats_box,
        stats_body,
        whisper_label,
        subtitle_label,
        music_overlay,
        music_title,
        music_sub,
        play_btn: play_btn.clone(),
        mute_btn: mute_btn.clone(),
        seek_scale: seek_scale.clone(),
        vol_scale: vol_scale.clone(),
        elapsed_lbl,
        remaining_lbl,
        speed_btn: speed_btn.clone(),
        audio_btn: audio_btn.clone(),
        sub_btn: sub_btn.clone(),
        stats_btn: stats_btn.clone(),
        fs_btn: fs_btn.clone(),
        audio_popover_box,
        sub_popover_box,
    });

    // Populate speed popover
    for sp in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0] {
        let btn = gtk4::Button::with_label(&format!("{sp:.2}×"));
        btn.add_css_class("flat");
        let st = Rc::clone(&state);
        let pop = speed_popover.clone();
        btn.connect_clicked(move |_| {
            st.engine.set_speed(sp);
            st.speed_btn.set_label(&format!("{sp:.2}×"));
            pop.popdown();
        });
        speed_box.append(&btn);
    }

    // Wire GtkGLArea realize / map / render / unrealize to libmpv OpenGL/EGL render context
    {
        let weak_st = Rc::downgrade(&state);
        gl_area.connect_realize(move |area| {
            let Some(st) = weak_st.upgrade() else {
                return;
            };
            area.make_current();
            if let Some(err) = area.error() {
                eprintln!("[saker] GLArea realize error: {err}");
                return;
            }
            let weak_area: glib::SendWeakRef<gtk4::GLArea> = area.downgrade().into();
            let pending = Arc::new(AtomicBool::new(false));
            match st.engine.init_gl_render_context(move || {
                if pending.swap(true, Ordering::AcqRel) {
                    return;
                }
                let pending_inner = Arc::clone(&pending);
                let weak_inner = weak_area.clone();
                glib::idle_add_once(move || {
                    pending_inner.store(false, Ordering::Release);
                    if let Some(a) = weak_inner.upgrade()
                        && a.is_mapped()
                    {
                        a.queue_render();
                    }
                });
            }) {
                Ok(()) => {
                    st.gl_ready.set(true);
                    try_open_pending(&st);
                    area.queue_render();
                }
                Err(err) => {
                    eprintln!("[saker] {err}");
                }
            }
        });
    }
    gl_area.connect_map(|area| {
        area.queue_render();
    });
    {
        let weak_st = Rc::downgrade(&state);
        gl_area.connect_render(move |area, _gl_ctx| {
            if let Some(st) = weak_st.upgrade() {
                let scale = area.scale_factor().max(1);
                let w = area.width() * scale;
                let h = area.height() * scale;
                st.engine.render_into_current_fbo(w, h);
            }
            glib::Propagation::Stop
        });
    }
    {
        let weak_st = Rc::downgrade(&state);
        gl_area.connect_unrealize(move |area| {
            if let Some(st) = weak_st.upgrade() {
                st.gl_ready.set(false);
                area.make_current();
                let valid = area.error().is_none()
                    && area.context().is_some()
                    && area.context() == gdk::GLContext::current();
                if valid {
                    st.engine.free_gl_render_context();
                } else {
                    eprintln!("[saker] GL context unavailable during unrealize teardown");
                }
            }
        });
    }

    // Populate Welcome View
    rebuild_welcome(&state);

    // Wire buttons
    {
        let st = Rc::clone(&state);
        back_btn.connect_clicked(move |_| return_to_welcome(&st));
    }
    {
        let st = Rc::clone(&state);
        play_btn.connect_clicked(move |_| {
            st.engine.toggle_pause();
            wake_chrome(&st);
        });
    }
    {
        let st = Rc::clone(&state);
        seek_back_btn.connect_clicked(move |_| {
            st.engine.seek_relative(-10.0);
            wake_chrome(&st);
        });
    }
    {
        let st = Rc::clone(&state);
        seek_fwd_btn.connect_clicked(move |_| {
            st.engine.seek_relative(10.0);
            wake_chrome(&st);
        });
    }
    {
        let st = Rc::clone(&state);
        mute_btn.connect_clicked(move |_| {
            let b = st.engine.poll_basic();
            st.engine.set_mute(!b.muted);
            wake_chrome(&st);
        });
    }
    {
        let st = Rc::clone(&state);
        vol_scale.connect_value_changed(move |sc| {
            let v = sc.value();
            st.engine.set_volume(v);
            st.config.borrow_mut().volume = v;
        });
    }
    {
        let st = Rc::clone(&state);
        seek_scale.connect_change_value(move |sc, _, val| {
            let clamped = val.clamp(sc.adjustment().lower(), sc.adjustment().upper());
            st.is_seeking_slider.set(true);
            st.seek_target.set(clamped);
            st.elapsed_lbl.set_text(&format_time(clamped));
            wake_chrome(&st);
            if let Some(id) = st.seek_timer.borrow_mut().take() {
                id.remove();
            }
            let weak = Rc::downgrade(&st);
            let id = glib::timeout_add_local_once(Duration::from_millis(100), move || {
                if let Some(st2) = weak.upgrade() {
                    *st2.seek_timer.borrow_mut() = None;
                    st2.engine.seek_absolute(st2.seek_target.get());
                    st2.is_seeking_slider.set(false);
                }
            });
            *st.seek_timer.borrow_mut() = Some(id);
            glib::Propagation::Proceed
        });
    }
    {
        let st = Rc::clone(&state);
        fs_btn.connect_clicked(move |_| toggle_fullscreen(&st));
    }
    {
        let st = Rc::clone(&state);
        stats_btn.connect_clicked(move |_| toggle_stats(&st));
    }
    {
        let st = Rc::clone(&state);
        welcome_prefs_btn.connect_clicked(move |_| show_preferences(&st));
    }
    {
        let st = Rc::clone(&state);
        player_prefs_btn.connect_clicked(move |_| show_preferences(&st));
    }

    // Refresh audio/sub track popovers right when opened
    {
        let st = Rc::clone(&state);
        let pop = audio_popover.clone();
        audio_popover.connect_show(move |_| populate_audio_tracks(&st, &pop));
    }
    {
        let st = Rc::clone(&state);
        let pop = sub_popover.clone();
        sub_popover.connect_show(move |_| populate_sub_tracks(&st, &pop));
    }

    // Mouse motion over player wakes chrome & resets 2.5s auto-hide
    {
        let st = Rc::clone(&state);
        let motion = gtk4::EventControllerMotion::new();
        motion.connect_motion(move |_, _, _| {
            if st.in_player_view.get() {
                wake_chrome(&st);
            }
        });
        overlay.add_controller(motion);
    }

    // Click on video canvas: single-click play/pause, double-click fullscreen
    {
        let st = Rc::clone(&state);
        let click = gtk4::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        click.connect_released(move |_, n_press, _, _| {
            if n_press == 2 {
                toggle_fullscreen(&st);
            } else if n_press == 1 {
                st.engine.toggle_pause();
                wake_chrome(&st);
            }
        });
        gl_area.add_controller(click);
    }

    // Scroll wheel on video adjusts volume
    {
        let st = Rc::clone(&state);
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        scroll.connect_scroll(move |_, _, dy| {
            let cur = st.vol_scale.value();
            let next = (cur - dy * 5.0).clamp(0.0, 150.0);
            st.vol_scale.set_value(next);
            st.engine.set_volume(next);
            wake_chrome(&st);
            glib::Propagation::Stop
        });
        gl_area.add_controller(scroll);
    }

    // Drag & Drop files onto window
    {
        let st = Rc::clone(&state);
        let drop_target = gtk4::DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
        drop_target.connect_drop(move |_, val, _, _| {
            if let Ok(file) = val.get::<gio::File>() {
                let path = file
                    .path()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file.uri().to_string());
                open_media(&st, &path, true);
                return true;
            }
            false
        });
        window.add_controller(drop_target);
    }

    // Keyboard shortcuts
    {
        let st = Rc::clone(&state);
        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if !st.in_player_view.get() {
                return glib::Propagation::Proceed;
            }
            match key {
                gdk::Key::space => {
                    st.engine.toggle_pause();
                    wake_chrome(&st);
                    glib::Propagation::Stop
                }
                gdk::Key::Left => {
                    st.engine.seek_relative(-10.0);
                    wake_chrome(&st);
                    glib::Propagation::Stop
                }
                gdk::Key::Right => {
                    st.engine.seek_relative(10.0);
                    wake_chrome(&st);
                    glib::Propagation::Stop
                }
                gdk::Key::Up => {
                    let next = (st.vol_scale.value() + 5.0).clamp(0.0, 150.0);
                    st.vol_scale.set_value(next);
                    st.engine.set_volume(next);
                    wake_chrome(&st);
                    glib::Propagation::Stop
                }
                gdk::Key::Down => {
                    let next = (st.vol_scale.value() - 5.0).clamp(0.0, 150.0);
                    st.vol_scale.set_value(next);
                    st.engine.set_volume(next);
                    wake_chrome(&st);
                    glib::Propagation::Stop
                }
                gdk::Key::m | gdk::Key::M => {
                    let b = st.engine.poll_basic();
                    st.engine.set_mute(!b.muted);
                    wake_chrome(&st);
                    glib::Propagation::Stop
                }
                gdk::Key::f | gdk::Key::F => {
                    toggle_fullscreen(&st);
                    glib::Propagation::Stop
                }
                gdk::Key::i | gdk::Key::I => {
                    toggle_stats(&st);
                    glib::Propagation::Stop
                }
                gdk::Key::Escape => {
                    if st.window.is_fullscreen() {
                        st.window.unfullscreen();
                    } else if st.stats_visible.get() {
                        toggle_stats(&st);
                    } else {
                        return_to_welcome(&st);
                    }
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        window.add_controller(key_ctrl);
    }

    // Save progress & config cleanly on window close and stop timers
    {
        let weak_st = Rc::downgrade(&state);
        let slot_close = Rc::clone(slot);
        window.connect_close_request(move |_| {
            if let Some(st) = weak_st.upgrade() {
                if let Some(id) = st.tick_timer.borrow_mut().take() {
                    id.remove();
                }
                if let Some(id) = st.hide_timer.borrow_mut().take() {
                    id.remove();
                }
                if let Some(id) = st.whisper_timer.borrow_mut().take() {
                    id.remove();
                }
                if let Some(id) = st.seek_timer.borrow_mut().take() {
                    id.remove();
                }
                save_current_progress(&st);
                save_config(&st.config.borrow());
                st.engine.stop();
            }
            *slot_close.borrow_mut() = None;
            glib::Propagation::Proceed
        });
    }

    // 250ms lightweight UI ticker: always drains mpv events; polls minimal properties only when needed!
    {
        let weak_st = Rc::downgrade(&state);
        let tick_id = glib::timeout_add_local(Duration::from_millis(250), move || {
            let Some(st) = weak_st.upgrade() else {
                return glib::ControlFlow::Break;
            };
            // Always drain mpv event queue so `mpv_command_async` replies never fill it!
            st.engine.drain_events();

            if !st.in_player_view.get() {
                return glib::ControlFlow::Continue;
            }

            // Update native GTK4 subtitle overlay even when OSC chrome is auto-hidden!
            if st.engine.is_using_nvdec() {
                let pos = st.engine.poll_basic().position;
                let sub_txt = st.engine.current_subtitle_text(pos);
                if sub_txt.is_empty() {
                    if st.subtitle_label.is_visible() {
                        st.subtitle_label.set_visible(false);
                    }
                } else {
                    if st.subtitle_label.text() != sub_txt {
                        st.subtitle_label.set_text(&sub_txt);
                    }
                    let bottom_margin = if st.chrome_visible.get() { 112 } else { 26 };
                    st.subtitle_label.set_margin_bottom(bottom_margin);
                    if !st.subtitle_label.is_visible() {
                        st.subtitle_label.set_visible(true);
                    }
                }
            } else if st.subtitle_label.is_visible() {
                st.subtitle_label.set_visible(false);
            }

            // Update bottom bar only if chrome is visible (or audio mode)
            if st.chrome_visible.get() || st.is_audio_mode.get() {
                let b = st.engine.poll_basic();
                st.play_btn.set_icon_name(if b.paused {
                    "media-playback-start-symbolic"
                } else {
                    "media-playback-pause-symbolic"
                });
                st.mute_btn.set_icon_name(if b.muted || b.volume <= 0.1 {
                    "audio-volume-muted-symbolic"
                } else if b.volume < 50.0 {
                    "audio-volume-medium-symbolic"
                } else {
                    "audio-volume-high-symbolic"
                });
                if b.duration > 0.0 && !st.is_seeking_slider.get() {
                    st.seek_scale.set_range(0.0, b.duration);
                    st.seek_scale.set_value(b.position);
                    st.elapsed_lbl.set_text(&format_time(b.position));
                    st.remaining_lbl
                        .set_text(&format!("-{}", format_time((b.duration - b.position).max(0.0))));
                }
            }

            let cur_path = st.current_path.borrow().clone();
            let need_letterbox = !st.is_audio_mode.get()
                && st.config.borrow().auto_letterbox_sub
                && *st.applied_letterbox_for.borrow() != cur_path;
            let need_whisper = !cur_path.is_empty() && *st.whisper_shown_for.borrow() != cur_path;

            if st.stats_visible.get() || need_letterbox || need_whisper || st.is_audio_mode.get() {
                let t = st.engine.poll_full_telemetry();

                if need_letterbox && t.width > 0 && t.height > 0 {
                    *st.applied_letterbox_for.borrow_mut() = cur_path.clone();
                    st.engine.apply_auto_letterbox_sub(
                        st.gl_area.width() as f32,
                        st.gl_area.height() as f32,
                        t.width,
                        t.height,
                    );
                }

                if need_whisper && (t.width > 0 || !t.audio_codec.is_empty()) {
                    *st.whisper_shown_for.borrow_mut() = cur_path;
                    let mut tags = Vec::new();
                    if t.gamma == "pq" {
                        tags.push("HDR10".to_string());
                    } else if t.gamma == "hlg" {
                        tags.push("HLG".to_string());
                    }
                    if !t.hwdec_current.is_empty() && t.hwdec_current != "no" {
                        tags.push(t.hwdec_current.to_uppercase());
                    } else if t.video_codec.contains("nvv4l2dec") {
                        tags.push("NVDEC · NVV4L2".to_string());
                    }
                    if !t.audio_codec.is_empty() {
                        let ac = t.audio_codec.to_uppercase();
                        if ac.contains("TRUEHD") || ac.contains("DTS") || ac.contains("FLAC") {
                            tags.push(ac);
                        }
                    }
                    if !tags.is_empty() {
                        show_whisper(&st, &tags.join("  ·  "));
                    }
                }

                if st.is_audio_mode.get() && !t.audio_codec.is_empty() {
                    let ao = if t.current_ao.is_empty() {
                        "audio"
                    } else {
                        &t.current_ao
                    };
                    st.music_sub.set_text(&format!(
                        "{} · {} ch · {}",
                        t.audio_codec.to_uppercase(),
                        t.audio_channels.max(2),
                        ao
                    ));
                }

                if st.stats_visible.get() {
                    let (cpu, rss) = st.metrics.borrow_mut().sample();
                    let hw = if t.hwdec_current.is_empty() || t.hwdec_current == "no" {
                        "Software (CPU)"
                    } else {
                        &t.hwdec_current
                    };
                    let engine_tag = if st.engine.is_using_nvdec() {
                        "Jetson NVDEC GL"
                    } else {
                        "libmpv EGL"
                    };
                    let hdr = match t.gamma.as_str() {
                        "pq" => "HDR10 (PQ)",
                        "hlg" => "HLG",
                        "" => "SDR / Auto",
                        other => other,
                    };
                    let ao = if t.current_ao.is_empty() {
                        "Unknown"
                    } else {
                        &t.current_ao
                    };
                    let text = format!(
                        "VIDEO     {}  {}×{}  {:.3} fps\n\
                         DECODER   {}   ({})\n\
                         COLOR     {} / {}\n\
                         DROPPED   {} frames\n\
                         AUDIO     {} ({} ch)  →  {}\n\
                         STREAM    {:.1} Mbps   Buffer {:.1} s\n\
                         SYSTEM    CPU {:.1}%   RAM {:.1} MB",
                        if t.video_codec.is_empty() {
                            "—"
                        } else {
                            &t.video_codec
                        },
                        t.width,
                        t.height,
                        t.fps,
                        hw,
                        engine_tag,
                        hdr,
                        if t.colormatrix.is_empty() {
                            "—"
                        } else {
                            &t.colormatrix
                        },
                        t.dropped_frames,
                        if t.audio_codec.is_empty() {
                            "—"
                        } else {
                            &t.audio_codec
                        },
                        t.audio_channels,
                        ao,
                        t.bitrate_mbps,
                        t.cache_secs,
                        cpu,
                        rss
                    );
                    st.stats_body.set_text(&text);
                }
            }

            glib::ControlFlow::Continue
        });
        *state.tick_timer.borrow_mut() = Some(tick_id);
    }

    *slot.borrow_mut() = Some(Rc::clone(&state));
    state
}

fn open_media(st: &Rc<AppState>, path: &str, allow_resume: bool) {
    save_current_progress(st);
    let audio_only = is_audio_path(path);
    let resume = if allow_resume && st.config.borrow().auto_resume {
        lookup_resume(&st.history.borrow(), path)
    } else {
        None
    };

    *st.current_path.borrow_mut() = path.to_string();
    st.is_audio_mode.set(audio_only);
    st.in_player_view.set(true);
    st.applied_letterbox_for.borrow_mut().clear();
    st.whisper_shown_for.borrow_mut().clear();

    let title = display_title_for_path(path);
    st.cinema_title.set_text(&title);
    st.window.set_title(Some(&format!("{title} — Saker")));
    st.music_title.set_text(&title);
    st.music_sub.set_text("Pure-Rust / libmpv Audio");
    st.music_overlay.set_visible(audio_only);
    st.audio_btn.set_visible(!audio_only);
    st.sub_btn.set_visible(!audio_only);

    *st.pending_open.borrow_mut() = Some((path.to_string(), resume));
    st.root_stack.set_visible_child_name("player");
    try_open_pending(st);
    wake_chrome(st);
}

fn try_open_pending(st: &AppState) {
    if !st.gl_ready.get() && !st.is_audio_mode.get() {
        return;
    }
    if let Some((path, resume)) = st.pending_open.borrow_mut().take() {
        st.engine.load_file(&path, resume);
        st.gl_area.queue_render();
    }
}

fn return_to_welcome(st: &Rc<AppState>) {
    save_current_progress(st);
    if st.window.is_fullscreen() {
        st.window.unfullscreen();
    }
    st.engine.stop();
    st.in_player_view.set(false);
    st.stats_visible.set(false);
    st.stats_box.set_visible(false);
    st.stats_btn.remove_css_class("active-amber");
    st.whisper_label.set_visible(false);
    st.subtitle_label.set_visible(false);
    st.subtitle_label.set_text("");
    st.gl_area.set_cursor_from_name(None);
    st.window.set_title(Some("Saker"));
    rebuild_welcome(st);
    st.root_stack.set_visible_child_name("welcome");
}

fn save_current_progress(st: &Rc<AppState>) {
    let path = st.current_path.borrow().clone();
    if path.is_empty() || !st.in_player_view.get() {
        return;
    }
    let b = st.engine.poll_basic();
    if b.position > 1.0 || b.duration > 0.0 {
        upsert_history(&mut st.history.borrow_mut(), &path, b.position, b.duration);
    }
}

fn toggle_fullscreen(st: &Rc<AppState>) {
    if st.window.is_fullscreen() {
        st.window.unfullscreen();
        st.fs_btn.set_icon_name("view-fullscreen-symbolic");
    } else {
        st.window.fullscreen();
        st.fs_btn.set_icon_name("view-restore-symbolic");
    }
    wake_chrome(st);
}

fn toggle_stats(st: &Rc<AppState>) {
    let next = !st.stats_visible.get();
    st.stats_visible.set(next);
    st.stats_box.set_visible(next);
    if next {
        st.stats_btn.add_css_class("active-amber");
    } else {
        st.stats_btn.remove_css_class("active-amber");
    }
}

fn show_whisper(st: &Rc<AppState>, text: &str) {
    if let Some(id) = st.whisper_timer.borrow_mut().take() {
        id.remove();
    }
    st.whisper_label.set_text(text);
    st.whisper_label.set_visible(true);
    let st2 = Rc::clone(st);
    let id = glib::timeout_add_local_once(Duration::from_millis(2600), move || {
        st2.whisper_label.set_visible(false);
        *st2.whisper_timer.borrow_mut() = None;
    });
    *st.whisper_timer.borrow_mut() = Some(id);
}

fn wake_chrome(st: &Rc<AppState>) {
    if let Some(id) = st.hide_timer.borrow_mut().take() {
        id.remove();
    }
    st.chrome_visible.set(true);
    st.cinema_header.remove_css_class("hidden-chrome");
    st.cinema_osc.remove_css_class("hidden-chrome");
    st.cinema_header.set_can_target(true);
    st.cinema_osc.set_can_target(true);
    st.gl_area.set_cursor_from_name(None);

    if st.is_audio_mode.get() {
        return;
    }
    let st2 = Rc::clone(st);
    let id = glib::timeout_add_local_once(Duration::from_millis(2500), move || {
        *st2.hide_timer.borrow_mut() = None;
        if !st2.in_player_view.get() || st2.is_audio_mode.get() {
            return;
        }
        let b = st2.engine.poll_basic();
        let any_pop = st2.speed_btn.is_active()
            || st2.audio_btn.is_active()
            || st2.sub_btn.is_active();
        if !b.paused && !any_pop && !st2.is_seeking_slider.get() {
            st2.chrome_visible.set(false);
            st2.cinema_header.add_css_class("hidden-chrome");
            st2.cinema_osc.add_css_class("hidden-chrome");
            st2.cinema_header.set_can_target(false);
            st2.cinema_osc.set_can_target(false);
            st2.gl_area.set_cursor_from_name(Some("none"));
        }
    });
    *st.hide_timer.borrow_mut() = Some(id);
}

fn rebuild_welcome(st: &Rc<AppState>) {
    while let Some(child) = st.welcome_content.first_child() {
        st.welcome_content.remove(&child);
    }

    let hist = st.history.borrow().clone();
    if let Some(hero) = hist.first() {
        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        card.add_css_class("continue-card");

        let kicker = gtk4::Label::new(Some("继续播放"));
        kicker.add_css_class("welcome-kicker");
        kicker.set_halign(gtk4::Align::Start);

        let title = gtk4::Label::new(Some(&hero.title));
        title.add_css_class("welcome-title");
        title.set_halign(gtk4::Align::Start);
        title.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let rem = (hero.duration_secs - hero.position_secs).max(0.0);
        let meta = gtk4::Label::new(Some(&format!(
            "{}  ·  剩余 {}",
            format_time(hero.position_secs),
            format_time(rem)
        )));
        meta.add_css_class("welcome-meta");
        meta.set_halign(gtk4::Align::Start);

        let bar = gtk4::ProgressBar::new();
        bar.add_css_class("amber-progress");
        let frac = if hero.duration_secs > 1.0 {
            (hero.position_secs / hero.duration_secs).clamp(0.0, 1.0)
        } else {
            0.0
        };
        bar.set_fraction(frac);

        let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        actions.set_margin_top(6);

        let resume_btn = gtk4::Button::with_label("▶  继续播放");
        resume_btn.add_css_class("saker-cta");
        let hero_path = hero.path.clone();
        let st_r = Rc::clone(st);
        resume_btn.connect_clicked(move |_| open_media(&st_r, &hero_path, true));

        let open_btn = gtk4::Button::with_label("打开文件…");
        open_btn.add_css_class("saker-secondary-btn");
        let st_o = Rc::clone(st);
        open_btn.connect_clicked(move |_| show_open_file_dialog(&st_o));

        let url_btn = gtk4::Button::with_label("打开链接 / RTSP…");
        url_btn.add_css_class("saker-secondary-btn");
        let st_u = Rc::clone(st);
        url_btn.connect_clicked(move |_| show_open_url_dialog(&st_u));

        actions.append(&resume_btn);
        actions.append(&open_btn);
        actions.append(&url_btn);

        card.append(&kicker);
        card.append(&title);
        card.append(&meta);
        card.append(&bar);
        card.append(&actions);
        st.welcome_content.append(&card);

        if hist.len() > 1 {
            let rec_kicker = gtk4::Label::new(Some("最近播放"));
            rec_kicker.add_css_class("welcome-kicker");
            rec_kicker.set_halign(gtk4::Align::Start);
            rec_kicker.set_margin_top(8);
            st.welcome_content.append(&rec_kicker);

            let list = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            for item in hist.iter().skip(1).take(8) {
                let row_btn = gtk4::Button::new();
                row_btn.add_css_class("recent-row");
                row_btn.add_css_class("flat");
                let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                let ic = gtk4::Image::from_icon_name(if is_audio_path(&item.path) {
                    "audio-x-generic-symbolic"
                } else {
                    "video-x-generic-symbolic"
                });
                let nm = gtk4::Label::new(Some(&item.title));
                nm.set_hexpand(true);
                nm.set_halign(gtk4::Align::Start);
                nm.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                let tm = gtk4::Label::new(Some(&format_time(item.position_secs)));
                tm.add_css_class("welcome-meta");
                row_box.append(&ic);
                row_box.append(&nm);
                row_box.append(&tm);
                row_btn.set_child(Some(&row_box));
                let p = item.path.clone();
                let st_i = Rc::clone(st);
                row_btn.connect_clicked(move |_| open_media(&st_i, &p, true));
                list.append(&row_btn);
            }
            st.welcome_content.append(&list);
        }
    } else {
        let empty = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
        empty.set_halign(gtk4::Align::Center);
        empty.set_valign(gtk4::Align::Center);
        empty.set_margin_top(90);

        let title = gtk4::Label::new(Some("Saker"));
        title.add_css_class("welcome-title");
        let sub = gtk4::Label::new(Some("拖入本地视频、无损音乐，或打开 NAS / RTSP 流"));
        sub.add_css_class("welcome-meta");

        let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        actions.set_halign(gtk4::Align::Center);
        actions.set_margin_top(8);

        let open_btn = gtk4::Button::with_label("打开文件…");
        open_btn.add_css_class("saker-cta");
        let st_o = Rc::clone(st);
        open_btn.connect_clicked(move |_| show_open_file_dialog(&st_o));

        let url_btn = gtk4::Button::with_label("打开链接 / RTSP…");
        url_btn.add_css_class("saker-secondary-btn");
        let st_u = Rc::clone(st);
        url_btn.connect_clicked(move |_| show_open_url_dialog(&st_u));

        actions.append(&open_btn);
        actions.append(&url_btn);

        empty.append(&title);
        empty.append(&sub);
        empty.append(&actions);
        st.welcome_content.append(&empty);
    }
}

fn show_open_file_dialog(st: &Rc<AppState>) {
    let dialog = gtk4::FileDialog::builder()
        .title("选择视频或音乐文件")
        .modal(true)
        .build();
    let st2 = Rc::clone(st);
    dialog.open(Some(&st.window), gio::Cancellable::NONE, move |res| {
        if let Ok(file) = res {
            let path = file
                .path()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| file.uri().to_string());
            open_media(&st2, &path, true);
        }
    });
}

fn show_open_url_dialog(st: &Rc<AppState>) {
    let dialog = adw::AlertDialog::new(Some("打开网络流 / RTSP 链接"), None);
    let entry = gtk4::Entry::builder()
        .placeholder_text("rtsp://192.168.0.103:8554/... 或 http(s)://...")
        .activates_default(true)
        .build();
    dialog.set_extra_child(Some(&entry));
    dialog.add_response("cancel", "取消");
    dialog.add_response("open", "播放");
    dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("open"));
    dialog.set_close_response("cancel");

    let st2 = Rc::clone(st);
    dialog.connect_response(None, move |_, resp| {
        if resp == "open" {
            let url = entry.text().trim().to_string();
            if !url.is_empty() {
                open_media(&st2, &url, false);
            }
        }
    });
    dialog.present(Some(&st.window));
}

fn populate_audio_tracks(st: &Rc<AppState>, pop: &gtk4::Popover) {
    while let Some(c) = st.audio_popover_box.first_child() {
        st.audio_popover_box.remove(&c);
    }
    let (tracks, _) = st.engine.query_tracks();
    if tracks.is_empty() {
        st.audio_popover_box
            .append(&gtk4::Label::new(Some("无可选音轨")));
        return;
    }
    for tr in tracks {
        let lbl = if tr.selected {
            format!("●  {}", tr.label)
        } else {
            format!("    {}", tr.label)
        };
        let btn = gtk4::Button::with_label(&lbl);
        btn.add_css_class("flat");
        btn.set_halign(gtk4::Align::Fill);
        let st2 = Rc::clone(st);
        let p2 = pop.clone();
        btn.connect_clicked(move |_| {
            st2.engine.select_audio_track(tr.id);
            p2.popdown();
        });
        st.audio_popover_box.append(&btn);
    }
}

fn populate_sub_tracks(st: &Rc<AppState>, pop: &gtk4::Popover) {
    while let Some(c) = st.sub_popover_box.first_child() {
        st.sub_popover_box.remove(&c);
    }
    let (_, tracks) = st.engine.query_tracks();
    let off_btn = gtk4::Button::with_label("关闭字幕");
    off_btn.add_css_class("flat");
    {
        let st2 = Rc::clone(st);
        let p2 = pop.clone();
        off_btn.connect_clicked(move |_| {
            st2.engine.select_sub_track(0);
            p2.popdown();
        });
    }
    st.sub_popover_box.append(&off_btn);

    for tr in tracks {
        let lbl = if tr.selected {
            format!("●  {}", tr.label)
        } else {
            format!("    {}", tr.label)
        };
        let btn = gtk4::Button::with_label(&lbl);
        btn.add_css_class("flat");
        let st2 = Rc::clone(st);
        let p2 = pop.clone();
        btn.connect_clicked(move |_| {
            st2.engine.select_sub_track(tr.id);
            p2.popdown();
        });
        st.sub_popover_box.append(&btn);
    }

    let load_btn = gtk4::Button::with_label("+ 加载外挂字幕…");
    load_btn.add_css_class("flat");
    {
        let st2 = Rc::clone(st);
        let p2 = pop.clone();
        load_btn.connect_clicked(move |_| {
            p2.popdown();
            let dialog = gtk4::FileDialog::builder()
                .title("选择外挂字幕 (.srt / .ass / .vtt)")
                .modal(true)
                .build();
            let st3 = Rc::clone(&st2);
            dialog.open(Some(&st2.window), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res
                    && let Some(p) = file.path()
                {
                    st3.engine.add_subtitle(&p.to_string_lossy());
                }
            });
        });
    }
    st.sub_popover_box.append(&load_btn);
}

fn show_preferences(st: &Rc<AppState>) {
    let dialog = adw::PreferencesDialog::new();
    let page = adw::PreferencesPage::new();
    page.set_title("播放与解码");

    let video_group = adw::PreferencesGroup::builder()
        .title("视频与硬件解码")
        .build();

    let hwdec_row = adw::SwitchRow::builder()
        .title("启用 Jetson / GPU 硬件解码")
        .subtitle("优先使用 NVDEC / V4L2-M2M 硬解，不支持的格式自动回退 CPU 软解")
        .active(st.config.borrow().hwdec_enabled)
        .build();
    {
        let st2 = Rc::clone(st);
        hwdec_row.connect_active_notify(move |r| {
            let on = r.is_active();
            st2.config.borrow_mut().hwdec_enabled = on;
            st2.engine.set_hwdec(on);
            save_config(&st2.config.borrow());
            if st2.in_player_view.get() && !st2.is_audio_mode.get() {
                let path = st2.current_path.borrow().clone();
                if !path.is_empty() {
                    let pos = st2.engine.poll_basic().position;
                    st2.engine.load_file(&path, Some(pos));
                }
            }
        });
    }
    video_group.add(&hwdec_row);

    let resume_row = adw::SwitchRow::builder()
        .title("自动记忆续播进度")
        .active(st.config.borrow().auto_resume)
        .build();
    {
        let st2 = Rc::clone(st);
        resume_row.connect_active_notify(move |r| {
            st2.config.borrow_mut().auto_resume = r.is_active();
            save_config(&st2.config.borrow());
        });
    }
    video_group.add(&resume_row);

    let sub_group = adw::PreferencesGroup::builder().title("字幕").build();
    let lb_row = adw::SwitchRow::builder()
        .title("双行字幕自动黑边缩放")
        .subtitle("宽银幕影片自动将字幕缩放到下方黑边区域，避免遮挡画面")
        .active(st.config.borrow().auto_letterbox_sub)
        .build();
    {
        let st2 = Rc::clone(st);
        lb_row.connect_active_notify(move |r| {
            st2.config.borrow_mut().auto_letterbox_sub = r.is_active();
            save_config(&st2.config.borrow());
        });
    }
    sub_group.add(&lb_row);

    let scale_adj = gtk4::Adjustment::new(st.config.borrow().sub_scale, 0.5, 1.8, 0.05, 0.1, 0.0);
    let scale_row = adw::SpinRow::builder()
        .title("手动字幕缩放倍率")
        .adjustment(&scale_adj)
        .digits(2)
        .build();
    {
        let st2 = Rc::clone(st);
        scale_row.connect_value_notify(move |r| {
            let v = r.value();
            st2.config.borrow_mut().sub_scale = v;
            st2.engine.set_sub_scale(v);
            let attrs = gtk4::pango::AttrList::new();
            attrs.insert(gtk4::pango::AttrFloat::new_scale(v));
            st2.subtitle_label.set_attributes(Some(&attrs));
            save_config(&st2.config.borrow());
        });
    }
    sub_group.add(&scale_row);

    page.add(&video_group);
    page.add(&sub_group);
    dialog.add(&page);
    dialog.present(Some(&st.window));
}
