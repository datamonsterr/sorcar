//! Command palette overlay view.
use gpui::{AnyElement, div, prelude::*, rgb};
/// Renders a command palette surface for a query.
pub fn palette(query: &str, rows: &[String]) -> AnyElement {
    let mut box_view = div()
        .absolute()
        .top(px(80.0))
        .left(px(280.0))
        .w(px(600.0))
        .p_3()
        .bg(rgb(0x2d2d30))
        .text_color(rgb(0xffffff))
        .child(format!("> {query}"));
    for row in rows {
        box_view = box_view.child(div().py_1().child(row.clone()));
    }
    box_view.into_any_element()
}
use gpui::px;
