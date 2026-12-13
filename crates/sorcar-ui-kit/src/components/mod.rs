use gpui::{Div, SharedString, Stateful, div, prelude::*, rgb};

use crate::theme::Palette;

mod text_input;
pub use text_input::{TextInput, TextInputEvent};

/// Visual treatment for a button.
#[derive(Clone, Copy)]
pub enum ButtonStyle {
    /// Neutral action.
    Secondary,
    /// Primary or selected action.
    Accent,
    /// Inactive action.
    Disabled,
}

/// A focusable action with GPUI's mouse and keyboard activation.
pub struct Button;

impl Button {
    /// Renders a button whose id is also its debug selector.
    pub fn render(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        style: ButtonStyle,
        palette: &Palette,
    ) -> Stateful<Div> {
        let label = label.into();
        let (background, text) = match style {
            ButtonStyle::Secondary => (palette.control(), palette.text),
            ButtonStyle::Accent => (palette.accent, palette.on_accent()),
            ButtonStyle::Disabled => (palette.panel, palette.muted_text),
        };
        let element = identified(id)
            .px_2()
            .py_1()
            .bg(rgb(background))
            .text_color(rgb(text))
            .child(label);
        if matches!(style, ButtonStyle::Disabled) {
            element
        } else {
            element.focusable().tab_stop(true).cursor_pointer()
        }
    }
}

/// A horizontal row for lists, with tokenized selection.
pub struct ListRow;

impl ListRow {
    /// Renders an identified row that can be populated and wired by the caller.
    pub fn render(id: impl Into<SharedString>, selected: bool, palette: &Palette) -> Stateful<Div> {
        let row = identified(id).flex().items_center().px_2().py_1();
        if selected {
            row.bg(rgb(palette.selection))
        } else {
            row
        }
    }
}

/// A tab strip with the shared panel and border styles.
pub struct TabStrip;

impl TabStrip {
    /// Renders a strip to which the caller adds tabs.
    pub fn render(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        identified(id)
            .flex()
            .items_center()
            .border_b_1()
            .bg(rgb(palette.panel))
            .border_color(rgb(palette.border))
    }
}

/// A bordered overlay or inline prompt surface.
pub struct Dialog;

impl Dialog {
    /// Renders a themed surface to which the caller adds content and positioning.
    pub fn render(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        identified(id)
            .flex()
            .flex_col()
            .border_1()
            .bg(rgb(palette.panel))
            .border_color(rgb(palette.border))
            .text_color(rgb(palette.text))
    }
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
        identified(id)
            .text_xs()
            .text_color(rgb(if warning {
                palette.modified
            } else {
                palette.muted_text
            }))
            .child(label.into())
    }
}

/// A shell notification.
pub struct ToastView;

impl ToastView {
    /// Renders a warning or error notification.
    pub fn render(
        id: impl Into<SharedString>,
        message: impl Into<SharedString>,
        error: bool,
        palette: &Palette,
    ) -> Stateful<Div> {
        let text = rgb(if error {
            palette.removed
        } else {
            palette.modified
        });
        identified(id)
            .px_3()
            .py_1()
            .bg(rgb(palette.panel))
            .border_b_1()
            .border_color(text)
            .text_color(text)
            .child(message.into())
    }
}

pub(super) fn identified(id: impl Into<SharedString>) -> Stateful<Div> {
    let id = id.into();
    div().id(id.clone()).debug_selector(move || id.to_string())
}
