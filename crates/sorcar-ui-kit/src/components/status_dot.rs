use gpui::{Div, Role, SharedString, Stateful, prelude::*, px, rgb};

use super::identified;
use crate::theme::Palette;

/// State represented by a status indicator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusTone {
    /// Inactive or waiting.
    Idle,
    /// Active work.
    Working,
    /// Successful outcome.
    Success,
    /// Attention needed.
    Warning,
    /// Failed outcome.
    Error,
    /// Unread changes.
    Unread,
}

/// An eight-pixel semantic status indicator.
pub struct StatusDot;

impl StatusDot {
    /// Renders a small status circle with a contrasting edge.
    pub fn render(
        id: impl Into<SharedString>,
        tone: StatusTone,
        palette: &Palette,
    ) -> Stateful<Div> {
        let (color, label) = match tone {
            StatusTone::Idle => (palette.muted_text, "Idle"),
            StatusTone::Working => (palette.working(), "Working"),
            StatusTone::Success => (palette.success, "Success"),
            StatusTone::Warning => (palette.warning, "Warning"),
            StatusTone::Error => (palette.destructive, "Error"),
            StatusTone::Unread => (palette.accent, "Unread"),
        };
        identified(id)
            .role(Role::Image)
            .aria_label(label)
            .size(px(8.))
            .flex_none()
            .rounded_full()
            .border_1()
            .border_color(rgb(palette.panel))
            .bg(rgb(color))
    }
}
