//! GPUI views for sorcar; the only library crate allowed to depend on gpui.
pub mod model;
pub mod views;

use gpui::SharedString;
/// Title of the main application window.
pub const WINDOW_TITLE: &str = "sorcar";
/// Backwards-compatible name for the shell root.
pub type SorcarWindow = views::shell::Shell;
impl views::shell::Shell {
    /// The title used for the main application window.
    pub fn title() -> SharedString {
        SharedString::new_static(WINDOW_TITLE)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boot_001_app_window_type_exists_with_sorcar_title() {
        assert_eq!(SorcarWindow::title().as_ref(), "sorcar");
    }
}
