use gpui::{AppContext, Div, SharedString, Stateful, prelude::*, px};

use super::{Button, ButtonStyle, Tooltip};
use crate::{ComponentSize, Icon, theme::Palette};

/// Visual treatment for an icon-only action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconButtonStyle {
    /// Borderless chrome action.
    Ghost,
    /// Neutral action with a subtle border.
    Secondary,
    /// Action highlighted with the app accent.
    Accent,
    /// Action that removes or discards content.
    Destructive,
    /// Unavailable action.
    Disabled,
}

/// A square chrome button with a tooltip and an accessible label.
pub struct IconButton;

impl IconButton {
    /// Renders a standard-size icon button with a tooltip.
    pub fn render(
        id: impl Into<SharedString>,
        icon: Icon,
        tooltip: impl Into<SharedString>,
        style: IconButtonStyle,
        palette: &Palette,
    ) -> Stateful<Div> {
        Self::sized(id, icon, tooltip, style, ComponentSize::Sm, palette)
    }

    /// Renders a square icon button at the requested size.
    pub fn sized(
        id: impl Into<SharedString>,
        icon: Icon,
        tooltip: impl Into<SharedString>,
        style: IconButtonStyle,
        size: ComponentSize,
        palette: &Palette,
    ) -> Stateful<Div> {
        Self::build(id.into(), icon, tooltip.into(), None, style, size, palette)
    }

    /// Renders an icon button whose tooltip also displays a keyboard shortcut.
    pub fn with_shortcut(
        id: impl Into<SharedString>,
        icon: Icon,
        tooltip: impl Into<SharedString>,
        shortcut: impl Into<SharedString>,
        style: IconButtonStyle,
        size: ComponentSize,
        palette: &Palette,
    ) -> Stateful<Div> {
        Self::build(
            id.into(),
            icon,
            tooltip.into(),
            Some(shortcut.into()),
            style,
            size,
            palette,
        )
    }

    fn build(
        id: SharedString,
        icon: Icon,
        label: SharedString,
        shortcut: Option<SharedString>,
        style: IconButtonStyle,
        size: ComponentSize,
        palette: &Palette,
    ) -> Stateful<Div> {
        let side = match size {
            ComponentSize::Xs => px(22.),
            ComponentSize::Sm => px(28.),
            ComponentSize::Md => px(32.),
        };
        let style = match style {
            IconButtonStyle::Ghost => ButtonStyle::Ghost,
            IconButtonStyle::Secondary => ButtonStyle::Secondary,
            IconButtonStyle::Accent => ButtonStyle::Accent,
            IconButtonStyle::Destructive => ButtonStyle::Destructive,
            IconButtonStyle::Disabled => ButtonStyle::Disabled,
        };
        let tooltip_palette = palette.clone();
        let tooltip_id = SharedString::from(format!("{id}-tooltip"));
        Button::base(id, style, size, palette)
            .size(side)
            .aria_label(label.clone())
            .when_some(shortcut.clone(), |element, key| {
                element.aria_keyshortcuts(key)
            })
            .child(icon.render(size.icon_size(), style.icon_color(palette)))
            .tooltip(move |_, cx| {
                cx.new(|_| {
                    Tooltip::new(label.clone(), shortcut.clone(), tooltip_palette.clone())
                        .with_id(tooltip_id.clone())
                })
                .into()
            })
    }
}
