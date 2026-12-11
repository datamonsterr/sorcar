//! File diff content and the diff view model (GIT-013..015).

mod content;
mod model;
mod stats;

pub use content::{DiffContent, DiffKind, DiffScope, read_diff_content};
pub use model::{
    DiffCell, DiffLine, DiffLineKind, DiffModel, DiffOptions, DiffRow, DiffSide, Hunk,
    NavigationCursor, build_diff_model,
};
pub use stats::{DiffLineStats, compute_line_stats};

#[cfg(test)]
mod tests;
