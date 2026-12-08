#![windows_subsystem = "windows"]

mod icons;
mod mpv_ffi;
mod player;
mod single_instance;
mod storage;
mod ui;
mod video_host;

use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, px, size,
};
use ui::PlayerView;

fn main() {
    let initial_file = std::env::args().nth(1);

    // Single-instance reuse: if Saker is already running, hand off the file path and exit in <5ms
    if single_instance::try_forward_to_running_instance(initial_file.as_deref()) {
        return;
    }

    let (ipc_tx, ipc_rx) = async_channel::bounded::<String>(8);
    single_instance::spawn_listener(ipc_tx);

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

            let bounds = Bounds::centered(None, size(px(1200.0), px(700.0)), cx);
            let file_for_window = initial_file.clone();
            let rx_for_window = ipc_rx.clone();

            let _ = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_background: WindowBackgroundAppearance::Transparent,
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
