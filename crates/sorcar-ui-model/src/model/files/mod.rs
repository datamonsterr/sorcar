//! Window-free file tree, quick-open, file operations, and text search models.
mod listing;
mod search;

pub use listing::*;
pub use search::*;

#[cfg(test)]
mod tests;

mod workspace;
pub use workspace::{
    collect_files_recursive, list_workspace_entries, normalize_path_string, paths_match,
};
