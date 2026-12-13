use gpui::{Div, FontWeight, Hsla, Role, SharedString, Stateful, prelude::*, px, rgb};

use super::identified;
use crate::{ComponentSize, Icon, theme::Palette};

/// Visual treatment for a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonStyle {
    /// Neutral action with a subtle border.
    Secondary,
    /// Action highlighted with the app accent.
    Accent,
    /// Main action in the local context.
    Primary,
    /// Borderless action for quiet surfaces.
    Ghost,
    /// Outlined action on the canvas surface.
    Outline,
    /// Action that removes or discards content.
    Destructive,
    /// Unavailable action.
    Disabled,
}

/// A focusable action with GPUI's mouse and keyboard activation.
pub struct Button;

impl Button {
    /// Renders a standard-size button whose id is also its debug selector.
    pub fn render(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        style: ButtonStyle,
        palette: &Palette,
    ) -> Stateful<Div> {
        Self::sized(id, label, style, ComponentSize::Sm, palette)
    }

    /// Renders a text button at the requested size.
    pub fn sized(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        style: ButtonStyle,
        size: ComponentSize,
        palette: &Palette,
    ) -> Stateful<Div> {
        Self::base(id, style, size, palette)
            .px(size.padding_x())
            .child(label.into())
    }

    /// Renders a button with a leading icon and a visible label.
    pub fn with_icon(
        id: impl Into<SharedString>,
        icon: Icon,
        label: impl Into<SharedString>,
        style: ButtonStyle,
        size: ComponentSize,
        palette: &Palette,
    ) -> Stateful<Div> {
        Self::base(id, style, size, palette)
            .px(size.padding_x())
            .child(icon.render(size.icon_size(), rgb(style.foreground(palette)).into()))
            .child(label.into())
    }

    pub(super) fn base(
        id: impl Into<SharedString>,
        style: ButtonStyle,
        size: ComponentSize,
        palette: &Palette,
    ) -> Stateful<Div> {
        let (fill, border, hover, active) = match style {
            ButtonStyle::Secondary => (
                Some(palette.elevated),
                Some(palette.border),
                rgb(palette.hover).into(),
                rgb(palette.active).into(),
            ),
            ButtonStyle::Accent => (
                Some(palette.accent),
                None,
                rgb(palette.accent_hover).into(),
                palette.pressed(palette.accent_hover),
            ),
            ButtonStyle::Primary => (
                Some(palette.primary),
                None,
                rgb(palette.primary_hover).into(),
                palette.pressed(palette.primary_hover),
            ),
            ButtonStyle::Ghost => (
                None,
                None,
                rgb(palette.hover).into(),
                rgb(palette.active).into(),
            ),
            ButtonStyle::Outline => (
                Some(palette.bg),
                Some(palette.border),
                rgb(palette.hover).into(),
                rgb(palette.active).into(),
            ),
            ButtonStyle::Destructive => (
                Some(palette.destructive),
                None,
                palette.destructive_hover(),
                palette.pressed(palette.destructive),
            ),
            ButtonStyle::Disabled => (
                Some(palette.panel),
                Some(palette.border),
                Hsla::transparent_black(),
                Hsla::transparent_black(),
            ),
        };
        let element = identified(id)
            .role(Role::Button)
            .h(size.height())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap_1p5()
            .rounded(px(6.))
            .border_1()
            .border_color(border.map_or_else(Hsla::transparent_black, |color| rgb(color).into()))
            .text_size(size.text_size())
            .line_height(size.line_height())
            .text_color(rgb(style.foreground(palette)))
            .font_family(palette.font_ui())
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .when_some(fill, |element, fill| element.bg(rgb(fill)));
        if style == ButtonStyle::Disabled {
            element
                .cursor_default()
                .capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
        } else {
            element
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .hover(|s| s.bg(hover))
                .active(|s| s.bg(active))
                .focus(|s| s.border_color(palette.focus_ring()))
        }
    }
}

impl ButtonStyle {
    fn foreground(self, palette: &Palette) -> u32 {
        match self {
            Self::Accent => palette.on_accent(),
            Self::Primary => palette.on_primary,
            Self::Destructive => palette.on_destructive,
            Self::Disabled => palette.muted_text,
            Self::Secondary | Self::Ghost | Self::Outline => palette.text,
        }
    }

    pub(super) fn icon_color(self, palette: &Palette) -> Hsla {
        rgb(self.foreground(palette)).into()
    }
}
