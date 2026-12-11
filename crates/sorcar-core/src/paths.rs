//! Locations of sorcar's on-disk state.

use std::path::{Path, PathBuf};

/// File name of the SQLite database inside the data directory.
pub const DB_FILE: &str = "sorcar.db";

/// The database path inside a data directory.
pub fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join(DB_FILE)
}
