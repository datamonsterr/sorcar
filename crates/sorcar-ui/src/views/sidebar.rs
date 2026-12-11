//! Sidebar shell elements.
use gpui::{AnyElement, div, prelude::*, rgb};
/// Renders the workspace sidebar placeholder.
pub fn left_sidebar() -> AnyElement {
    div()
        .w(px(220.0))
        .flex()
        .flex_col()
        .p_3()
        .bg(rgb(0x252526))
        .child("WORKSPACES")
        .child(div().py_2().child("+ Add Project"))
        .into_any_element()
}
/// Renders the right sidebar placeholder.
pub fn right_sidebar() -> AnyElement {
    div()
        .w(px(240.0))
        .flex()
        .flex_col()
        .p_3()
        .bg(rgb(0x252526))
        .child("EXPLORER")
        .child("SOURCE CONTROL")
        .into_any_element()
}
use gpui::px;
