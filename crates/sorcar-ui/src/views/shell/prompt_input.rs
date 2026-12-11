//! Reusable inline text input for sidebar prompts (add project, new workspace, rename, new file).
use std::ops::Range;

use gpui::{
    App, Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Pixels, Point, Render, UTF16Selection, Window, div, prelude::*, px,
    rgb,
};

/// Events emitted by [`InlineTextInput`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PromptInputEvent {
    /// Enter pressed with the current value.
    Submit(String),
    /// Escape pressed to dismiss.
    Dismiss,
}

/// Simple focusable single-line text input backed by [`EntityInputHandler`].
pub(crate) struct InlineTextInput {
    text: String,
    placeholder: String,
    focus_handle: FocusHandle,
}

impl EventEmitter<PromptInputEvent> for InlineTextInput {}

impl InlineTextInput {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            placeholder: String::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    pub(crate) fn reset(
        &mut self,
        initial: impl Into<String>,
        placeholder: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.text = initial.into();
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.to_ascii_lowercase().as_str() {
            "enter" | "return" => {
                cx.emit(PromptInputEvent::Submit(self.text.clone()));
                cx.stop_propagation();
            }
            "escape" => {
                cx.emit(PromptInputEvent::Dismiss);
                cx.stop_propagation();
            }
            "backspace" => {
                self.text.pop();
                cx.notify();
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl Focusable for InlineTextInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for InlineTextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let start = range.start.min(self.text.len());
        let end = range.end.min(self.text.len());
        actual.replace(start..end);
        Some(self.text[start..end].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.text.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn set_selected_text_range(
        &mut self,
        _range: Range<usize>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    fn bounds_for_range(
        &mut self,
        _range: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cleaned = text.replace(['\r', '\n'], "");
        let range = range.unwrap_or(self.text.len()..self.text.len());
        let start = range.start.min(self.text.len());
        let end = range.end.min(self.text.len());
        self.text.replace_range(start..end, &cleaned);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _new_selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range, text, window, cx);
    }
}

impl Render for InlineTextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let display = if self.text.is_empty() {
            self.placeholder.clone()
        } else {
            self.text.clone()
        };
        let focus = self.focus_handle.clone();
        let entity = cx.entity();
        div()
            .id("sidebar-inline-input")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .px_2()
            .py_1()
            .bg(rgb(0x1e1e1e))
            .border_1()
            .border_color(rgb(0x4daafc))
            .child(display)
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                    },
                )
                .h(px(1.0)),
            )
    }
}
