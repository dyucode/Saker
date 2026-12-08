#![windows_subsystem = "windows"]

mod mpv_ffi;
mod player;
mod ui;
mod video_host;

use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, px, size,
};
use ui::PlayerView;

fn main() {
    let initial_file = std::env::args().nth(1);

    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1180.0), px(680.0)), cx);
        let file_for_window = initial_file.clone();

        let _ = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_background: WindowBackgroundAppearance::Transparent,
                titlebar: Some(TitlebarOptions {
                    title: Some("VeloMPV".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("VeloMPV");
                cx.new(|cx| PlayerView::new(file_for_window, window, cx))
            },
        );
        cx.activate(true);
    });
}
