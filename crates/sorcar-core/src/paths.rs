//! Locations of sorcar's on-disk state and path normalization helpers.

use std::fs;
use std::path::{Component, Path, PathBuf};

/// File name of the SQLite database inside the data directory.
pub const DB_FILE: &str = "sorcar.db";

/// The database path inside a data directory.
pub fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join(DB_FILE)
}

/// Normalizes a path by canonicalizing its deepest existing ancestor (stripping `\\?\` on Windows)
/// and lexically resolving any non-existent trailing segments.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut existing = Some(path);
    let mut tail: Vec<Component<'_>> = Vec::new();

    while let Some(cur) = existing {
        if let Ok(canon) = fs::canonicalize(cur) {
            let mut base = strip_verbatim_prefix(canon);
            for comp in tail.into_iter().rev() {
                if let Component::Normal(part) = comp {
                    base.push(part);
                }
            }
            return lexical_normalize(&base);
        }
        match (cur.parent(), cur.components().next_back()) {
            (Some(parent), Some(comp @ Component::Normal(_))) => {
                tail.push(comp);
                existing = Some(parent);
            }
            (Some(parent), Some(Component::CurDir)) => {
                existing = Some(parent);
            }
            _ => break,
        }
    }

    lexical_normalize(path)
}

fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

pub(crate) fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    out
}
