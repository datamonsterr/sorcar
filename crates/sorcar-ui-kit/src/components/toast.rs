use gpui::{Div, Role, SharedString, Stateful, prelude::*, px, rgb};

use super::identified;
use crate::{Icon, IconSize, theme::Palette};

/// Semantic treatment for a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastTone {
    /// General information.
    Info,
    /// Completed action.
    Success,
    /// Action or condition that needs attention.
    Warning,
    /// Failed action.
    Error,
}

/// A shell notification with a leading semantic icon.
pub struct ToastView;

impl ToastView {
    /// Renders a warning or error notification.
    pub fn render(
        id: impl Into<SharedString>,
        message: impl Into<SharedString>,
        error: bool,
        palette: &Palette,
    ) -> Stateful<Div> {
        let tone = if error {
            ToastTone::Error
        } else {
            ToastTone::Warning
        };
        Self::tone(id, message, tone, palette)
    }

    /// Renders a lifted notification with a color and icon for its tone.
    pub fn tone(
        id: impl Into<SharedString>,
        message: impl Into<SharedString>,
        tone: ToastTone,
        palette: &Palette,
    ) -> Stateful<Div> {
        let (icon, color, fill, border) = match tone {
            ToastTone::Info => (
                Icon::AlertCircle,
                palette.info,
                palette.info_surface,
                palette.info_border,
            ),
            ToastTone::Success => (
                Icon::Check,
                palette.success,
                palette.success_surface,
                palette.success_border,
            ),
            ToastTone::Warning => (
                Icon::AlertTriangle,
                palette.warning_text(),
                palette.warning_surface,
                palette.warning_border,
            ),
            ToastTone::Error => (
                Icon::AlertCircle,
                palette.destructive,
                palette.destructive_surface,
                palette.destructive_border,
            ),
        };
        identified(id)
            .role(if tone == ToastTone::Error {
                Role::Alert
            } else {
                Role::Status
            })
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(border))
            .bg(rgb(fill))
            .text_color(rgb(palette.text))
            .font_family(palette.font_ui())
            .text_size(px(12.))
            .shadow(palette.shadow_sm())
            .child(icon.render(IconSize::Md, rgb(color).into()))
            .child(message.into())
    }
}
