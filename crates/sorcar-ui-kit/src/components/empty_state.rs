use gpui::{Div, FontWeight, SharedString, Stateful, div, prelude::*, px, rgb};

use super::identified;
use crate::{Icon, IconSize, theme::Palette};

/// An icon, title, and description for an empty region.
pub struct EmptyState;

impl EmptyState {
    /// Renders centered empty-state content. Append optional actions as children.
    pub fn render(
        id: impl Into<SharedString>,
        icon: Icon,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        palette: &Palette,
    ) -> Stateful<Div> {
        identified(id)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .p_5()
            .text_center()
            .font_family(palette.font_ui())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(36.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(palette.border))
                    .bg(rgb(palette.elevated))
                    .child(icon.render(IconSize::Lg, rgb(palette.muted_text).into())),
            )
            .child(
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
                    ),
            )
    }
}
