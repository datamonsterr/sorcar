//! Workspace operations that expose plain core results to views.
use sorcar_core::store::Store;
use sorcar_core::{CoreError, ErrorCode, ProjectKind, WorkspaceId};
use sorcar_git::{
    projects,
    worktree::{self, CreateOptions, RemoveOptions},
};
use std::path::Path;

/// A core error with its stable code and displayable message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceActionError {
    /// Stable core error code.
    pub code: String,
    /// Human readable core error message.
    pub message: String,
}
impl From<CoreError> for WorkspaceActionError {
    fn from(e: CoreError) -> Self {
        Self {
            code: error_code(e.code()).into(),
            message: e.to_string(),
        }
    }
}
fn error_code(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::InvalidArgument => "invalid_argument",
        ErrorCode::NotFound => "not_found",
        ErrorCode::Ambiguous => "ambiguous",
        ErrorCode::Conflict => "conflict",
        ErrorCode::Git => "git",
        ErrorCode::Store => "store",
        ErrorCode::Io => "io",
    }
}
fn convert(e: impl Into<CoreError>) -> WorkspaceActionError {
    e.into().into()
}
/// Store and git backed workspace actions.
pub struct WorkspaceActions<'a> {
    store: &'a Store,
}
impl<'a> WorkspaceActions<'a> {
    /// Creates an action facade.
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }
    /// Lists registered workspaces.
    pub fn list(&self) -> Result<Vec<sorcar_core::Workspace>, WorkspaceActionError> {
        self.store.list_workspaces(None).map_err(convert)
    }
    /// Registers a project path.
    pub fn register_project(
        &self,
        path: &Path,
        kind: ProjectKind,
    ) -> Result<projects::RegisteredProject, WorkspaceActionError> {
        projects::register_project(self.store, path, kind).map_err(convert)
    }
    /// Creates a git worktree then records the resulting workspace.
    pub fn create(
        &self,
        project: &sorcar_core::Project,
        options: CreateOptions,
    ) -> Result<sorcar_core::Workspace, WorkspaceActionError> {
        let created = worktree::create(&project.root, options).map_err(convert)?;
        let id = WorkspaceId(format!("{}:{}", project.id.as_str(), created.branch));
        let ws = sorcar_core::Workspace {
            id,
            project_id: project.id.clone(),
            name: created.branch.clone(),
            name_pinned: false,
            branch: Some(created.branch),
            path: created.path,
            is_main: false,
            missing: false,
            unread: false,
            so_owner: None,
        };
        self.store.upsert_workspace(&ws).map_err(convert)?;
        Ok(ws)
    }
    /// Switches active workspace and clears its unread marker.
    pub fn switch(&self, id: &WorkspaceId) -> Result<(), WorkspaceActionError> {
        self.store.set_active_workspace(Some(id)).map_err(convert)?;
        self.store.set_unread(id, false).map_err(convert)
    }
    /// Removes workspace record and, for repository workspaces, the linked checkout.
    pub fn remove(
        &self,
        id: &WorkspaceId,
        options: RemoveOptions,
    ) -> Result<(), WorkspaceActionError> {
        let ws = self
            .store
            .get_workspace(id)
            .map_err(convert)?
            .ok_or_else(|| WorkspaceActionError {
                code: "NotFound".into(),
                message: format!("workspace {id} not found"),
            })?;
        let project = self
            .store
            .get_project(&ws.project_id)
            .map_err(convert)?
            .ok_or_else(|| WorkspaceActionError {
                code: "NotFound".into(),
                message: "project not found".into(),
            })?;
        if ws.is_main {
            return Err(CoreError::new(
                ErrorCode::Conflict,
                "cannot remove a project's main workspace",
            )
            .into());
        }
        if project.kind == ProjectKind::Repo {
            worktree::remove(&project.root, &ws.path, options).map_err(convert)?;
        }
        self.store.remove_workspace(id).map_err(convert)?;
        Ok(())
    }
}
