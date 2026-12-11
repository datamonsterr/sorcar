//! Bottom status bar.
use gpui::{AnyElement, div, prelude::*, rgb};
/// Renders a status bar with current workspace and branch.
pub fn status_bar(workspace: &str, branch: &str) -> AnyElement {
    div()
        .h(px(24.0))
        .px_3()
        .flex()
        .items_center()
        .justify_between()
        .bg(rgb(0x007acc))
        .child(workspace.to_owned())
        .child(branch.to_owned())
        .into_any_element()
}
use gpui::px;
