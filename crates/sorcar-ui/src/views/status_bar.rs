//! Bottom status bar.
use gpui::{AnyElement, div, prelude::*, px, rgb};

/// Renders a status bar with current workspace and branch.
pub fn status_bar(workspace: &str, branch: &str) -> AnyElement {
    div()
        .id("status-bar")
        .debug_selector(|| "status-bar".to_owned())
        .h(px(24.0))
        .px_3()
        .flex()
        .items_center()
        .justify_between()
        .bg(rgb(0x007acc))
        .text_color(rgb(0xffffff))
        .child(workspace.to_owned())
        .child(branch.to_owned())
        .into_any_element()
}
