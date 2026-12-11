//! GPUI views for sorcar; the only library crate allowed to depend on gpui.

pub mod model;
pub mod views;

use gpui::{Context, IntoElement, Render, SharedString, Window, div, prelude::*, rgb};

/// Title of the main application window.
pub const WINDOW_TITLE: &str = "sorcar";

/// Root view of the main sorcar window.
#[derive(Debug, Default)]
pub struct SorcarWindow;

impl SorcarWindow {
    /// The title the window is opened with.
    pub fn title() -> SharedString {
        SharedString::new_static(WINDOW_TITLE)
    }
}

impl Render for SorcarWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .justify_center()
            .items_center()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xffffff))
            .child(WINDOW_TITLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_001_app_window_type_exists_with_sorcar_title() {
        let window = SorcarWindow;
        assert!(std::any::type_name_of_val(&window).ends_with("SorcarWindow"));
        assert_eq!(SorcarWindow::title().as_ref(), "sorcar");
    }
}
