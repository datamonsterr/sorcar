//! GPUI editor for a file-backed [`Document`](crate::model::editor::Document).

mod render;
#[cfg(test)]
mod tests;
pub use render::*;

pub(super) const BACKGROUND: u32 = 0x1e1e1e;
pub(super) const FOREGROUND: u32 = 0xd4d4d4;
pub(super) const MUTED: u32 = 0x858585;
pub(super) const ACCENT: u32 = 0x569cd6;
pub(super) const ERROR: u32 = 0xf48771;

use std::ops::Range;

use gpui::{
    App, AppContext, Bounds, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    KeyBinding, UTF16Selection, Window, actions,
};

use crate::model::{
    editor::{Document, OpenResult, Position, TextRange},
    highlight,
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

/// Open a text document as a GPUI editor entity.
pub fn open(path: impl AsRef<std::path::Path>, cx: &mut App) -> Result<Entity<EditorView>, String> {
    match Document::open(path).map_err(|error| error.to_string())? {
        OpenResult::Opened(document) => Ok(cx.new(|cx| EditorView::new(*document, cx))),
        OpenResult::Binary { size } => Err(format!("Binary file ({size} bytes)")),
    }
}

/// Bind editor actions using the model keymap's platform chords.
pub fn key_bindings(platform: crate::model::keymap::Platform) -> Vec<KeyBinding> {
    use crate::model::keymap::{Action as ModelAction, Chord, Context as KeyContext, Keymap};
    let model = Keymap::default_for(platform);
    let mut result = Vec::new();
    let modifier = if platform == crate::model::keymap::Platform::Mac {
        "cmd"
    } else {
        "ctrl"
    };
    let valid = [
        Chord::parse("Mod+S", platform).ok().is_some_and(|chord| {
            model.lookup(&chord, KeyContext::Editor) == Some(ModelAction::Save)
        }),
        Chord::parse("Mod+Z", platform).ok().is_some_and(|chord| {
            model.lookup(&chord, KeyContext::Editor) == Some(ModelAction::Undo)
        }),
        Chord::parse("Mod+Shift+Z", platform)
            .ok()
            .is_some_and(|chord| {
                model.lookup(&chord, KeyContext::Editor) == Some(ModelAction::Redo)
            }),
    ];
    if valid[0] {
        result.push(KeyBinding::new(
            if modifier == "cmd" { "cmd-s" } else { "ctrl-s" },
            Save,
            Some("Editor"),
        ));
    }
    if valid[1] {
        result.push(KeyBinding::new(
            if modifier == "cmd" { "cmd-z" } else { "ctrl-z" },
            Undo,
            Some("Editor"),
        ));
    }
    if valid[2] {
        result.push(KeyBinding::new(
            if modifier == "cmd" {
                "cmd-shift-z"
            } else {
                "ctrl-shift-z"
            },
            Redo,
            Some("Editor"),
        ));
    }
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
    pub(super) compare_texts: Option<(String, String)>,
}

impl EditorView {
    /// Create an editor around an already opened document.
    pub fn new(mut document: Document, cx: &mut Context<Self>) -> Self {
        document.buffer_mut().end();
        Self {
            document,
            focus_handle: cx.focus_handle(),
            last_error: None,
            compare_texts: None,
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

    /// Document file path.
    pub fn path(&self) -> &std::path::Path {
        self.document.path()
    }

    /// Updates the document path after a file rename and refreshes the view.
    pub fn set_path(&mut self, path: impl Into<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.document.set_path(path);
        cx.notify();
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
        let current = self.document.buffer().cursor();
        if start != end || start != current {
            self.document
                .buffer_mut()
                .set_selection(Some(TextRange { start, end }));
        }
        self.document.buffer_mut().insert_typed(text);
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

pub(super) fn color_for(kind: highlight::TokenKind) -> u32 {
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
