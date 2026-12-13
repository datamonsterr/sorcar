use gpui::{Div, Role, SharedString, Stateful, prelude::*, px, rgb};

use super::identified;
use crate::theme::Palette;

/// A bordered overlay or inline prompt surface.
pub struct Dialog;

impl Dialog {
    /// Renders a themed surface to which the caller adds content and positioning.
    pub fn render(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        identified(id)
            .role(Role::Dialog)
            .flex()
            .flex_col()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(palette.border_floating))
            .bg(rgb(palette.popover))
            .shadow(palette.shadow_dialog())
            .text_color(rgb(palette.text))
            .font_family(palette.font_ui())
    }
}
