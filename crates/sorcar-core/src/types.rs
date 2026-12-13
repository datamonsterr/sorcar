//! Domain types: projects, workspaces, and workspace selectors.
//!
//! Kept deliberately small; RPC, terminal and UI crates build on these. All types serialise with
//! serde using camelCase field names (the JSON-RPC wire format).

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{CoreError, ErrorCode, RunId, SoRunId, TaskId, error::Result};

/// Stable project id. Repositories use `repo:<n>`, folder projects `folder:<n>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProjectId(pub String);

impl ProjectId {
    /// Builds a repository project id (`repo:<id>`).
    pub fn repo(id: impl AsRef<str>) -> Self {
        let raw = id.as_ref();
        if raw.starts_with("repo:") {
            Self(raw.to_owned())
        } else {
            Self(format!("repo:{raw}"))
        }
    }

    /// Builds a folder project id (`folder:<id>`).
    pub fn folder(id: impl AsRef<str>) -> Self {
        let raw = id.as_ref();
        if raw.starts_with("folder:") {
            Self(raw.to_owned())
        } else {
            Self(format!("folder:{raw}"))
        }
    }

    /// The raw id string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for ProjectId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<String> for ProjectId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for ProjectId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Stable workspace id, unique across projects.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WorkspaceId(pub String);

impl WorkspaceId {
    /// Builds a folder workspace id (`folder:<id>`).
    pub fn folder(id: impl AsRef<str>) -> Self {
        let raw = id.as_ref();
        if raw.starts_with("folder:") {
            Self(raw.to_owned())
        } else {
            Self(format!("folder:{raw}"))
        }
    }

    /// The raw id string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorkspaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for WorkspaceId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<String> for WorkspaceId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for WorkspaceId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// What a project is backed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    /// A git repository; its workspaces are git worktrees.
    Repo,
    /// A plain folder; it has exactly one workspace, the folder itself.
    Folder,
}

impl ProjectKind {
    /// Wire/storage string for this project kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Repo => "repo",
            Self::Folder => "folder",
        }
    }

    /// Parses a stored kind string (`"repo"` or `"folder"`).
    pub fn parse(raw: &str) -> Result<Self> {
        match raw {
            "repo" => Ok(Self::Repo),
            "folder" => Ok(Self::Folder),
            _ => Err(CoreError::new(
                ErrorCode::Store,
                format!("unknown project kind: {raw}"),
            )),
        }
    }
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
    /// Link to the SO orchestration task that owns this derived workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub so_owner: Option<SoOwner>,
}

impl Workspace {
    /// Whether this workspace is managed by an SO worker.
    pub fn is_so_owned(&self) -> bool {
        self.so_owner.is_some()
    }
}

/// Orchestration link for a transient SO worktree workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoOwner {
    /// Sorcar orchestration run id.
    pub run_id: RunId,
    /// Task id within the orchestration run.
    pub task_id: TaskId,
    /// SO worker run id.
    pub so_run_id: SoRunId,
    /// Reported SO branch, when known.
    pub branch: Option<String>,
}

/// Parsed CLI/RPC selector identifying a workspace (WS-010).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceSelector {
    /// The currently active workspace (`"active"`).
    Active,
    /// The workspace whose path encloses `cwd` (`"current"`).
    Current,
    /// Match by checkout path (`"path:<abs>"`).
    Path(PathBuf),
    /// Match by checked-out branch (`"branch:<name>"`).
    Branch(String),
    /// Match by workspace id (`"id:<id>"`).
    Id(WorkspaceId),
    /// Match by workspace name (`"name:<name>"`).
    Name(String),
    /// Bare selector string matching either workspace id or workspace name.
    Bare(String),
}

impl WorkspaceSelector {
    /// Parses a selector string into a [`WorkspaceSelector`].
    ///
    /// Supported forms:
    /// - `"active"`
    /// - `"current"`
    /// - `"path:<abs>"`
    /// - `"branch:<name>"`
    /// - `"id:<id>"`
    /// - `"name:<name>"`
    /// - bare string (workspace id or name)
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "workspace selector must not be empty",
            ));
        }
        if trimmed == "active" {
            return Ok(Self::Active);
        }
        if trimmed == "current" {
            return Ok(Self::Current);
        }
        if let Some(value) = parse_prefixed(trimmed, "id:")? {
            return Ok(Self::Id(WorkspaceId(value.to_owned())));
        }
        if let Some(value) = parse_prefixed(trimmed, "branch:")? {
            return Ok(Self::Branch(value.to_owned()));
        }
        if let Some(value) = parse_prefixed(trimmed, "name:")? {
            return Ok(Self::Name(value.to_owned()));
        }
        if let Some(rest) = trimmed.strip_prefix("path:") {
            let value = rest.trim();
            if value.is_empty() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "workspace selector 'path:' requires a path",
                ));
            }
            if !Path::new(value).is_absolute() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("workspace selector 'path:' requires an absolute path: {value}"),
                ));
            }
            return Ok(Self::Path(PathBuf::from(value)));
        }
        Ok(Self::Bare(trimmed.to_owned()))
    }
}

fn parse_prefixed<'a>(trimmed: &'a str, prefix: &str) -> Result<Option<&'a str>> {
    let Some(rest) = trimmed.strip_prefix(prefix) else {
        return Ok(None);
    };
    let value = rest.trim();
    if value.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("workspace selector '{prefix}' requires a value"),
        ));
    }
    Ok(Some(value))
}
