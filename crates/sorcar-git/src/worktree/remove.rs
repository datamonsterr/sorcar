use std::ffi::OsString;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sorcar_core::error::Result;
use sorcar_core::{CoreError, ErrorCode};

use super::create::{BranchNames, discover_default_base, suffixed};
use super::{commit_oid, comparable_path, conflict, path_exists};
use crate::Git;
use crate::worktree_list::{WorktreeEntry, list_worktrees};

/// Inputs for removing a linked worktree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveOptions {
    /// Allow removal of uncommitted changes and untracked files.
    pub force: bool,
    /// Delete the local branch if its tip is reachable from the base branch.
    pub delete_branch: bool,
    /// Base for the merge check. When omitted, use the repository's default base.
    pub base_branch: Option<String>,
}

/// Ref changes and warnings from a successful worktree removal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveReport {
    /// Warnings, including a requested branch deletion that was refused.
    pub warnings: Vec<String>,
    /// Short name of the local branch deleted after removing the checkout.
    pub deleted_branch: Option<String>,
    /// Short name of the new branch that preserves the detached tip.
    pub scratch_branch: Option<String>,
}

/// Removes a linked worktree, refusing the main checkout or a checkout containing another worktree.
///
/// Without force, a dirty checkout is refused with a list of changed paths. A missing checkout only
/// loses its registration.
pub fn remove(repo_root: &Path, path: &Path, options: RemoveOptions) -> Result<RemoveReport> {
    let git = Git::new(repo_root);
    let path = comparable_path(&std::path::absolute(repo_root.join(path))?);
    let worktrees = list_worktrees(&git)?;
    let (index, entry) = worktrees
        .iter()
        .enumerate()
        .find(|(_, entry)| comparable_path(&entry.path) == path)
        .ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("no worktree registered at {}", path.display()),
            )
        })?;
    if index == 0 {
        return Err(conflict(format!(
            "cannot remove the main worktree at {}",
            entry.path.display()
        )));
    }
    if let Some((_, nested)) = worktrees.iter().enumerate().find(|(other_index, other)| {
        *other_index != index && comparable_path(&other.path).starts_with(&path)
    }) {
        return Err(conflict(format!(
            "cannot remove {} because it contains another registered worktree at {}",
            entry.path.display(),
            nested.path.display(),
        )));
    }
    if !path_exists(&entry.path)? {
        remove_checkout(&git, &entry.path, false)?;
        return Ok(RemoveReport::default());
    }

    let checkout = Git::new(&entry.path);
    if !options.force {
        require_clean_checkout(&checkout)?;
    }
    let scratch = if entry.detached {
        let head = commit_oid(&checkout, "HEAD")?;
        preserve_detached_head(&git, &worktrees, &head)?.map(|branch| (branch, head))
    } else {
        None
    };
    if let Err(error) = remove_checkout(&git, &entry.path, options.force) {
        if let Some((branch, head)) = &scratch
            && let Ok(live) = commit_oid(&checkout, "HEAD")
            && live == *head
            && branch_is_available(&git, &format!("refs/heads/{branch}")).is_ok_and(|free| free)
        {
            let _ = delete_ref(&git, branch, head);
        }
        return Err(error);
    }

    let mut report = RemoveReport {
        scratch_branch: scratch.map(|(branch, _)| branch),
        ..RemoveReport::default()
    };
    if options.delete_branch
        && let Some(branch) = entry.branch()
    {
        if delete_merged_branch(&git, branch, options.base_branch.as_deref())
            .is_ok_and(|deleted| deleted)
        {
            report.deleted_branch = Some(branch.to_owned());
        } else {
            report
                .warnings
                .push(format!("local branch \"{branch}\" was kept"));
        }
    }
    Ok(report)
}

fn remove_checkout(git: &Git, path: &Path, force: bool) -> Result<()> {
    let mut args = vec![OsString::from("worktree"), OsString::from("remove")];
    if force {
        args.push(OsString::from("--force"));
    }
    args.extend([OsString::from("--"), path.as_os_str().to_owned()]);
    git.run(args)?;
    Ok(())
}

fn require_clean_checkout(git: &Git) -> Result<()> {
    let status = git.run([
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--no-renames",
        "--ignore-submodules=none",
    ])?;
    if status.is_empty() {
        return Ok(());
    }
    let dirty = status
        .split_terminator('\0')
        .filter_map(|entry| entry.get(3..))
        .collect::<Vec<_>>()
        .join(", ");
    Err(conflict(format!(
        "worktree has uncommitted changes: {dirty}"
    )))
}

fn preserve_detached_head(
    git: &Git,
    worktrees: &[WorktreeEntry],
    head: &str,
) -> Result<Option<String>> {
    if git
        .run_trimmed([
            "for-each-ref",
            "--count=1",
            "--format=%(refname)",
            "--contains",
            head,
        ])
        .is_ok_and(|held| !held.is_empty())
    {
        return Ok(None);
    }
    let stem = format!("detached-scratch-{}", &head[..7]);
    let names = BranchNames::read(git, worktrees)?;
    for suffix in 1.. {
        let name = suffixed(&stem, suffix);
        if !names.contains_or_has_descendant(&name) {
            git.run(["update-ref", &format!("refs/heads/{name}"), head, ""])?;
            return Ok(Some(name));
        }
    }
    Err(conflict(
        "could not allocate a branch for the detached worktree",
    ))
}

fn delete_merged_branch(git: &Git, branch: &str, explicit_base: Option<&str>) -> Result<bool> {
    let default_base = discover_default_base(git)?;
    let Some(base) = explicit_base.or(default_base.as_deref()) else {
        return Ok(false);
    };
    if is_local_base(git, base, branch)? || is_protected_default(git, branch)? {
        return Ok(false);
    }

    let branch_ref = format!("refs/heads/{branch}");
    let tip = commit_oid(git, &branch_ref)?;
    let base_tip = commit_oid(git, base)?;
    if !git
        .output(["merge-base", "--is-ancestor", &tip, &base_tip])?
        .status
        .success()
        || !branch_is_available(git, &branch_ref)?
    {
        return Ok(false);
    }
    delete_ref(git, branch, &tip)?;
    // Restore the ref if a checkout raced the deletion. Never overwrite a newly created ref.
    match list_worktrees(git) {
        Ok(worktrees) if !worktrees.iter().any(|entry| entry.branch() == Some(branch)) => {}
        _ => {
            git.run(["update-ref", &branch_ref, &tip, ""])?;
            return Ok(false);
        }
    }
    // The tip was compare-and-deleted. Git's branch command also removes local branch config.
    let _ = git.run([
        "config",
        "--local",
        "--remove-section",
        &format!("branch.{branch}"),
    ]);
    Ok(true)
}

fn branch_is_available(git: &Git, reference: &str) -> Result<bool> {
    Ok(git
        .run_trimmed(["for-each-ref", "--format=%(worktreepath)", "--", reference])?
        .is_empty())
}

fn is_protected_default(git: &Git, branch: &str) -> Result<bool> {
    if matches!(branch.to_lowercase().as_str(), "main" | "master") {
        return Ok(true);
    }
    let configured = git.run_trimmed(["config", "--default=", "--get", "init.defaultBranch"])?;
    if configured.eq_ignore_ascii_case(branch) {
        return Ok(true);
    }
    let remotes = git.run([
        "for-each-ref",
        "--format=%(refname)%00%(symref)",
        "refs/remotes/",
    ])?;
    Ok(remotes.lines().any(|entry| {
        let Some((reference, target)) = entry.split_once('\0') else {
            return false;
        };
        reference
            .strip_suffix("HEAD")
            .filter(|prefix| prefix.ends_with('/'))
            .and_then(|prefix| target.strip_prefix(prefix))
            .is_some_and(|target| target.eq_ignore_ascii_case(branch))
    }))
}

fn is_local_base(git: &Git, base: &str, branch: &str) -> Result<bool> {
    if base == branch || local_base_name(base) == Some(branch) {
        return Ok(true);
    }
    let full = git.run_trimmed([
        "rev-parse",
        "--symbolic-full-name",
        "--verify",
        "--end-of-options",
        base,
    ])?;
    Ok(local_base_name(&full) == Some(branch))
}

fn local_base_name(reference: &str) -> Option<&str> {
    if let Some(name) = reference.strip_prefix("refs/heads/") {
        return Some(name);
    }
    reference
        .strip_prefix("refs/remotes/")?
        .split_once('/')
        .map(|(_, branch)| branch)
}

fn delete_ref(git: &Git, branch: &str, expected: &str) -> Result<()> {
    git.run([
        "update-ref",
        "--no-deref",
        "-d",
        &format!("refs/heads/{branch}"),
        expected,
    ])?;
    Ok(())
}
