//! `git worktree list --porcelain -z` parsing.

use std::path::PathBuf;

use crate::{Git, GitError};

/// One registered worktree as git reports it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorktreeEntry {
    /// Checkout path as git prints it.
    pub path: PathBuf,
    /// HEAD commit, `None` for an unborn branch.
    pub head: Option<String>,
    /// Full branch ref (`refs/heads/x`), `None` when detached.
    pub branch_ref: Option<String>,
    /// Bare repository entry.
    pub bare: bool,
    /// Detached HEAD.
    pub detached: bool,
    /// Locked (`git worktree lock`).
    pub locked: bool,
    /// Prunable: git reports the folder as missing.
    pub prunable: bool,
}

impl WorktreeEntry {
    /// Short branch name (`x` for `refs/heads/x`).
    pub fn branch(&self) -> Option<&str> {
        self.branch_ref
            .as_deref()
            .map(|r| r.strip_prefix("refs/heads/").unwrap_or(r))
    }
}

/// Parses `git worktree list --porcelain -z` output. The first entry is the main worktree.
pub fn parse_worktree_list(out: &str) -> Vec<WorktreeEntry> {
    let mut entries = Vec::new();
    let mut cur: Option<WorktreeEntry> = None;
    for field in out.split('\0') {
        if field.is_empty() {
            if let Some(e) = cur.take() {
                entries.push(e);
            }
            continue;
        }
        let (key, value) = field.split_once(' ').unwrap_or((field, ""));
        if key == "worktree" {
            if let Some(e) = cur.take() {
                entries.push(e);
            }
            cur = Some(WorktreeEntry {
                path: PathBuf::from(value),
                ..WorktreeEntry::default()
            });
            continue;
        }
        let Some(e) = cur.as_mut() else { continue };
        match key {
            "HEAD" => e.head = Some(value.to_string()),
            "branch" => e.branch_ref = Some(value.to_string()),
            "bare" => e.bare = true,
            "detached" => e.detached = true,
            "locked" => e.locked = true,
            "prunable" => e.prunable = true,
            _ => {}
        }
    }
    if let Some(e) = cur {
        entries.push(e);
    }
    for e in &mut entries {
        if e.head.as_deref() == Some("0000000000000000000000000000000000000000") {
            e.head = None;
        }
    }
    entries
}

/// Lists the worktrees of the repository containing `git.cwd()`.
pub fn list_worktrees(git: &Git) -> Result<Vec<WorktreeEntry>, GitError> {
    let out = git.run(["worktree", "list", "--porcelain", "-z"])?;
    Ok(parse_worktree_list(&out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_repo::TestRepo;

    #[test]
    fn parses_main_and_linked_worktrees() {
        let out = "worktree /r\0HEAD abc\0branch refs/heads/main\0\0worktree /w\0HEAD def\0detached\0locked\0\0";
        let list = parse_worktree_list(out);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].branch(), Some("main"));
        assert!(list[1].detached && list[1].locked);
    }

    #[test]
    fn lists_a_real_repo() {
        let r = TestRepo::with_commit();
        let list = list_worktrees(&r.runner()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].branch(), Some("main"));
        assert_eq!(crate::test_repo::dunce(&list[0].path), r.path);
    }
}
