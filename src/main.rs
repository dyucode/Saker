#![windows_subsystem = "windows"]

mod artwork;
mod hw_thumbnailer;
mod icons;
mod keyframe_index;
mod mpv_ffi;
mod player;
mod ring_buffer;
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
use ui::PlayerView;

fn main() {
    let initial_file = std::env::args().nth(1);

    let isolated_instance = std::env::var_os("SAKER_NO_SINGLE_INSTANCE").is_some();

    // Single-instance reuse: if Saker is already running, hand off the file path and exit in <5ms
    if !isolated_instance
        && single_instance::try_forward_to_running_instance(initial_file.as_deref())
    {
        return;
    }

    // Extreme-Performance Route A: Asynchronously DMA-prefetch `libmpv-2.dll` code pages into
    // Windows standby RAM via `PrefetchVirtualMemory` on an `EcoQoS` E-Core while GPUI paints Frame 0!
    mpv_ffi::spawn_async_dll_prefetch();

    let (ipc_tx, ipc_rx) = async_channel::bounded::<String>(8);
    if !isolated_instance {
        single_instance::spawn_listener(ipc_tx);
    }

    Application::new()
        .with_assets(icons::SakerAssets)
        .run(move |cx: &mut App| {
            // Guarantee clean process exit whenever the last window closes (no zombie background process!)
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            // Adaptive initial window geometry: compact IINA-minimal Welcome (700x490),
            // immersive Music (900x520), or full Cinema Video (1180x680) with zero resize flash!
            let (win_w, win_h) = match initial_file.as_deref() {
                None => (700.0, 490.0),
                Some(p) if storage::is_audio_path(p) => (900.0, 560.0),
                Some(_) => (1180.0, 680.0),
            };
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
                    window.set_window_title("Saker");
                    cx.new(|cx| PlayerView::new(file_for_window, rx_for_window, window, cx))
                },
            );
            cx.activate(true);
        });
}
