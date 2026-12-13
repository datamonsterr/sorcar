use gpui::{Div, FontWeight, Hsla, Role, SharedString, Stateful, div, prelude::*, px, rgb};

use super::{IconButton, IconButtonStyle, StatusDot, StatusTone, identified};
use crate::{ComponentSize, Icon, IconSize, theme::Palette};

/// A tab strip with the shared panel and border styles.
pub struct TabStrip;

impl TabStrip {
    /// Renders a strip to which the caller adds tabs.
    pub fn render(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        identified(id)
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .font_family(palette.font_ui())
            .border_b_1()
            .bg(rgb(palette.panel))
            .border_color(rgb(palette.border))
    }
}

/// Visual treatment of a tab track and its items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabsStyle {
    /// Rounded track with raised active items.
    Segmented,
    /// Flat track with an underline on the active item.
    Underline,
}

/// A segmented or underlined tab track.
pub struct Tabs;

impl Tabs {
    /// Renders a tab track to which the caller adds tab items.
    pub fn render(
        id: impl Into<SharedString>,
        style: TabsStyle,
        palette: &Palette,
    ) -> Stateful<Div> {
        let track = identified(id)
            .role(Role::TabList)
            .flex()
            .items_center()
            .gap_0p5();
        match style {
            TabsStyle::Segmented => track.bg(rgb(palette.elevated)).p_0p5().rounded(px(8.)),
            TabsStyle::Underline => track.border_b_1().border_color(rgb(palette.border)),
        }
    }
}

/// A tab label with optional icon, dirty indicator, and room for trailing actions.
pub struct TabItem;

impl TabItem {
    /// Renders a tab item with a text label.
    pub fn render(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        active: bool,
        palette: &Palette,
    ) -> Stateful<Div> {
        Self::with_meta(id, title, None, active, false, palette)
    }

    /// Renders a segmented tab item with optional leading icon and dirty indicator.
    pub fn with_meta(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        icon: Option<Icon>,
        active: bool,
        dirty: bool,
        palette: &Palette,
    ) -> Stateful<Div> {
        Self::styled(
            id,
            title,
            icon,
            active,
            dirty,
            TabsStyle::Segmented,
            palette,
        )
    }

    /// Renders a tab item styled to match its track.
    pub fn styled(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        icon: Option<Icon>,
        active: bool,
        dirty: bool,
        style: TabsStyle,
        palette: &Palette,
    ) -> Stateful<Div> {
        let id = id.into();
        let foreground = if active {
            palette.text
        } else {
            palette.muted_text
        };
        let item = identified(id.clone())
            .role(Role::Tab)
            .aria_selected(active)
            .h(ComponentSize::Sm.height())
            .flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .rounded(px(6.))
            .border_1()
            .border_color(Hsla::transparent_black())
            .font_family(palette.font_ui())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(12.))
            .text_color(rgb(foreground))
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .hover(|s| s.bg(rgb(palette.hover)))
            .active(|s| s.bg(rgb(palette.active)))
            .focus(|s| s.border_color(palette.focus_ring()))
            .when_some(icon, |item, icon| {
                item.child(icon.render(IconSize::Sm, rgb(foreground).into()))
            })
            .child(div().truncate().child(title.into()))
            .when(dirty, |item| {
                item.child(
                    StatusDot::render(format!("{id}-dirty"), StatusTone::Unread, palette)
                        .aria_label("Unsaved changes"),
                )
            });
        match (style, active) {
            (TabsStyle::Segmented, true) => item
                .bg(rgb(palette.panel))
                .border_color(rgb(palette.border))
                .shadow(palette.shadow_sm()),
            (TabsStyle::Underline, true) => item.relative().rounded_none().child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(2.))
                    .bg(rgb(palette.accent)),
            ),
            _ => item,
        }
    }

    /// Renders a compact, tooltip-equipped control for closing a tab.
    pub fn close_button(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        IconButton::sized(
            id,
            Icon::Close,
            "Close tab",
            IconButtonStyle::Ghost,
            ComponentSize::Xs,
            palette,
        )
    }
}
