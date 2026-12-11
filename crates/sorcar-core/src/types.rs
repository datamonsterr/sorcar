//! Domain types: projects and workspaces.
//!
//! Kept deliberately small; RPC, terminal and UI crates build on these. All types serialise with
//! serde using camelCase field names (the JSON-RPC wire format).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Stable project id. Repositories use `repo:<n>`, folder projects `folder:<n>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProjectId(pub String);

/// Stable workspace id, unique across projects.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WorkspaceId(pub String);

/// What a project is backed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    /// A git repository; its workspaces are git worktrees.
    Repo,
    /// A plain folder; it has exactly one workspace, the folder itself.
    Folder,
}

/// A registered repository or folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    /// Stable id.
    pub id: ProjectId,
    /// Display name (defaults to the root folder name).
    pub name: String,
    /// Absolute path of the main worktree (repo) or the folder.
    pub root: PathBuf,
    /// Repository or folder.
    pub kind: ProjectKind,
    /// Default base ref for new worktrees, e.g. `origin/main`. `None` means "look it up".
    pub default_base: Option<String>,
}

/// A place where terminals and agents run: a git worktree or a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    /// Stable id.
    pub id: WorkspaceId,
    /// Owning project.
    pub project_id: ProjectId,
    /// Display name. Follows `branch` unless `name_pinned`.
    pub name: String,
    /// True when the user set the display name explicitly.
    pub name_pinned: bool,
    /// Checked-out branch (short name), `None` when detached or a folder workspace.
    pub branch: Option<String>,
    /// Absolute path of the checkout.
    pub path: PathBuf,
    /// True for the project's main worktree (or the folder of a folder project).
    pub is_main: bool,
    /// True when the checkout folder no longer exists on disk.
    pub missing: bool,
    /// Unread marker (an agent finished while the workspace was not active).
    pub unread: bool,
}
