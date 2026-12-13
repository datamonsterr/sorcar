use gpui::{Div, Hsla, SharedString, Stateful, prelude::*, px, rgb};

use super::identified;
use crate::theme::Palette;

/// A horizontal row for lists, with tokenized selection.
pub struct ListRow;

impl ListRow {
    /// Renders an identified row that can be populated and wired by the caller.
    pub fn render(id: impl Into<SharedString>, selected: bool, palette: &Palette) -> Stateful<Div> {
        identified(id)
            .flex()
            .items_center()
            .px_2()
            .py_1()
            .gap_2()
            .font_family(palette.font_ui())
            .rounded(px(6.))
            .border_1()
            .border_color(Hsla::transparent_black())
            .focusable()
            .focus(|s| s.border_color(palette.focus_ring()))
            .hover(|s| s.bg(rgb(palette.hover)))
            .active(|s| s.bg(rgb(palette.active)))
            .when(selected, |row| row.bg(rgb(palette.selection)))
    }
}
