use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sorcar_core::error::Result;
use sorcar_core::{CoreError, ErrorCode};

use super::{commit_oid, comparable_path, conflict, path_exists};
use crate::worktree_list::{WorktreeEntry, list_worktrees};
use crate::{Git, GitError};

/// Inputs for creating a linked worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateOptions {
    /// Workspace name used to derive a branch and folder when no branch is supplied.
    pub name: String,
    /// Explicit branch name, used verbatim before collision suffixes.
    pub branch: Option<String>,
    /// Base revision supplied for this workspace.
    pub base: Option<String>,
    /// Configured base revision when `base` is omitted.
    pub default_base: Option<String>,
    /// Optional branch namespace for derived branches, such as `team`.
    pub branch_prefix: Option<String>,
    /// Parent directory for linked checkouts. Relative paths are resolved from the repository root.
    pub worktrees_dir: PathBuf,
}

/// The linked worktree and the starting point Git checked out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedWorktree {
    /// Absolute path to the new checkout.
    pub path: PathBuf,
    /// Short local branch name.
    pub branch: String,
    /// Base revision selected for creation.
    pub base_ref: String,
    /// Full commit ID at the start of the worktree's branch.
    pub start_commit: String,
}

/// Finds the default base using `origin/HEAD`, remote main or master, then local main or master.
pub fn default_base_ref(git: &Git) -> Result<Option<String>> {
    Ok(discover_default_base(git)?.map(|reference| short_base_ref(&reference).to_owned()))
}

pub(super) fn discover_default_base(git: &Git) -> Result<Option<String>> {
    let args = ["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"];
    let output = git.output(args)?;
    let origin_head = match output.status.code() {
        Some(0) => String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned(),
        Some(1) => String::new(),
        _ => return Err(command_failed(&args, output)),
    };
    for reference in [
        origin_head.as_str(),
        "refs/remotes/origin/main",
        "refs/remotes/origin/master",
        "refs/heads/main",
        "refs/heads/master",
    ] {
        if !reference.is_empty() && ref_exists(git, reference)? {
            return Ok(Some(reference.to_owned()));
        }
    }
    Ok(None)
}

fn short_base_ref(reference: &str) -> &str {
    reference
        .strip_prefix("refs/remotes/")
        .or_else(|| reference.strip_prefix("refs/heads/"))
        .unwrap_or(reference)
}

pub(super) fn ref_exists(git: &Git, reference: &str) -> Result<bool> {
    let args = ["show-ref", "--verify", "--quiet", "--", reference];
    let output = git.output(args)?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(command_failed(&args, output)),
    }
}

fn command_failed(args: &[&str], output: std::process::Output) -> CoreError {
    GitError::Failed {
        args: args.join(" "),
        code: output.status.code(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    }
    .into()
}

/// Creates a worktree on a new, untracked local branch, suffixing collisions on both names.
pub fn create(repo_root: &Path, options: CreateOptions) -> Result<CreatedWorktree> {
    let git = Git::new(repo_root);
    let (branch_stem, folder_stem) = names(&git, &options)?;
    let (base_ref, start_commit) = resolve_base(&git, &options)?;
    let worktrees = list_worktrees(&git)?;
    let branches = BranchNames::read(&git, &worktrees)?;
    let folder_root = folder_root(repo_root, &options)?;

    if branches.blocks_namespace(&branch_stem) {
        return Err(conflict(format!(
            "a local branch already occupies the namespace for {branch_stem:?}",
        )));
    }
    for suffix in 1.. {
        let branch = suffixed(&branch_stem, suffix);
        if branches.contains_or_has_descendant(&branch) {
            continue;
        }
        let path = folder_root.join(suffixed(&folder_stem, suffix));
        if !reserve_path(&git, &worktrees, &path)? {
            continue;
        }
        let args = [
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("--no-track"),
            OsStr::new("-b"),
            OsStr::new(&branch),
            OsStr::new("--"),
            path.as_os_str(),
            OsStr::new(&start_commit),
        ];
        if let Err(error) = git.run(args) {
            let branch_failed = matches!(
                error,
                GitError::Failed {
                    code: Some(255),
                    ..
                } | GitError::Spawn(_)
            );
            let cleanup = rollback_add(&git, &path, &branch, Some(&start_commit), branch_failed);
            return Err(add_error(error, cleanup));
        }
        return Ok(CreatedWorktree {
            path,
            branch,
            base_ref,
            start_commit,
        });
    }
    Err(conflict("could not allocate a worktree name"))
}

/// Checks out an existing local branch without suffixing either name.
///
/// Reports the checkout path if another worktree already uses the branch, including a case alias
/// when Git is configured for a case-insensitive filesystem. The reused branch is the start ref.
pub fn create_reusing_branch(repo_root: &Path, options: CreateOptions) -> Result<CreatedWorktree> {
    let git = Git::new(repo_root);
    let (requested, folder) = names(&git, &options)?;
    let worktrees = list_worktrees(&git)?;
    let branches = BranchNames::read(&git, &worktrees)?;
    if let Some(entry) = worktrees.iter().find(|entry| {
        entry
            .branch()
            .is_some_and(|branch| branches.normalize(branch) == branches.normalize(&requested))
    }) {
        return Err(conflict(format!(
            "branch {requested:?} is checked out at {}",
            entry.path.display(),
        )));
    }
    let branch = branches
        .names
        .iter()
        .find(|name| branches.normalize(name) == branches.normalize(&requested))
        .ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("local branch {requested:?} was not found"),
            )
        })?;
    let base_ref = format!("refs/heads/{branch}");
    let start_commit = commit_oid(&git, &base_ref)?;
    let path = folder_root(repo_root, &options)?.join(folder);
    if !reserve_path(&git, &worktrees, &path)? {
        return Err(conflict(format!(
            "worktree path {} already exists",
            path.display()
        )));
    }
    if let Err(error) = git.run([
        OsStr::new("worktree"),
        OsStr::new("add"),
        OsStr::new("--"),
        path.as_os_str(),
        OsStr::new(branch),
    ]) {
        let cleanup = rollback_add(&git, &path, branch, None, false);
        return Err(add_error(error, cleanup));
    }
    Ok(CreatedWorktree {
        path,
        branch: branch.clone(),
        base_ref,
        start_commit,
    })
}

fn names(git: &Git, options: &CreateOptions) -> Result<(String, String)> {
    let name = options
        .name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .replace('\\', "/");
    let stem = options.branch.as_deref().unwrap_or(&name);
    let prefix = options
        .branch_prefix
        .as_deref()
        .unwrap_or("")
        .trim_matches('/');
    let branch = if options.branch.is_none() && !prefix.is_empty() {
        format!("{prefix}/{stem}")
    } else {
        stem.to_owned()
    };
    let folder = stem.replace(['/', '\\'], "-");
    if git
        .run_trimmed(["check-ref-format", "--branch", &branch])
        .as_deref()
        .ok()
        != Some(&branch)
        || folder.is_empty()
        || folder == "."
        || folder == ".."
    {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid branch name {branch:?}"),
        ));
    }
    Ok((branch, folder))
}

fn resolve_base(git: &Git, options: &CreateOptions) -> Result<(String, String)> {
    if let Some(base) = options.base.as_ref().or(options.default_base.as_ref()) {
        return Ok((base.clone(), commit_oid(git, base)?));
    }
    let hint = "Could not look up the default base branch. Pass an explicit --base-branch.";
    let full = discover_default_base(git)
        .map_err(|error| CoreError::new(ErrorCode::Git, format!("{hint} {error}")))?
        .ok_or_else(|| CoreError::new(ErrorCode::Git, hint))?;
    let oid = commit_oid(git, &full)
        .map_err(|error| CoreError::new(ErrorCode::Git, format!("{hint} {error}")))?;
    Ok((short_base_ref(&full).to_owned(), oid))
}

fn folder_root(repo_root: &Path, options: &CreateOptions) -> Result<PathBuf> {
    let root = std::path::absolute(repo_root.join(&options.worktrees_dir))?;
    fs::create_dir_all(&root)?;
    Ok(root)
}

fn reserve_path(git: &Git, worktrees: &[WorktreeEntry], path: &Path) -> Result<bool> {
    if path_exists(path)? {
        return Ok(false);
    }
    if let Some(entry) = worktrees
        .iter()
        .skip(1)
        .find(|entry| comparable_path(&entry.path) == comparable_path(path))
    {
        if entry.locked {
            return Err(conflict(format!(
                "worktree registration at {} is locked",
                entry.path.display()
            )));
        }
        // A targeted remove clears just this missing entry, unlike a repository-wide prune.
        git.run([
            OsStr::new("worktree"),
            OsStr::new("remove"),
            OsStr::new("--"),
            entry.path.as_os_str(),
        ])?;
    }
    match fs::create_dir(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn add_error(error: GitError, cleanup: Result<()>) -> CoreError {
    match cleanup {
        Ok(()) => error.into(),
        Err(cleanup) => CoreError::new(
            ErrorCode::Git,
            format!("{error}; rollback failed: {cleanup}"),
        ),
    }
}

fn rollback_add(
    git: &Git,
    path: &Path,
    branch: &str,
    start: Option<&str>,
    branch_failed: bool,
) -> Result<()> {
    let mut worktrees = list_worktrees(git)?;
    let created = worktrees.iter().skip(1).any(|entry| {
        entry.branch() == Some(branch) && comparable_path(&entry.path) == comparable_path(path)
    });
    if created {
        git.run([
            OsStr::new("worktree"),
            OsStr::new("remove"),
            OsStr::new("--force"),
            OsStr::new("--force"),
            OsStr::new("--"),
            path.as_os_str(),
        ])?;
        worktrees = list_worktrees(git)?;
    } else if path_exists(path)? {
        // Git cleans up incomplete checkouts. The empty directory we reserved may be left behind.
        fs::remove_dir(path)?;
    }

    let reference = format!("refs/heads/{branch}");
    if let Some(start) = start
        && (created || !branch_failed)
        && !worktrees.iter().any(|entry| entry.branch() == Some(branch))
        && ref_exists(git, &reference)?
    {
        // If a checkout hook or another process moved the branch, leave its commits intact.
        git.run(["update-ref", "--no-deref", "-d", &reference, start])?;
    }
    Ok(())
}

pub(super) fn suffixed(stem: &str, suffix: u32) -> String {
    if suffix == 1 {
        stem.to_owned()
    } else {
        format!("{stem}-{suffix}")
    }
}

pub(super) struct BranchNames {
    names: Vec<String>,
    ignore_case: bool,
}

impl BranchNames {
    pub(super) fn read(git: &Git, worktrees: &[WorktreeEntry]) -> Result<Self> {
        let names = git.run([
            "for-each-ref",
            "--format=%(refname:lstrip=2)",
            "refs/heads/",
        ])?;
        let names = names
            .lines()
            .map(str::to_owned)
            .chain(
                worktrees
                    .iter()
                    .filter_map(WorktreeEntry::branch)
                    .map(str::to_owned),
            )
            .collect();
        let ignore_case = git.run_trimmed([
            "config",
            "--type=bool",
            "--default=false",
            "--get",
            "core.ignoreCase",
        ])? == "true";
        Ok(Self { names, ignore_case })
    }

    fn normalize(&self, name: &str) -> String {
        if self.ignore_case {
            name.to_lowercase()
        } else {
            name.to_owned()
        }
    }

    pub(super) fn contains_or_has_descendant(&self, name: &str) -> bool {
        let name = self.normalize(name);
        self.names
            .iter()
            .map(|name| self.normalize(name))
            .any(|existing| {
                existing == name
                    || existing
                        .strip_prefix(&name)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
    }

    fn blocks_namespace(&self, name: &str) -> bool {
        let name = self.normalize(name);
        self.names
            .iter()
            .map(|name| self.normalize(name))
            .any(|existing| {
                name.strip_prefix(&existing)
                    .is_some_and(|rest| rest.starts_with('/'))
            })
    }
}
