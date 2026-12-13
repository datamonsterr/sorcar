use gpui::{Div, FontWeight, Role, SharedString, Stateful, div, prelude::*, px, rgb};

use super::{DropdownMenu, identified};
use crate::{ComponentSize, Icon, IconSize, theme::Palette};

/// A trigger and option rows for a single-choice picker.
pub struct Select;

impl Select {
    /// Renders the trigger with the current choice and an open or closed chevron.
    pub fn render(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        open: bool,
        palette: &Palette,
    ) -> Stateful<Div> {
        let chevron = if open {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        };
        identified(id)
            .role(Role::ComboBox)
            .aria_expanded(open)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .min_w(px(126.))
            .h(ComponentSize::Sm.height())
            .px(ComponentSize::Sm.padding_x())
            .rounded(px(6.))
            .border_1()
            .bg(rgb(palette.input_bg))
            .border_color(rgb(palette.border))
            .font_family(palette.font_ui())
            .font_weight(FontWeight::MEDIUM)
            .text_size(ComponentSize::Sm.text_size())
            .text_color(rgb(palette.text))
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(palette.border_strong)))
            .active(|s| s.bg(rgb(palette.active)))
            .focus(|s| {
                s.border_color(palette.focus_ring())
                    .shadow(palette.focus_outline())
            })
            .child(div().truncate().child(label.into()))
            .child(chevron.render(IconSize::Sm, rgb(palette.muted_text).into()))
    }

    /// Renders a menu option with a trailing check icon when selected.
    pub fn option(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        selected: bool,
        palette: &Palette,
    ) -> Stateful<Div> {
        DropdownMenu::item(id, label, None, None, false, false, palette)
            .role(Role::ListBoxOption)
            .aria_selected(selected)
            .child(
                div()
                    .size(IconSize::Sm.px())
                    .flex_none()
                    .when(selected, |mark| {
                        mark.child(Icon::Check.render(IconSize::Sm, rgb(palette.accent).into()))
                    }),
            )
    }
}
