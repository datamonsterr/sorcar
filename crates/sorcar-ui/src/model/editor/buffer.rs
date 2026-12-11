//! Character-indexed text editing and search operations.

use super::document::EditorError;
use regex::Regex;

/// Character-based position in a text buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Position {
    /// Zero-based line index.
    pub line: usize,
    /// Zero-based Unicode scalar value column.
    pub col: usize,
}

/// A half-open character range in a text buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextRange {
    /// Start position.
    pub start: Position,
    /// End position.
    pub end: Position,
}

/// The line ending used when serializing a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    /// Line feed.
    Lf,
    /// Carriage return followed by line feed.
    CrLf,
}

impl LineEnding {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }
}

/// Text buffer with character-indexed cursor, selection, and undo history.
#[derive(Debug, Clone)]
pub struct TextBuffer {
    text: String,
    cursor: Position,
    selection: Option<TextRange>,
    undo: Vec<String>,
    redo: Vec<String>,
    typing_group: bool,
}

impl TextBuffer {
    /// Creates a buffer from UTF-8 text.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into().replace("\r\n", "\n").replace('\r', "\n");
        Self {
            text,
            cursor: Position::default(),
            selection: None,
            undo: Vec::new(),
            redo: Vec::new(),
            typing_group: false,
        }
    }
    /// Returns the complete normalized text.
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Returns the current cursor position.
    pub fn cursor(&self) -> Position {
        self.cursor
    }
    /// Returns the current selection, if any.
    pub fn selection(&self) -> Option<TextRange> {
        self.selection
    }
    /// Returns the number of lines, including an empty trailing line.
    pub fn line_count(&self) -> usize {
        self.text.split('\n').count()
    }
    /// Returns one line without its newline, if it exists.
    pub fn line(&self, index: usize) -> Option<&str> {
        self.text.split('\n').nth(index)
    }
    /// Sets the cursor, clamping it to the buffer's bounds.
    pub fn set_cursor(&mut self, position: Position) {
        self.cursor = clamp_position(&self.text, position);
        self.selection = None;
        self.typing_group = false;
    }
    /// Sets a selection, clamping both endpoints to the buffer's bounds.
    pub fn set_selection(&mut self, range: Option<TextRange>) {
        self.selection = range.map(|r| TextRange {
            start: clamp_position(&self.text, r.start),
            end: clamp_position(&self.text, r.end),
        });
        self.typing_group = false;
    }
    /// Inserts text at the cursor; consecutive ordinary typed characters form one undo step.
    pub fn insert(&mut self, value: &str) {
        let typed = value.chars().count() == 1 && !value.contains('\n') && self.selection.is_none();
        if !typed || !self.typing_group {
            self.record_undo();
        }
        let range = self
            .selection
            .take()
            .map(|s| ordered(s.start, s.end))
            .unwrap_or(TextRange {
                start: self.cursor,
                end: self.cursor,
            });
        let start = offset_at(&self.text, range.start);
        let end = offset_at(&self.text, range.end);
        self.text.replace_range(start..end, value);
        self.cursor = position_at(&self.text, start + value.len());
        self.typing_group = typed;
    }
    /// Inserts text received from a text input system, grouping consecutive single-character
    /// insertions into one undo step while preserving atomic paste and marked-text replacement.
    pub fn insert_typed(&mut self, value: &str) {
        let typed = value.chars().count() == 1 && !value.contains('\n') && self.selection.is_none();
        if typed && self.typing_group {
            let range = TextRange {
                start: self.cursor,
                end: self.cursor,
            };
            let start = offset_at(&self.text, range.start);
            self.text.insert_str(start, value);
            self.cursor = position_at(&self.text, start + value.len());
            self.redo.clear();
            return;
        }
        self.insert(value);
    }

    /// Deletes a character range.
    pub fn delete_range(&mut self, range: TextRange) {
        self.record_undo();
        let range = ordered(
            clamp_position(&self.text, range.start),
            clamp_position(&self.text, range.end),
        );
        let start = offset_at(&self.text, range.start);
        let end = offset_at(&self.text, range.end);
        self.text.replace_range(start..end, "");
        self.cursor = range.start;
        self.selection = None;
    }
    /// Replaces a character range with text.
    pub fn replace_range(&mut self, range: TextRange, value: &str) {
        self.record_undo();
        let range = ordered(
            clamp_position(&self.text, range.start),
            clamp_position(&self.text, range.end),
        );
        let start = offset_at(&self.text, range.start);
        let end = offset_at(&self.text, range.end);
        self.text.replace_range(start..end, value);
        self.cursor = position_at(&self.text, start + value.len());
        self.selection = None;
    }
    /// Moves the cursor one character left, crossing a line boundary when needed.
    pub fn move_left(&mut self) {
        self.move_horizontal(false);
    }
    /// Moves the cursor one character right, crossing a line boundary when needed.
    pub fn move_right(&mut self) {
        self.move_horizontal(true);
    }
    /// Moves the cursor up, preserving its column where possible.
    pub fn move_up(&mut self) {
        self.move_vertical(false);
    }
    /// Moves the cursor down, preserving its column where possible.
    pub fn move_down(&mut self) {
        self.move_vertical(true);
    }
    /// Moves to the start of the current line.
    pub fn home(&mut self) {
        self.set_cursor(Position {
            line: self.cursor.line,
            col: 0,
        });
    }
    /// Moves to the end of the current line.
    pub fn end(&mut self) {
        let line = self.line_count().saturating_sub(1);
        let col = self
            .line(line)
            .map(str::chars)
            .map(Iterator::count)
            .unwrap_or(0);
        self.set_cursor(Position { line, col });
    }
    /// Inserts a line break at the cursor.
    pub fn newline(&mut self) {
        self.insert("\n");
    }
    /// Deletes the character before the cursor, joining lines at column zero.
    pub fn backspace(&mut self) {
        if self.cursor.col > 0 {
            let mut start = self.cursor;
            start.col -= 1;
            self.delete_range(TextRange {
                start,
                end: self.cursor,
            });
        } else if self.cursor.line > 0 {
            let mut start = self.cursor;
            start.line -= 1;
            start.col = self
                .line(start.line)
                .map(str::chars)
                .map(Iterator::count)
                .unwrap_or(0);
            self.delete_range(TextRange {
                start,
                end: self.cursor,
            });
        }
    }
    /// Undoes the most recent edit group.
    pub fn undo(&mut self) -> bool {
        self.typing_group = false;
        if let Some(previous) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.text, previous));
            self.cursor = clamp_position(&self.text, self.cursor);
            self.selection = None;
            true
        } else {
            false
        }
    }
    /// Redoes the most recently undone edit group.
    pub fn redo(&mut self) -> bool {
        self.typing_group = false;
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.text, next));
            self.cursor = clamp_position(&self.text, self.cursor);
            self.selection = None;
            true
        } else {
            false
        }
    }
    fn record_undo(&mut self) {
        self.undo.push(self.text.clone());
        self.redo.clear();
    }
    fn move_horizontal(&mut self, right: bool) {
        self.typing_group = false;
        if right {
            if self.cursor.col
                < self
                    .line(self.cursor.line)
                    .map(str::chars)
                    .map(Iterator::count)
                    .unwrap_or(0)
            {
                self.cursor.col += 1;
            } else if self.cursor.line + 1 < self.line_count() {
                self.cursor.line += 1;
                self.cursor.col = 0;
            }
        } else if self.cursor.col > 0 {
            self.cursor.col -= 1;
        } else if self.cursor.line > 0 {
            self.cursor.line -= 1;
            self.cursor.col = self
                .line(self.cursor.line)
                .map(str::chars)
                .map(Iterator::count)
                .unwrap_or(0);
        }
    }
    fn move_vertical(&mut self, down: bool) {
        self.typing_group = false;
        if down && self.cursor.line + 1 < self.line_count() {
            self.cursor.line += 1;
        } else if !down && self.cursor.line > 0 {
            self.cursor.line -= 1;
        }
        self.cursor = clamp_position(&self.text, self.cursor);
    }
    /// Finds occurrences of a literal string and returns their character ranges.
    pub fn find(&self, query: &str) -> Vec<TextRange> {
        if query.is_empty() {
            return Vec::new();
        }
        self.text
            .match_indices(query)
            .map(|(byte, value)| TextRange {
                start: position_at(&self.text, byte),
                end: position_at(&self.text, byte + value.len()),
            })
            .collect()
    }
    /// Finds regex matches and returns their character ranges.
    pub fn find_regex(&self, pattern: &str) -> Result<Vec<TextRange>, EditorError> {
        let regex = Regex::new(pattern).map_err(EditorError::Regex)?;
        Ok(regex
            .find_iter(&self.text)
            .map(|m| TextRange {
                start: position_at(&self.text, m.start()),
                end: position_at(&self.text, m.end()),
            })
            .collect())
    }
    /// Replaces every literal occurrence and returns the number replaced.
    pub fn replace_all(&mut self, query: &str, replacement: &str) -> usize {
        if query.is_empty() {
            return 0;
        }
        let count = self.text.matches(query).count();
        if count > 0 {
            self.record_undo();
            self.text = self.text.replace(query, replacement);
            self.cursor = clamp_position(&self.text, self.cursor);
        }
        count
    }
    /// Replaces every regex match; `$1` and other regex capture substitutions are supported.
    pub fn replace_all_regex(
        &mut self,
        pattern: &str,
        replacement: &str,
    ) -> Result<usize, EditorError> {
        let regex = Regex::new(pattern).map_err(EditorError::Regex)?;
        let count = regex.find_iter(&self.text).count();
        if count > 0 {
            self.record_undo();
            self.text = regex.replace_all(&self.text, replacement).into_owned();
            self.cursor = clamp_position(&self.text, self.cursor);
        }
        Ok(count)
    }
}

pub(super) fn ordered(a: Position, b: Position) -> TextRange {
    if (a.line, a.col) <= (b.line, b.col) {
        TextRange { start: a, end: b }
    } else {
        TextRange { start: b, end: a }
    }
}
pub(super) fn clamp_position(text: &str, mut position: Position) -> Position {
    let lines: Vec<&str> = text.split('\n').collect();
    position.line = position.line.min(lines.len().saturating_sub(1));
    position.col = position.col.min(lines[position.line].chars().count());
    position
}
pub(super) fn offset_at(text: &str, position: Position) -> usize {
    let mut offset = 0;
    for (line, value) in text.split('\n').enumerate() {
        if line == position.line {
            return offset
                + value
                    .char_indices()
                    .nth(position.col)
                    .map(|(i, _)| i)
                    .unwrap_or(value.len());
        }
        offset += value.len() + 1;
    }
    text.len()
}
pub(super) fn position_at(text: &str, offset: usize) -> Position {
    let prefix = &text[..offset.min(text.len())];
    let line = prefix.chars().filter(|c| *c == '\n').count();
    let col = prefix
        .rsplit('\n')
        .next()
        .map(str::chars)
        .map(Iterator::count)
        .unwrap_or(0);
    Position { line, col }
}
