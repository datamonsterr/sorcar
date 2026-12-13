use gpui::{Div, FontWeight, SharedString, Stateful, prelude::*, px, rgb};

use super::identified;
use crate::theme::Palette;

/// Semantic treatment for a small metadata label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    /// Neutral metadata.
    Neutral,
    /// Accent label.
    Accent,
    /// Successful or healthy state.
    Success,
    /// State that needs attention.
    Warning,
    /// Failed or destructive state.
    Destructive,
    /// Unfilled label with an outline.
    Outline,
}

/// Secondary label for state or metadata.
pub struct Badge;

impl Badge {
    /// Renders a compact label, optionally using the warning tone.
    pub fn render(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        warning: bool,
        palette: &Palette,
    ) -> Stateful<Div> {
        let tone = if warning {
            BadgeTone::Warning
        } else {
            BadgeTone::Neutral
        };
        Self::tone(id, label, tone, palette)
    }

    /// Renders a small pill with a semantic fill, text color, and outline.
    pub fn tone(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        tone: BadgeTone,
        palette: &Palette,
    ) -> Stateful<Div> {
        let (fill, border, text) = match tone {
            BadgeTone::Neutral => (
                Some(palette.elevated),
                palette.border,
                palette.secondary_text,
            ),
            BadgeTone::Accent => (
                Some(palette.info_surface),
                palette.info_border,
                palette.accent,
            ),
            BadgeTone::Success => (
                Some(palette.success_surface),
                palette.success_border,
                palette.success,
            ),
            BadgeTone::Warning => (
                Some(palette.warning_surface),
                palette.warning_border,
                palette.warning_text(),
            ),
            BadgeTone::Destructive => (
                Some(palette.destructive_surface),
                palette.destructive_border,
                palette.destructive,
            ),
            BadgeTone::Outline => (None, palette.border_strong, palette.secondary_text),
        };
        identified(id)
            .flex()
            .flex_none()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(rgb(border))
            .px_2()
            .py(px(2.))
            .text_size(px(11.))
            .line_height(px(14.))
            .font_family(palette.font_ui())
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(text))
            .when_some(fill, |pill, fill| pill.bg(rgb(fill)))
            .child(label.into())
    }
}
