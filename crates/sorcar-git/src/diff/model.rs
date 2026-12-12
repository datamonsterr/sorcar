//! Serializable rows and hunks consumed directly by the diff viewer.

use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};

/// Options controlling view-model construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffOptions {
    /// Ignore lines that differ only in trailing or all whitespace.
    pub ignore_whitespace: bool,
    /// Number of unchanged lines retained around changes.
    pub context_lines: usize,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            ignore_whitespace: false,
            context_lines: 3,
        }
    }
}

/// Semantic kind of a line in a hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffLineKind {
    /// Unchanged line shared by both sides.
    Context,
    /// Line present only in the modified side.
    Added,
    /// Line present only in the original side.
    Removed,
}

/// One line in a unified hunk, with one-based side-specific line numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    /// Context, addition, or removal.
    pub kind: DiffLineKind,
    /// Original side line number, absent for additions.
    pub original_line_no: Option<usize>,
    /// Modified side line number, absent for removals.
    pub modified_line_no: Option<usize>,
    /// Line text without its terminator.
    pub text: String,
}

/// A zero-based half-open range for one side of a hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffSide {
    /// Start line, zero based.
    pub start: usize,
    /// Number of lines.
    pub count: usize,
}

/// A contiguous group of changes with surrounding context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hunk {
    /// Original-side range.
    pub original_range: DiffSide,
    /// Modified-side range.
    pub modified_range: DiffSide,
    /// Lines in unified order.
    pub lines: Vec<DiffLine>,
}

/// A cell on one side of a side-by-side row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffCell {
    /// One-based source line number.
    pub line_no: Option<usize>,
    /// Cell text.
    pub text: String,
    /// Line kind.
    pub kind: DiffLineKind,
}

/// A paired row in side-by-side presentation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffRow {
    /// Original/left cell, absent for additions.
    pub original: Option<DiffCell>,
    /// Modified/right cell, absent for removals.
    pub modified: Option<DiffCell>,
}

/// Complete view model for one text diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffModel {
    /// Display title, formatted as `<path> (diff)`.
    pub title: String,
    /// Content supplied to the view for copy/search and empty diff handling.
    pub original: String,
    /// Modified content supplied to the view for copy/search and empty diff handling.
    pub modified: String,
    /// Changed hunks.
    pub hunks: Vec<Hunk>,
    /// Paired left/right presentation rows.
    pub side_by_side_rows: Vec<DiffRow>,
    /// Unified presentation rows.
    pub inline_rows: Vec<DiffLine>,
}

/// Cursor for navigating changed hunks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationCursor {
    /// Current hunk index.
    pub index: Option<usize>,
}

impl NavigationCursor {
    /// Move to the next hunk, selecting the first on the first call; returns its index.
    pub fn next_change(&mut self, hunk_count: usize) -> Option<usize> {
        if hunk_count == 0 {
            self.index = None;
            return None;
        }
        self.index = Some(self.index.map_or(0, |i| (i + 1).min(hunk_count - 1)));
        self.index
    }
    /// Move to the previous hunk, selecting the last when no hunk was selected; returns its index.
    pub fn prev_change(&mut self, hunk_count: usize) -> Option<usize> {
        if hunk_count == 0 {
            self.index = None;
            return None;
        }
        self.index = Some(self.index.map_or(hunk_count - 1, |i| i.saturating_sub(1)));
        self.index
    }
}

/// Builds hunks and renderer rows from two text contents.
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
pub fn build_diff_model(
    path: &str,
    original: &str,
    modified: &str,
    options: DiffOptions,
) -> DiffModel {
    let left: Vec<&str> = line_slices(original);
    let right: Vec<&str> = line_slices(modified);
    let (comparison_left, comparison_right) = if options.ignore_whitespace {
        (
            left.iter()
                .map(|s| s.split_whitespace().collect::<String>())
                .collect::<Vec<_>>(),
            right
                .iter()
                .map(|s| s.split_whitespace().collect::<String>())
                .collect::<Vec<_>>(),
        )
    } else {
        (
            left.iter().map(|s| s.to_string()).collect(),
            right.iter().map(|s| s.to_string()).collect(),
        )
    };
    let left_refs: Vec<&str> = comparison_left.iter().map(String::as_str).collect();
    let right_refs: Vec<&str> = comparison_right.iter().map(String::as_str).collect();
    let diff = TextDiff::from_slices(&left_refs, &right_refs);
    let ops = diff.grouped_ops(options.context_lines);
    let mut hunks = Vec::new();
    let mut all_inline = Vec::new();
    let mut side_by_side_rows = Vec::new();
    for group in ops {
        let mut lines = Vec::new();
        let mut old_start = usize::MAX;
        let mut old_end = 0;
        let mut new_start = usize::MAX;
        let mut new_end = 0;
        for op in group {
            for change in diff.iter_changes(&op) {
                match change.tag() {
                    ChangeTag::Equal => {
                        let oi = change.old_index().unwrap_or(0);
                        let ni = change.new_index().unwrap_or(0);
                        old_start = old_start.min(oi);
                        new_start = new_start.min(ni);
                        old_end = old_end.max(oi + 1);
                        new_end = new_end.max(ni + 1);
                        let line = DiffLine {
                            kind: DiffLineKind::Context,
                            original_line_no: Some(oi + 1),
                            modified_line_no: Some(ni + 1),
                            text: left[oi].to_owned(),
                        };
                        lines.push(line.clone());
                    }
                    ChangeTag::Delete => {
                        let oi = change.old_index().unwrap_or(0);
                        old_start = old_start.min(oi);
                        old_end = old_end.max(oi + 1);
                        lines.push(DiffLine {
                            kind: DiffLineKind::Removed,
                            original_line_no: Some(oi + 1),
                            modified_line_no: None,
                            text: left[oi].to_owned(),
                        });
                    }
                    ChangeTag::Insert => {
                        let ni = change.new_index().unwrap_or(0);
                        new_start = new_start.min(ni);
                        new_end = new_end.max(ni + 1);
                        lines.push(DiffLine {
                            kind: DiffLineKind::Added,
                            original_line_no: None,
                            modified_line_no: Some(ni + 1),
                            text: right[ni].to_owned(),
                        });
                    }
                }
            }
        }
        append_side_by_side_rows(&lines, &mut side_by_side_rows);
        all_inline.extend(lines.iter().cloned());
        if !lines.is_empty() {
            hunks.push(Hunk {
                original_range: DiffSide {
                    start: if old_start == usize::MAX {
                        0
                    } else {
                        old_start
                    },
                    count: old_end.saturating_sub(if old_start == usize::MAX {
                        0
                    } else {
                        old_start
                    }),
                },
                modified_range: DiffSide {
                    start: if new_start == usize::MAX {
                        0
                    } else {
                        new_start
                    },
                    count: new_end.saturating_sub(if new_start == usize::MAX {
                        0
                    } else {
                        new_start
                    }),
                },
                lines,
            });
        }
    }
    DiffModel {
        title: format!("{path} (diff)"),
        original: original.to_owned(),
        modified: modified.to_owned(),
        hunks,
        side_by_side_rows,
        inline_rows: all_inline,
    }
}

fn append_side_by_side_rows(lines: &[DiffLine], rows: &mut Vec<DiffRow>) {
    let mut removed = Vec::new();
    let mut added = Vec::new();
    for line in lines {
        match line.kind {
            DiffLineKind::Removed => removed.push(DiffCell {
                line_no: line.original_line_no,
                text: line.text.clone(),
                kind: line.kind,
            }),
            DiffLineKind::Added => added.push(DiffCell {
                line_no: line.modified_line_no,
                text: line.text.clone(),
                kind: line.kind,
            }),
            DiffLineKind::Context => {
                flush_changed_rows(&mut removed, &mut added, rows);
                rows.push(DiffRow {
                    original: Some(DiffCell {
                        line_no: line.original_line_no,
                        text: line.text.clone(),
                        kind: line.kind,
                    }),
                    modified: Some(DiffCell {
                        line_no: line.modified_line_no,
                        text: line.text.clone(),
                        kind: line.kind,
                    }),
                });
            }
        }
    }
    flush_changed_rows(&mut removed, &mut added, rows);
}

fn flush_changed_rows(
    removed: &mut Vec<DiffCell>,
    added: &mut Vec<DiffCell>,
    rows: &mut Vec<DiffRow>,
) {
    for index in 0..removed.len().max(added.len()) {
        rows.push(DiffRow {
            original: removed.get(index).cloned(),
            modified: added.get(index).cloned(),
        });
    }
    removed.clear();
    added.clear();
}

fn line_slices(text: &str) -> Vec<&str> {
    text.lines().collect()
}
