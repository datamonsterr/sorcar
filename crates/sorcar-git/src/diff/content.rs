//! Reading both sides of file diffs from Git and the worktree.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sorcar_core::error::Result;

use crate::{Git, GitError};

/// Which two repository states a file diff compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffScope {
    /// The index version compared with the working tree.
    Unstaged,
    /// HEAD compared with the index version.
    Staged,
}

/// Whether loaded content can be rendered as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffKind {
    /// Both sides are text (including an empty/missing side).
    Text,
    /// At least one side contains binary data.
    Binary,
}

/// The two contents and kind returned for a path diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffContent {
    /// Content from the older side; missing blobs are empty.
    pub original: String,
    /// Content from the newer side; missing blobs are empty.
    pub modified: String,
    /// Text or binary rendering kind.
    pub kind: DiffKind,
}

/// Reads a file diff. Git's textconv driver is honored for blobs, and for worktree bytes when
/// attributes select a driver. A missing index/HEAD blob is treated as empty.
pub fn read_diff_content(git: &Git, path: &str, scope: DiffScope) -> Result<DiffContent> {
    let (left, left_bin, right, right_bin) = match scope {
        DiffScope::Unstaged => {
            let left = git_blob(git, &["cat-file", "blob", "--", &format!(":{path}")])?;
            let right = match fs::read(git.cwd().join(Path::new(path))) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(e.into()),
            };
            let left_bin = is_binary(&left);
            let (left, left_bin) = convert_blob(git, path, &format!(":{path}"), left, left_bin)?;
            let right = convert_worktree(git, path, right)?;
            (left, left_bin, right.0, right.1)
        }
        DiffScope::Staged => {
            let left = git_blob(git, &["cat-file", "blob", "--", &format!("HEAD:{path}")])?;
            let right = git_blob(git, &["cat-file", "blob", "--", &format!(":{path}")])?;
            let left_bin = is_binary(&left);
            let right_bin = is_binary(&right);
            let (left, left_bin) =
                convert_blob(git, path, &format!("HEAD:{path}"), left, left_bin)?;
            let (right, right_bin) =
                convert_blob(git, path, &format!(":{path}"), right, right_bin)?;
            (left, left_bin, right, right_bin)
        }
    };
    Ok(DiffContent {
        original: String::from_utf8_lossy(&left).into_owned(),
        modified: String::from_utf8_lossy(&right).into_owned(),
        kind: if left_bin || right_bin {
            DiffKind::Binary
        } else {
            DiffKind::Text
        },
    })
}

fn git_blob(git: &Git, args: &[&str]) -> Result<Vec<u8>> {
    match git.run_bytes(args) {
        Ok(bytes) => Ok(bytes),
        Err(GitError::Failed { .. }) => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|b| *b == 0)
}

fn convert_blob(
    git: &Git,
    path: &str,
    spec: &str,
    bytes: Vec<u8>,
    binary: bool,
) -> Result<(Vec<u8>, bool)> {
    if !has_textconv(git, path)? {
        return Ok((bytes, binary));
    }
    match git.run_bytes(["cat-file", "--textconv", "--", spec]) {
        Ok(converted) => {
            let converted_binary = is_binary(&converted);
            Ok((converted, converted_binary))
        }
        Err(_) => Ok((bytes, binary)),
    }
}

fn convert_worktree(git: &Git, path: &str, bytes: Vec<u8>) -> Result<(Vec<u8>, bool)> {
    let binary = is_binary(&bytes);
    if textconv_command(git, path)?.is_none() {
        return Ok((bytes, binary));
    }
    // Git itself has no cat-file mode for arbitrary worktree bytes. Store the bytes in a
    // temporary blob object (the object is harmless and unreachable) then ask Git to run its
    // configured textconv command. This deliberately avoids implementing a shell parser for
    // user configured driver commands, and works with Git for Windows' own shell handling.
    let oid = git.run_with_stdin(["hash-object", "-w", "--stdin"], &bytes)?;
    let oid = String::from_utf8_lossy(&oid).trim().to_owned();
    match git.run_bytes([
        "cat-file",
        "--textconv",
        &format!("--path={path}"),
        "--",
        &oid,
    ]) {
        Ok(converted) => {
            let converted_binary = is_binary(&converted);
            Ok((converted, converted_binary))
        }
        Err(_) => Ok((bytes, binary)),
    }
}

fn has_textconv(git: &Git, path: &str) -> Result<bool> {
    Ok(textconv_command(git, path)?.is_some())
}

fn textconv_command(git: &Git, path: &str) -> Result<Option<String>> {
    let attr = git.run(["check-attr", "diff", "--", path])?;
    let driver = attr
        .trim()
        .rsplit_once(": ")
        .map(|(_, value)| value)
        .unwrap_or("unspecified");
    if driver == "unspecified" || driver == "unset" || driver.is_empty() || driver == "set" {
        return Ok(None);
    }
    let key = format!("diff.{driver}.textconv");
    let output = git.output(["config", "--get", &key])?;
    if !output.status.success() {
        return Ok(None);
    }
    Ok(Some(
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned(),
    ))
}
