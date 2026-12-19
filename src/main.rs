mod audio;
mod level;
mod midi;
mod projects;
mod settings;
mod theme;
mod ui;
mod updater;

use crate::ui::app::AppView;
use gpui::*;

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.set_app_identity(crate::ui::APP_IDENTIFIER, crate::ui::APP_DISPLAY_NAME);
        let bounds = Bounds::centered(None, size(px(1440.0), px(860.0)), cx);
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(1080.0), px(680.0))),
            window_decorations: Some(WindowDecorations::Client),
            titlebar: Some(TitlebarOptions {
                title: Some("SMT Level Editor".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(12.0), px(10.0))),
            }),
            ..Default::default()
        };
        crate::ui::apply_window_identity(&mut options);

        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| AppView::new(window, cx));
            let handle = view.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
            view
        })
        .detach();
        cx.activate(true);
    });
}
