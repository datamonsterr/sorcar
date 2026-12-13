//! Bottom status bar.
use gpui::{AnyElement, div, prelude::*, px, rgb};

use sorcar_ui_kit::theme::{Appearance, Palette, ThemeMode, resolve};

/// Renders a status bar with current workspace and branch.
pub fn status_bar(workspace: &str, branch: &str) -> AnyElement {
    themed_status_bar(
        workspace,
        branch,
        &resolve(ThemeMode::Dark, Appearance::Dark),
    )
}

pub(super) fn themed_status_bar(workspace: &str, branch: &str, theme: &Palette) -> AnyElement {
    div()
        .id("status-bar")
        .debug_selector(|| "status-bar".to_owned())
        .h(px(24.0))
        .px_3()
        .flex()
        .items_center()
        .justify_between()
        .bg(rgb(theme.status_background()))
        .text_color(rgb(theme.status_text()))
        .child(workspace.to_owned())
        .child(branch.to_owned())
        .into_any_element()
}
