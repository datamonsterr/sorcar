use gpui::{Div, FontWeight, SharedString, Stateful, div, prelude::*, px, rgb};

use super::identified;
use crate::theme::Palette;

/// A raised surface for related controls or content.
pub struct Card;

impl Card {
    /// Renders a padded card with standard spacing.
    pub fn render(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        Self::surface(id, palette).p_4().gap_3()
    }

    /// Renders a card with compact padding and gaps.
    pub fn compact(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        Self::surface(id, palette).p_2().gap_2()
    }

    /// Renders a title and description for a card.
    pub fn header(
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        palette: &Palette,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text))
                    .child(title.into()),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(palette.muted_text))
                    .child(description.into()),
            )
    }

    fn surface(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        identified(id)
            .flex()
            .flex_col()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.panel))
            .text_color(rgb(palette.text))
            .font_family(palette.font_ui())
            .shadow(palette.shadow_sm())
    }
}
