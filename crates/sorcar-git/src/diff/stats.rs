//! Added and removed line counts.

use serde::{Deserialize, Serialize};

/// Added and removed logical lines in a file diff.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLineStats {
    /// Number of lines only present in the modified text.
    pub added: usize,
    /// Number of lines only present in the original text.
    pub removed: usize,
}

/// Applies Orca's added/deleted file fast paths, then compares line multiplicities.
pub fn compute_line_stats_with_status(
    original: &str,
    modified: &str,
    status: &str,
) -> DiffLineStats {
    if status == "added" {
        return DiffLineStats {
            added: logical_lines(modified).count(),
            removed: 0,
        };
    }
    if status == "deleted" {
        return DiffLineStats {
            added: 0,
            removed: logical_lines(original).count(),
        };
    }
    compute_modified_line_stats(original, modified)
}

/// Production line-stat API; status-aware counts match Orca for added and deleted files.
pub fn compute_line_stats(original: &str, modified: &str, status: &str) -> DiffLineStats {
    compute_line_stats_with_status(original, modified, status)
}

/// Counts line multiplicity differences, ignoring CR characters before line endings.
fn compute_modified_line_stats(original: &str, modified: &str) -> DiffLineStats {
    let mut counts = std::collections::HashMap::<&str, isize>::new();
    let mut removed = 0usize;
    for line in logical_lines(original) {
        *counts.entry(line).or_default() += 1;
        removed += 1;
    }
    let mut added = 0usize;
    for line in logical_lines(modified) {
        let count = counts.entry(line).or_default();
        if *count > 0 {
            *count -= 1;
            removed -= 1;
        } else {
            added += 1;
        }
    }
    DiffLineStats { added, removed }
}

fn logical_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split_terminator('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}
