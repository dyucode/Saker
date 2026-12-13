#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod artwork;
mod audio_dsp;
mod cue_sheet;
#[cfg(target_os = "windows")]
mod d3d11_optical;
mod display_ctrl;
mod glsl_shaders;
mod hw_thumbnailer;
mod icons;
mod keyframe_index;
mod lyrics;
mod media_server;
mod mmap_io;
mod mpv_ffi;
mod music_library;
mod online_subtitles;
mod platform;
mod player;
mod ring_buffer;
mod rust_audio;
mod rust_demux;
mod rust_dsd;
mod rust_hdr_meta;
mod rust_pgs;
mod rust_subtitle;
mod rust_video;
mod single_instance;
mod storage;
mod thumbnailer;
mod ui;
mod updater;
mod video_host;

use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, px, size,
};
use mimalloc::MiMalloc;
use ui::PlayerView;

#[global_allocator]
static GLOBAL_ALLOC: MiMalloc = MiMalloc;

fn boot_mark(t0: std::time::Instant, label: &str) {
    if let Some(path) = std::env::var_os("SAKER_BOOT_LOG")
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        use std::io::Write;
        let _ = writeln!(f, "{label}: {:.1}ms", t0.elapsed().as_secs_f64() * 1000.0);
    }
}

fn main() {
    let boot_t0 = std::time::Instant::now();
    boot_mark(boot_t0, "main_enter");
    let initial_file = std::env::args().nth(1);

    let isolated_instance = std::env::var_os("SAKER_NO_SINGLE_INSTANCE").is_some();

    // Single-instance reuse: if Saker is already running, hand off the file path and exit in <5ms
    if !isolated_instance
        && single_instance::try_forward_to_running_instance(initial_file.as_deref())
    {
        return;
    }

    // Overlap config.json + history.json parsing with GPUI D3D11/Metal initialization (0ms UI stall).
    storage::spawn_preload_startup_state();

    // Adaptive initial window geometry: compact IINA-minimal Welcome (700x490),
    // immersive Music (900x560), or full Cinema Video (1180x680) with zero resize flash!
    let (win_w, win_h) = match initial_file.as_deref() {
        None => (700.0_f32, 490.0_f32),
        Some(p) if storage::is_audio_path(p) => (900.0_f32, 560.0_f32),
        Some(_) => (1180.0_f32, 680.0_f32),
    };
    // Instant native Darkroom Obsidian pre-window (~25ms visual launch while GPUI warms D3D11/DirectWrite)
    let boot_shell = video_host::InstantBootShell::spawn(win_w, win_h);
    boot_mark(boot_t0, "pre_app_new");

    // Saker 1.1a Phase 1 + Phase 2: Pure-Rust local audio (`symphonia` + WASAPI), Pure-Rust local
    // MP4/MOV/MKV/WebM video (`saker-demux` + `saker-hwdec` D3D11 Flip), AND bare Welcome Screen
    // launches NEVER load `libmpv-2.dll` (`0 MB` DLL overhead!).
    // Run the container routing probe + silicon/`libmpv` pre-warm ONCE on a background thread so
    // NAS SMB header reads NEVER block GPUI `Application::new()` window creation on the main thread!
    if let Some(prewarm_path) = initial_file
        .as_deref()
        .filter(|p| !rust_audio::RustAudioEngine::supports_path(p))
        .map(ToString::to_string)
    {
        let _ = std::thread::Builder::new()
            .name("saker-cold-prewarm".into())
            .spawn(move || {
                if rust_video::RustVideoEngine::can_play_pure_rust_now(&prewarm_path) {
                    rust_video::spawn_warm_d3d11_video_silicon();
                } else {
                    mpv_ffi::spawn_parallel_cold_start(Some(&prewarm_path));
                }
            });
    }

    let (ipc_tx, ipc_rx) = async_channel::bounded::<String>(8);

    Application::new()
        .with_assets(icons::SakerAssets)
        .run(move |cx: &mut App| {
            boot_mark(boot_t0, "app_run_enter");
            // Guarantee clean process exit whenever the last window closes (no zombie background process!)
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(win_w), px(win_h)), cx);
            let file_for_window = initial_file.clone();
            let rx_for_window = ipc_rx.clone();

            let _ = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(460.0), px(270.0))),
                    window_background: WindowBackgroundAppearance::Opaque,
                    titlebar: Some(TitlebarOptions {
                        title: Some("Saker".into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    boot_mark(boot_t0, "open_window_cb_enter");
                    window.set_window_title("Saker");
                    let v =
                        cx.new(|cx| PlayerView::new(file_for_window, rx_for_window, window, cx));
                    boot_mark(boot_t0, "player_view_new_done");
                    v
                },
            );
            boot_mark(boot_t0, "open_window_returned");
            cx.activate(true);
            boot_shell.dismiss();
            if !isolated_instance {
                single_instance::spawn_listener(ipc_tx);
            }
        });
}
