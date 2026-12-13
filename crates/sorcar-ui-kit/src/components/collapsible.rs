use gpui::{Div, FontWeight, Hsla, Role, SharedString, Stateful, div, prelude::*, px, rgb};

use super::identified;
use crate::{Icon, IconSize, theme::Palette};

/// A disclosure surface for tool calls, reasoning, and other expandable details.
pub struct Collapsible;

impl Collapsible {
    /// Renders a disclosure with a default header. Wire the root to toggle it.
    pub fn render(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        expanded: bool,
        palette: &Palette,
    ) -> Stateful<Div> {
        Self::surface(id, palette)
            .role(Role::Button)
            .aria_expanded(expanded)
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .focus(|s| s.border_color(palette.focus_ring()))
            .hover(|s| s.bg(rgb(palette.hover)))
            .active(|s| s.bg(rgb(palette.active)))
            .child(Self::label(title.into(), None, None, expanded, palette))
    }

    /// Renders a clickable disclosure header with optional icon and metadata.
    pub fn header(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        icon: Option<Icon>,
        meta: Option<SharedString>,
        expanded: bool,
        palette: &Palette,
    ) -> Stateful<Div> {
        identified(id)
            .role(Role::Button)
            .aria_expanded(expanded)
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .rounded(px(6.))
            .border_1()
            .border_color(Hsla::transparent_black())
            .focus(|s| s.border_color(palette.focus_ring()))
            .hover(|s| s.bg(rgb(palette.hover)))
            .active(|s| s.bg(rgb(palette.active)))
            .child(Self::label(title.into(), icon, meta, expanded, palette))
    }

    /// Renders the padded content region beneath a disclosure header.
    pub fn body(palette: &Palette) -> Div {
        div()
            .border_t_1()
            .border_color(rgb(palette.border))
            .px_3()
            .py_2()
            .text_color(rgb(palette.secondary_text))
            .text_size(px(12.))
    }

    pub(crate) fn surface(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        identified(id)
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.panel))
            .font_family(palette.font_ui())
            .text_color(rgb(palette.text))
    }

    fn label(
        title: SharedString,
        icon: Option<Icon>,
        meta: Option<SharedString>,
        expanded: bool,
        palette: &Palette,
    ) -> Div {
        let chevron = if expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        let muted = rgb(palette.muted_text);
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1p5()
            .text_size(px(12.))
            .child(chevron.render(IconSize::Sm, muted.into()))
            .when_some(icon, |row, icon| {
                row.child(icon.render(IconSize::Sm, muted.into()))
            })
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .when_some(meta, |row, meta| {
                row.child(div().flex_none().text_color(muted).child(meta))
            })
    }
}
