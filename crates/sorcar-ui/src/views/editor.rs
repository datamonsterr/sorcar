//! GPUI editor for a file-backed [`Document`](crate::model::editor::Document).

use std::ops::Range;

use gpui::{
    App, Bounds, Context, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable,
    InteractiveElement, KeyBinding, Render, StatefulInteractiveElement, UTF16Selection, Window,
    actions, div, prelude::*, px, rgb,
};

use crate::model::{
    editor::{Document, DocumentState, OpenResult, Position, TextRange},
    highlight::{self, Language},
};

actions!(
    sorcar_editor,
    [
        #[doc = "Delete the character before the cursor."]
        Backspace,
        #[doc = "Delete the character after the cursor."]
        Delete,
        #[doc = "Insert a line break."]
        Enter,
        #[doc = "Move the cursor left."]
        Left,
        #[doc = "Move the cursor right."]
        Right,
        #[doc = "Move the cursor up."]
        Up,
        #[doc = "Move the cursor down."]
        Down,
        #[doc = "Move to the start of the line."]
        Home,
        #[doc = "Move to the end of the line."]
        End,
        #[doc = "Undo the latest edit."]
        Undo,
        #[doc = "Redo the latest edit."]
        Redo,
        #[doc = "Save the document."]
        Save,
    ]
);

const BACKGROUND: u32 = 0x1e1e1e;
const FOREGROUND: u32 = 0xd4d4d4;
const MUTED: u32 = 0x858585;
const ACCENT: u32 = 0x569cd6;
const ERROR: u32 = 0xf48771;

/// Open a text document as a GPUI editor entity.
pub fn open(path: impl AsRef<std::path::Path>, cx: &mut App) -> Result<Entity<EditorView>, String> {
    match Document::open(path).map_err(|error| error.to_string())? {
        OpenResult::Opened(document) => Ok(cx.new(|cx| EditorView::new(*document, cx))),
        OpenResult::Binary { size } => Err(format!("Binary file ({size} bytes)")),
    }
}

/// Bind editor actions using the model keymap's platform chords.
pub fn key_bindings(platform: crate::model::keymap::Platform) -> Vec<KeyBinding> {
    let mut result = Vec::new();
    let _ = platform;
    result.extend([
        KeyBinding::new("cmd-s", Save, Some("Editor")),
        KeyBinding::new("cmd-z", Undo, Some("Editor")),
        KeyBinding::new("cmd-shift-z", Redo, Some("Editor")),
    ]);
    result.extend([
        KeyBinding::new("backspace", Backspace, Some("Editor")),
        KeyBinding::new("delete", Delete, Some("Editor")),
        KeyBinding::new("enter", Enter, Some("Editor")),
        KeyBinding::new("left", Left, Some("Editor")),
        KeyBinding::new("right", Right, Some("Editor")),
        KeyBinding::new("up", Up, Some("Editor")),
        KeyBinding::new("down", Down, Some("Editor")),
        KeyBinding::new("home", Home, Some("Editor")),
        KeyBinding::new("end", End, Some("Editor")),
    ]);
    result
}

/// File editor view.
pub struct EditorView {
    document: Document,
    focus_handle: FocusHandle,
    last_error: Option<String>,
}

impl EditorView {
    /// Create an editor around an already opened document.
    pub fn new(mut document: Document, cx: &mut Context<Self>) -> Self {
        document.buffer_mut().end();
        Self {
            document,
            focus_handle: cx.focus_handle(),
            last_error: None,
        }
    }

    /// Tab label including a dirty marker.
    pub fn tab_title(&self) -> String {
        if self.is_dirty() {
            format!("● {}", self.title())
        } else {
            self.title().to_owned()
        }
    }

    /// Document title.
    pub fn title(&self) -> &str {
        self.document.title()
    }

    /// Whether the document has edits not saved to disk.
    pub fn is_dirty(&self) -> bool {
        self.document.is_dirty()
    }

    /// Last save error, if one occurred.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Read the current text.
    pub fn text(&self) -> &str {
        self.document.buffer().text()
    }

    /// Save explicitly and refresh the dirty title state.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.last_error = self.document.save().err().map(|error| error.to_string());
        cx.notify();
    }

    /// Resolve an external change by reloading it.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.document.resolve_reload();
        cx.notify();
    }
    /// Resolve an external change by keeping local edits.
    pub fn keep(&mut self, cx: &mut Context<Self>) {
        self.document.resolve_keep();
        cx.notify();
    }

    fn action_backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.document.buffer_mut().backspace();
        self.input_changed(window, cx);
    }
    fn action_delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.document.buffer().cursor();
        let mut end = p;
        if self
            .document
            .buffer()
            .line(p.line)
            .is_some_and(|line| p.col < line.chars().count())
        {
            end.col += 1;
        } else if p.line + 1 < self.document.buffer().line_count() {
            end.line += 1;
            end.col = 0;
        }
        self.document
            .buffer_mut()
            .delete_range(TextRange { start: p, end });
        self.input_changed(window, cx);
    }
    fn action_enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        self.document.buffer_mut().newline();
        self.input_changed(window, cx);
    }
    fn action_left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        self.document.buffer_mut().move_left();
        self.input_changed(window, cx);
    }
    fn action_right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        self.document.buffer_mut().move_right();
        self.input_changed(window, cx);
    }
    fn action_up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.document.buffer_mut().move_up();
        self.input_changed(window, cx);
    }
    fn action_down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.document.buffer_mut().move_down();
        self.input_changed(window, cx);
    }
    fn action_home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.document.buffer_mut().home();
        self.input_changed(window, cx);
    }
    fn action_end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.document.buffer_mut().end();
        self.input_changed(window, cx);
    }
    fn action_undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.document.buffer_mut().undo();
        self.input_changed(window, cx);
    }
    fn action_redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.document.buffer_mut().redo();
        self.input_changed(window, cx);
    }
    fn action_save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        self.save(cx);
    }
    fn input_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }
    fn set_selection(&mut self, range: Range<usize>) {
        let text = self.document.buffer().text();
        let start = position_from_utf16(text, range.start);
        let end = position_from_utf16(text, range.end);
        self.document
            .buffer_mut()
            .set_selection(Some(TextRange { start, end }));
        self.document.buffer_mut().set_cursor(end);
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for EditorView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.text();
        let start = offset_from_utf16(text, range.start);
        let end = offset_from_utf16(text, range.end);
        actual.replace(offset_to_utf16(text, start)..offset_to_utf16(text, end));
        Some(text[start..end].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let offset = offset_from_position(self.text(), self.document.buffer().cursor());
        Some(UTF16Selection {
            range: offset_to_utf16(self.text(), offset)..offset_to_utf16(self.text(), offset),
            reversed: false,
        })
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owned = self.text().to_owned();
        let start = offset_from_position(&owned, position_from_utf16(&owned, range.start));
        let end = offset_from_position(&owned, position_from_utf16(&owned, range.end));
        self.set_selection(start..end);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<gpui::Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<gpui::Pixels>> {
        Some(bounds)
    }
    fn character_index_for_point(
        &mut self,
        _: gpui::Point<gpui::Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(offset_to_utf16(
            self.text(),
            offset_from_position(self.text(), self.document.buffer().cursor()),
        ))
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text().encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.is_read_only() {
            return;
        }
        let text_ref = self.text();
        let default_offset = offset_to_utf16(
            text_ref,
            offset_from_position(text_ref, self.document.buffer().cursor()),
        );
        let range = range.unwrap_or(default_offset..default_offset);
        let start = position_from_utf16(text_ref, range.start);
        let end = position_from_utf16(text_ref, range.end);
        self.document
            .buffer_mut()
            .replace_range(TextRange { start, end }, text);
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range, text, _window, cx);
    }
}

impl Render for EditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let language = Language::from_path(self.document.path());
        let mut root = div()
            .key_context("Editor")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(FOREGROUND))
            .on_action(cx.listener(Self::action_backspace))
            .on_action(cx.listener(Self::action_delete))
            .on_action(cx.listener(Self::action_enter))
            .on_action(cx.listener(Self::action_left))
            .on_action(cx.listener(Self::action_right))
            .on_action(cx.listener(Self::action_up))
            .on_action(cx.listener(Self::action_down))
            .on_action(cx.listener(Self::action_home))
            .on_action(cx.listener(Self::action_end))
            .on_action(cx.listener(Self::action_undo))
            .on_action(cx.listener(Self::action_redo))
            .on_action(cx.listener(Self::action_save));
        if let Some(notice) = self.document.notice() {
            root = root.child(
                div()
                    .p_2()
                    .text_color(rgb(0xe2c08d))
                    .child(notice.to_owned()),
            );
        }
        if let DocumentState::Conflict { .. } = self.document.state() {
            root = root.child(
                div()
                    .flex()
                    .gap_2()
                    .p_2()
                    .child("File changed on disk")
                    .child(button(
                        "Reload",
                        cx.listener(|this, _, _, cx| this.reload(cx)),
                    ))
                    .child(button("Keep", cx.listener(|this, _, _, cx| this.keep(cx))))
                    .child("Compare"),
            );
        }
        if self.document.state() == DocumentState::Deleted {
            root = root.child(
                div()
                    .p_2()
                    .child("File deleted on disk")
                    .child(button("Keep", cx.listener(|this, _, _, cx| this.keep(cx)))),
            );
        }
        if let Some(error) = &self.last_error {
            root = root.child(div().p_2().text_color(rgb(ERROR)).child(error.clone()));
        }
        root = root.child(
            div()
                .id("editor-text")
                .flex()
                .flex_col()
                .on_action(cx.listener(|this, _: &Save, _, cx| this.save(cx))),
        );
        // The input handler is attached to the editor's element by ElementInputHandler in render.
        let content = self.text().to_owned();
        let mut rows = div().flex().flex_col().p_2();
        for (index, line) in content.split('\n').enumerate() {
            let (spans, _) = highlight::highlight_line(
                language.unwrap_or(Language::Markdown),
                Default::default(),
                line,
            );
            let colored = spans
                .into_iter()
                .map(|span| {
                    div()
                        .text_color(rgb(color_for(span.kind)))
                        .child(line[span.range].to_owned())
                })
                .collect::<Vec<_>>();
            rows = rows.child(
                div()
                    .flex()
                    .min_h(px(22.))
                    .child(
                        div()
                            .w(px(48.))
                            .text_color(rgb(MUTED))
                            .child(format!("{:>4}", index + 1)),
                    )
                    .children(colored),
            );
        }
        rows = rows.child(div().text_color(rgb(ACCENT)).child(format!(
            "{}:{}",
            self.document.buffer().cursor().line + 1,
            self.document.buffer().cursor().col + 1
        )));
        let focus_handle = self.focus_handle.clone();
        let entity = cx.entity();
        root.child(rows).child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    window.handle_input(
                        &focus_handle,
                        ElementInputHandler::new(bounds, entity.clone()),
                        cx,
                    );
                },
            )
            .size_full(),
        )
    }
}

fn button(
    label: &'static str,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(label)
        .px_2()
        .py_1()
        .bg(rgb(0x333333))
        .on_click(click)
        .child(label)
}
fn color_for(kind: highlight::TokenKind) -> u32 {
    match kind {
        highlight::TokenKind::Keyword => 0xc586c0,
        highlight::TokenKind::String => 0xce9178,
        highlight::TokenKind::Number => 0xb5cea8,
        highlight::TokenKind::Comment => 0x6a9955,
        highlight::TokenKind::Type => 0x4ec9b0,
        highlight::TokenKind::Heading => 0x569cd6,
        highlight::TokenKind::Text => FOREGROUND,
        highlight::TokenKind::Punctuation => 0xd4d4d4,
    }
}
fn offset_from_utf16(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units >= offset {
            return byte;
        }
        units += ch.len_utf16();
        if units > offset {
            return byte;
        }
    }
    text.len()
}
fn offset_to_utf16(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].encode_utf16().count()
}
fn position_from_utf16(text: &str, offset: usize) -> Position {
    let byte = offset_from_utf16(text, offset);
    let prefix = &text[..byte];
    Position {
        line: prefix.matches('\n').count(),
        col: prefix
            .rsplit('\n')
            .next()
            .map(str::chars)
            .map(Iterator::count)
            .unwrap_or(0),
    }
}
fn offset_from_position(text: &str, position: Position) -> usize {
    let mut offset = 0;
    for (line, value) in text.split('\n').enumerate() {
        if line == position.line {
            return offset
                + value
                    .char_indices()
                    .nth(position.col)
                    .map(|(byte, _)| byte)
                    .unwrap_or(value.len());
        }
        offset += value.len() + 1;
    }
    text.len()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use std::fs;

    fn make_editor<'a>(
        cx: &'a mut TestAppContext,
        path: &std::path::Path,
    ) -> (Entity<EditorView>, &'a mut VisualTestContext) {
        let document = match Document::open(path).expect("document opens") {
            OpenResult::Opened(document) => *document,
            OpenResult::Binary { .. } => panic!("text file expected"),
        };
        cx.add_window_view(|_, cx| EditorView::new(document, cx))
    }

    #[gpui::test]
    fn edit_001_view_types_and_saves(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("temp directory");
        let path = dir.path().join("README.md");
        fs::write(&path, "").expect("file");
        let (editor, visual) = make_editor(cx, &path);
        let handle = editor.read_with(visual, |view, app| view.focus_handle(app));
        visual.update(|window, app| handle.focus(window, app));
        visual.simulate_input("hi");
        editor.update(visual, |view, cx| view.save(cx));
        assert_eq!(fs::read_to_string(path).expect("saved file"), "hi");
        assert!(!editor.read_with(visual, |view, _| view.is_dirty()));
    }

    #[gpui::test]
    fn edit_002_view_dirty_marker_after_typing(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("temp directory");
        let path = dir.path().join("README.md");
        fs::write(&path, "read").expect("file");
        let (editor, visual) = make_editor(cx, &path);
        let handle = editor.read_with(visual, |view, app| view.focus_handle(app));
        visual.update(|window, app| handle.focus(window, app));
        visual.simulate_input("x");
        assert!(editor.read_with(visual, |view, _| view.is_dirty()));
        assert_eq!(
            editor.read_with(visual, |view, _| view.tab_title()),
            "● README.md"
        );
        editor.update(visual, |view, cx| view.save(cx));
        assert_eq!(
            editor.read_with(visual, |view, _| view.tab_title()),
            "README.md"
        );
    }

    #[gpui::test]
    fn edit_014_view_undo_redo(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("temp directory");
        let path = dir.path().join("README.md");
        fs::write(&path, "start").expect("file");
        let (editor, visual) = make_editor(cx, &path);
        let handle = editor.read_with(visual, |view, app| view.focus_handle(app));
        visual.update(|window, app| handle.focus(window, app));
        visual.simulate_keystrokes("end");
        visual.simulate_input("abc");
        assert_eq!(
            editor.read_with(visual, |view, _| view.text().to_owned()),
            "startabc"
        );
        editor.update(visual, |view, cx| {
            view.document.buffer_mut().undo();
            cx.notify();
        });
        assert_eq!(
            editor.read_with(visual, |view, _| view.text().to_owned()),
            "startab"
        );
        editor.update(visual, |view, cx| {
            view.document.buffer_mut().redo();
            cx.notify();
        });
        assert_eq!(
            editor.read_with(visual, |view, _| view.text().to_owned()),
            "startabc"
        );
    }
}
