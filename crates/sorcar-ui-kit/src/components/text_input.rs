//! Shared single-line input for prompts, the palette, and message fields.

use std::ops::Range;

use gpui::{
    App, Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Pixels, Point, Render, SharedString, UTF16Selection, Window, canvas,
    div, prelude::*, rgb,
};

use super::identified;
use crate::{ComponentSize, Icon, theme::Palette};

/// An edit or command from a [`TextInput`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    /// The user changed the value, including through IME input.
    Changed(String),
    /// Enter pressed with the current value.
    Submit(String),
    /// Escape pressed to dismiss.
    Dismiss,
}

/// A focusable single-line input with UTF-16 selection and IME composition.
pub struct TextInput {
    text: String,
    placeholder: String,
    selection: Range<usize>,
    marked: Option<Range<usize>>,
    focus: FocusHandle,
    id: SharedString,
    prefix: SharedString,
    icon: Option<Icon>,
    size: ComponentSize,
    palette: Option<Palette>,
    multiline: bool,
    secret: bool,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl TextInput {
    /// Creates an empty input. Its id also supplies its debug selector.
    pub fn new(id: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            placeholder: String::new(),
            selection: 0..0,
            marked: None,
            focus: cx.focus_handle(),
            id: id.into(),
            prefix: "".into(),
            icon: None,
            size: ComponentSize::Sm,
            palette: None,
            multiline: false,
            secret: false,
        }
    }

    /// Masks the value, including selection, input method queries and event payloads.
    pub fn masked(mut self) -> Self {
        self.secret = true;
        self
    }
    fn visible(&self, s: &str) -> String {
        if self.secret {
            "•".repeat(s.encode_utf16().count())
        } else {
            s.to_owned()
        }
    }
    /// Sets a decorative prefix outside the editable value.
    pub fn with_prefix(mut self, prefix: impl Into<SharedString>) -> Self {
        self.prefix = prefix.into();
        self
    }

    /// Sets a leading icon outside the editable value.
    pub fn with_icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Sets the control size. Multiline inputs use it as their minimum height.
    pub fn with_size(mut self, size: ComponentSize) -> Self {
        self.size = size;
        self
    }

    /// Preserves newlines in pasted or programmatically supplied text.
    /// Shift-Enter inserts a newline while Enter still submits.
    pub fn with_multiline(mut self) -> Self {
        self.multiline = true;
        self
    }

    /// Updates the input's palette override.
    pub fn set_palette(&mut self, palette: Palette, cx: &mut Context<Self>) {
        self.palette = Some(palette);
        cx.notify();
    }

    /// Resets text, placeholder, and composition without emitting a user event.
    pub fn reset(
        &mut self,
        initial: impl Into<String>,
        placeholder: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        self.set_text(initial, cx);
    }

    /// Sets the value and moves the caret to the end without emitting a user event.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = self.clean(&text.into());
        self.selection = self.text.len()..self.text.len();
        self.marked = None;
        cx.notify();
    }

    /// Current value.
    pub fn text(&self) -> &str {
        &self.text
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        match stroke.key.as_str() {
            "enter" | "return" if self.multiline && stroke.modifiers.shift => {
                let changed = self.replace(self.selection.clone(), "\n");
                self.notify_edit(changed, window, cx);
            }
            "enter" | "return" => cx.emit(TextInputEvent::Submit(self.visible(&self.text))),
            "escape" => cx.emit(TextInputEvent::Dismiss),
            "a" if stroke.modifiers.platform || stroke.modifiers.control => {
                self.selection = 0..self.text.len();
                window.notify_text_input_changed(&self.focus);
                cx.notify();
            }
            "backspace" => {
                let mut range = self.selection.clone();
                if range.is_empty()
                    && let Some(ch) = self.text[..range.start].chars().next_back()
                {
                    range.start -= ch.len_utf8();
                }
                if !range.is_empty() {
                    let changed = self.replace(range, "");
                    self.notify_edit(changed, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn replace(&mut self, range: Range<usize>, text: &str) -> bool {
        let text = self.clean(text);
        let end = range.start + text.len();
        let changed = self.text[range.clone()] != text;
        self.text.replace_range(range, &text);
        self.selection = end..end;
        self.marked = None;
        changed
    }

    fn notify_edit(&self, changed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if changed {
            cx.emit(TextInputEvent::Changed(self.visible(&self.text)));
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn clean(&self, text: &str) -> String {
        if self.multiline {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            text.replace(['\r', '\n'], "")
        }
    }

    fn byte_range(&self, range: Range<usize>) -> Range<usize> {
        let start = utf16_to_byte(&self.text, range.start);
        start..utf16_to_byte(&self.text, range.end).max(start)
    }

    fn utf16_range(&self, range: &Range<usize>) -> Range<usize> {
        self.text[..range.start].encode_utf16().count()
            ..self.text[..range.end].encode_utf16().count()
    }

    fn replacement_range(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .map(|range| self.byte_range(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone())
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.byte_range(range);
        *actual = Some(self.utf16_range(&range));
        Some(self.visible(&self.text[range]))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16_range(&self.selection),
            reversed: false,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection = self.byte_range(range);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.utf16_range(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.replace(self.replacement_range(range), text);
        self.notify_edit(changed, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.replacement_range(range);
        let start = range.start;
        let changed = self.replace(range, text);
        let end = self.selection.end;
        if start < end {
            self.marked = Some(start..end);
        }
        if let Some(selected) = selected {
            let marked = &self.text[start..end];
            let from = start + utf16_to_byte(marked, selected.start);
            let to = start + utf16_to_byte(marked, selected.end);
            self.selection = from..to.max(from);
        }
        self.notify_edit(changed, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self
            .palette
            .clone()
            .unwrap_or_else(|| Palette::current(window, cx));
        let focus = self.focus.clone();
        let focused = focus.is_focused(window);
        let entity = cx.entity();
        let display = if self.text.is_empty() {
            div()
                .text_color(rgb(palette.muted_text))
                .child(self.placeholder.clone())
        } else if self.secret || self.selection.is_empty() {
            div().child(self.visible(&self.text))
        } else {
            div()
                .flex()
                .child(self.text[..self.selection.start].to_owned())
                .child(
                    div()
                        .bg(rgb(palette.selection))
                        .child(self.text[self.selection.clone()].to_owned()),
                )
                .child(self.text[self.selection.end..].to_owned())
        };
        identified(self.id.clone())
            .track_focus(&self.focus)
            .tab_stop(true)
            .on_key_down(cx.listener(Self::on_key_down))
            .relative()
            .flex()
            .items_center()
            .overflow_hidden()
            .px(self.size.padding_x())
            .gap_1p5()
            .min_h(self.size.height())
            .when(self.multiline, |element| element.py_1())
            .when(!self.multiline, |element| {
                element.h(self.size.height()).whitespace_nowrap()
            })
            .rounded(gpui::px(6.))
            .bg(rgb(palette.input_bg))
            .text_color(rgb(palette.text))
            .font_family(palette.font_ui())
            .text_size(self.size.text_size())
            .line_height(self.size.line_height())
            .border_1()
            .border_color(rgb(palette.border))
            .when(!focused, |element| {
                element.hover(|style| style.border_color(rgb(palette.border_strong)))
            })
            .focus(|style| style.border_color(palette.focus_ring()))
            .when_some(self.icon, |element, icon| {
                element.child(
                    identified(format!("{}-icon", self.id))
                        .flex_none()
                        .child(icon.render(self.size.icon_size(), rgb(palette.muted_text).into())),
                )
            })
            .when(!self.prefix.is_empty(), |element| {
                element.child(self.prefix.clone())
            })
            .child(
                display
                    .min_w_0()
                    .when(!self.multiline, |display| display.overflow_hidden()),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}

fn utf16_to_byte(text: &str, offset: usize) -> usize {
    let mut utf16 = 0;
    for (byte, ch) in text.char_indices() {
        if utf16 + ch.len_utf16() > offset {
            return byte;
        }
        utf16 += ch.len_utf16();
    }
    text.len()
}
