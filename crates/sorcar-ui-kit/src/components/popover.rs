use gpui::{
    Deferred, Div, IntoElement, SharedString, Stateful, anchored, deferred, prelude::*, px, rgb,
};

use super::identified;
use crate::theme::Palette;

/// A floating surface for contextual controls and content.
pub struct Popover;

impl Popover {
    /// Renders the floating surface to which the caller adds content.
    pub fn render(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        Self::surface(id, palette).p_2()
    }

    /// Places a popover at the layout position of its anchor, above clipped content.
    ///
    /// For a trigger-aligned popup, put this element in an absolute slot under the trigger.
    pub fn anchored(
        id: impl Into<SharedString>,
        palette: &Palette,
        content: impl IntoElement,
    ) -> Deferred {
        Self::defer(Self::render(id, palette).child(content))
    }

    pub(crate) fn defer(surface: impl IntoElement) -> Deferred {
        deferred(anchored().snap_to_window().child(surface)).with_priority(1)
    }

    pub(super) fn surface(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        identified(id)
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(palette.border_floating))
            .bg(rgb(palette.popover))
            .shadow(palette.shadow_floating())
            .font_family(palette.font_ui())
            .text_color(rgb(palette.text))
            .block_mouse_except_scroll()
    }
}
