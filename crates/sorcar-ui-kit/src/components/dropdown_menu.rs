use gpui::{Div, FontWeight, Hsla, Role, SharedString, Stateful, div, prelude::*, px, rgb};

use super::{Divider, Popover, identified};
use crate::{Icon, IconSize, theme::Palette};

/// A floating menu assembled from individual action rows.
pub struct DropdownMenu;

impl DropdownMenu {
    /// Renders a menu container ready for item and separator children.
    pub fn render(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        Popover::surface(id, palette)
            .role(Role::Menu)
            .min_w(px(154.))
            .p_1()
    }

    /// Renders an action with an optional icon and right-aligned shortcut hint.
    pub fn item(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        icon: Option<Icon>,
        shortcut: Option<SharedString>,
        destructive: bool,
        disabled: bool,
        palette: &Palette,
    ) -> Stateful<Div> {
        let foreground = match (disabled, destructive) {
            (true, _) => palette.muted_text,
            (_, true) => palette.destructive,
            _ => palette.text,
        };
        let row = identified(id)
            .role(Role::MenuItem)
            .flex()
            .items_center()
            .gap_2()
            .min_h(px(26.))
            .rounded(px(5.))
            .border_1()
            .border_color(Hsla::transparent_black())
            .px_2()
            .py_0p5()
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .font_family(palette.font_ui())
            .text_color(rgb(foreground))
            .when_some(icon, |row, icon| {
                row.child(icon.render(IconSize::Sm, rgb(foreground).into()))
            })
            .child(div().flex_1().whitespace_nowrap().child(label.into()))
            .when_some(shortcut, |row, key| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(rgb(palette.muted_text))
                        .child(key),
                )
            });
        if disabled {
            row.cursor_default()
                .capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
        } else {
            row.focusable()
                .tab_stop(true)
                .cursor_pointer()
                .hover(|s| {
                    s.bg(rgb(if destructive {
                        palette.destructive_surface
                    } else {
                        palette.hover
                    }))
                })
                .active(|s| s.bg(rgb(palette.active)))
                .focus(|s| s.border_color(palette.focus_ring()))
        }
    }

    /// Renders a hairline between menu groups.
    pub fn separator(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        Divider::horizontal(id, palette).my_1()
    }
}
