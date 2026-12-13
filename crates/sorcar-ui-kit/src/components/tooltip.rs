use gpui::{
    Context, Div, IntoElement, Render, Role, SharedString, Stateful, Window, div, prelude::*, px,
    rgb,
};

use super::identified;
use crate::theme::Palette;

/// A tooltip view for use with GPUI's tooltip builder.
pub struct Tooltip {
    id: SharedString,
    label: SharedString,
    shortcut: Option<SharedString>,
    palette: Palette,
}

impl Tooltip {
    /// Creates an owned tooltip view with an optional keyboard shortcut.
    pub fn new(
        label: impl Into<SharedString>,
        shortcut: Option<SharedString>,
        palette: Palette,
    ) -> Self {
        Self {
            id: "tooltip".into(),
            label: label.into(),
            shortcut,
            palette,
        }
    }

    pub(super) fn with_id(mut self, id: SharedString) -> Self {
        self.id = id;
        self
    }

    /// Renders the tooltip surface inline with the given debug selector.
    pub fn render(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        shortcut: Option<SharedString>,
        palette: &Palette,
    ) -> Stateful<Div> {
        identified(id)
            .role(Role::Tooltip)
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(6.))
            .px_2()
            .py_1()
            .text_xs()
            .font_family(palette.font_ui())
            .bg(rgb(palette.tooltip_bg))
            .text_color(rgb(palette.tooltip_fg))
            .shadow(palette.shadow_floating())
            .child(label.into())
            .when_some(shortcut, |element, key| {
                element.child(div().text_color(rgb(palette.tooltip_muted)).child(key))
            })
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Self::render(
            self.id.clone(),
            self.label.clone(),
            self.shortcut.clone(),
            &self.palette,
        )
    }
}
