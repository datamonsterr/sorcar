//! Runs the standalone Sorcar UI Kit Gallery.

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use sorcar_ui_kit::{UiKitAssets, gallery::ComponentGallery, register_fonts, theme::ThemeMode};

fn main() {
    let app = gpui_platform::application().with_assets(UiKitAssets);
    app.run(|cx: &mut App| {
        if let Err(error) = register_fonts(cx) {
            eprintln!("could not register Geist fonts: {error}");
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1120.), px(820.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Sorcar UI Kit Gallery".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| ComponentGallery::new(ThemeMode::Dark)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
