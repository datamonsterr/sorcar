//! GPUI application views for sorcar.

/// Compatibility exports for view models and theme settings.
pub mod model {
    pub use sorcar_ui_model::model::*;

    /// Shell models and the theme API used by the desktop.
    pub mod shell {
        pub use sorcar_ui_model::model::shell::*;

        /// Compatibility exports for theme tokens and color validation.
        pub mod theme {
            pub use sorcar_ui_kit::theme::*;
            pub use sorcar_ui_model::model::shell::theme::*;
        }
    }
}
#[cfg(all(test, unix))]
mod chat_runtime_tests;
#[cfg(test)]
mod runtime_tests;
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
