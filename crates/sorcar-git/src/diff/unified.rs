//! Unified diff formatting for [`DiffContent`].

use similar::TextDiff;

use super::{DiffContent, DiffKind};

/// Formats `content` as a unified diff for `path` (GIT-013).
///
/// Produces `--- a/<path>` / `+++ b/<path>` headers and hunks for text diffs, or
/// `"Binary files differ"` when `content.kind` is [`DiffKind::Binary`].
pub fn unified_diff(path: &str, content: &DiffContent) -> String {
    if content.kind == DiffKind::Binary {
        return "Binary files differ".to_string();
    }
    TextDiff::from_lines(&content.original, &content.modified)
        .unified_diff()
        .header(&format!("a/{path}"), &format!("b/{path}"))
        .to_string()
}
