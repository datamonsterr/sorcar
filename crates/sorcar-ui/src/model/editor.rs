//! Window-free editor model, combining the text buffer and file-backed document.

mod buffer;
mod document;

pub use buffer::LineEnding;
pub use buffer::{Position, TextBuffer, TextRange};
pub use document::{DEFAULT_LARGE_FILE_LIMIT, Document, DocumentState, EditorError, OpenResult};
