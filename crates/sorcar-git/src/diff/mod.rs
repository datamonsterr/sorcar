//! File diff content and the diff view model (GIT-013..015).

mod content;
mod model;
mod stats;
mod unified;

pub use content::{DiffContent, DiffKind, DiffScope, read_diff_content};
pub use model::{
    DiffCell, DiffLine, DiffLineKind, DiffModel, DiffOptions, DiffRow, DiffSide, Hunk,
    NavigationCursor, build_diff_model,
};
pub use stats::{DiffLineStats, compute_line_stats, compute_line_stats_with_status};
pub use unified::unified_diff;

#[cfg(test)]
mod tests;
