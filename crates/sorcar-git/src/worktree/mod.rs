//! Worktree workspaces: create, remove (WS-002, WS-005..008, WS-013, WS-014, WS-016).

mod create;
mod remove;

#[cfg(test)]
mod tests;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use sorcar_core::error::Result;
use sorcar_core::{CoreError, ErrorCode};

use crate::Git;

pub use create::{CreateOptions, CreatedWorktree, create, create_reusing_branch, default_base_ref};
pub use remove::{RemoveOptions, RemoveReport, remove};

fn path_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn comparable_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        canonical
    } else if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        // A registration whose checkout is missing can still have an aliased parent.
        comparable_path(parent).join(name)
    } else {
        path.to_owned()
    }
}

fn commit_oid(git: &Git, revision: &str) -> Result<String> {
    Ok(git.run_trimmed([
        "rev-parse",
        "--verify",
        "--end-of-options",
        &format!("{revision}^{{commit}}"),
    ])?)
}

fn conflict(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::Conflict, message)
}
