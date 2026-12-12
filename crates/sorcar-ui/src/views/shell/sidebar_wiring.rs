//! Workspace sidebar wiring backed by [`SidebarModel`], [`WorkspaceActions`], and [`Store`].
use std::path::{Path, PathBuf};

use gpui::Context;
use sorcar_core::{ProjectId, ProjectKind, Workspace, WorkspaceId};
use sorcar_git::projects::RegisteredProject;
use sorcar_git::worktree::{CreateOptions, RemoveOptions};

use crate::model::shell::sidebar::{AgentState, SidebarModel};
use crate::model::shell::workspace_actions::{WorkspaceActionError, WorkspaceActions};

use super::{Shell, SidebarPrompt};

impl Shell {
    /// Rebuilds [`SidebarModel`] from the attached [`Store`].
    pub fn refresh_sidebar_from_store(&mut self) {
        let (projects, workspaces, active) = if let Some(store) = &self.store {
            (
                store.list_projects().unwrap_or_default(),
                store.list_workspaces(None).unwrap_or_default(),
                store.get_active_workspace_id().ok().flatten(),
            )
        } else {
            (Vec::new(), Vec::new(), None)
        };
        self.sidebar = SidebarModel::new(&projects, &workspaces, active, self.agent_states.clone())
            .with_so_workspaces(&projects, &self.so_workspaces);
    }

    /// Replaces the transient SO workspaces currently shown in the sidebar.
    pub fn set_so_workspaces(&mut self, workspaces: Vec<Workspace>, cx: &mut Context<Self>) {
        self.so_workspaces = workspaces;
        self.refresh_sidebar_from_store();
        cx.notify();
    }

    /// Updates the displayed agent state for a workspace row in the sidebar.
    pub fn set_workspace_agent_state(
        &mut self,
        id: WorkspaceId,
        state: AgentState,
        cx: &mut Context<Self>,
    ) {
        self.agent_states.insert(id, state);
        self.refresh_sidebar_from_store();
        cx.notify();
    }

    /// Activates a workspace in the store and sidebar, saving and restoring layouts.
    pub fn select_workspace(&mut self, id: &WorkspaceId, cx: &mut Context<Self>) {
        if let Some(store) = self.store.clone()
            && let Err(err) = self.sidebar.activate(&store, id)
        {
            self.inline_message = Some(err.to_string());
            cx.notify();
            return;
        }
        self.switch_workspace(id.as_str().to_owned());
        self.sync_source_control(cx);
        cx.notify();
    }

    /// Activates the next workspace in sidebar order (`Mod+Shift+Down`).
    pub fn next_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        if let Ok(Some(next_id)) = self.sidebar.next(&store) {
            self.switch_workspace(next_id.as_str().to_owned());
            self.sync_source_control(cx);
            cx.notify();
        }
    }

    /// Activates the previous workspace in sidebar order (`Mod+Shift+Up`).
    pub fn prev_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        if let Ok(Some(prev_id)) = self.sidebar.prev(&store) {
            self.switch_workspace(prev_id.as_str().to_owned());
            self.sync_source_control(cx);
            cx.notify();
        }
    }

    /// Activates the 1-based workspace index (`Mod+1..9`).
    pub fn select_workspace_index(&mut self, index: u8, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        if let Ok(Some(id)) = self.sidebar.select_index(&store, index) {
            self.switch_workspace(id.as_str().to_owned());
            self.sync_source_control(cx);
            cx.notify();
        }
    }

    /// Registers a project directory (Git repo or folder) via [`WorkspaceActions`].
    pub fn add_project(
        &mut self,
        path: impl AsRef<Path>,
        kind: ProjectKind,
        cx: &mut Context<Self>,
    ) -> Result<RegisteredProject, WorkspaceActionError> {
        let store = self.store.clone().ok_or_else(|| WorkspaceActionError {
            code: "store".into(),
            message: "no store attached".into(),
        })?;
        let registered = WorkspaceActions::new(&store).register_project(path.as_ref(), kind)?;
        self.refresh_sidebar_from_store();
        if self.sidebar.active.is_none()
            && let Some(first) = registered.workspaces.first()
        {
            self.select_workspace(&first.id, cx);
        } else {
            cx.notify();
        }
        Ok(registered)
    }

    /// Creates a new git worktree workspace under `project_id` via [`WorkspaceActions`].
    pub fn create_workspace(
        &mut self,
        project_id: &ProjectId,
        name: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Result<Workspace, WorkspaceActionError> {
        let store = self.store.clone().ok_or_else(|| WorkspaceActionError {
            code: "store".into(),
            message: "no store attached".into(),
        })?;
        let project = store
            .get_project(project_id)
            .map_err(WorkspaceActionError::from)?
            .ok_or_else(|| WorkspaceActionError {
                code: "not_found".into(),
                message: format!("project {} not found", project_id.as_str()),
            })?;
        let name = name.into();
        let options = CreateOptions {
            name: name.clone(),
            branch: None,
            base: None,
            default_base: project.default_base.clone(),
            branch_prefix: None,
            worktrees_dir: PathBuf::from("../sorcar-worktrees"),
        };
        let created = WorkspaceActions::new(&store).create(&project, options)?;
        self.refresh_sidebar_from_store();
        self.select_workspace(&created.id, cx);
        Ok(created)
    }

    /// Removes a non-main workspace via [`WorkspaceActions`].
    pub fn remove_workspace(
        &mut self,
        id: &WorkspaceId,
        force: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), WorkspaceActionError> {
        if self.so_workspaces.iter().any(|ws| ws.id == *id) {
            return Err(WorkspaceActionError {
                code: "conflict".into(),
                message: "SO-owned workspaces are read-only".into(),
            });
        }
        let store = self.store.clone().ok_or_else(|| WorkspaceActionError {
            code: "store".into(),
            message: "no store attached".into(),
        })?;
        let was_active = self.sidebar.active.as_ref() == Some(id);
        WorkspaceActions::new(&store).remove(
            id,
            RemoveOptions {
                force,
                delete_branch: false,
                base_branch: None,
            },
        )?;
        self.refresh_sidebar_from_store();
        if was_active {
            if let Some(fallback) = self
                .sidebar
                .groups
                .iter()
                .flat_map(|g| g.rows.iter())
                .next()
                .map(|r| r.workspace.id.clone())
            {
                self.select_workspace(&fallback, cx);
            } else {
                self.workspace_id = "default".into();
                self.explorer_entries.clear();
                self.source_control = None;
                self.source_control_sub = None;
            }
        }
        cx.notify();
        Ok(())
    }

    /// Opens an inline sidebar prompt (Add Project, New Workspace, Remove confirm, Rename/New file).
    pub(crate) fn open_sidebar_prompt(&mut self, prompt: SidebarPrompt, cx: &mut Context<Self>) {
        let (initial, placeholder) = match &prompt {
            SidebarPrompt::AddProject => (String::new(), "/path/to/repo".to_owned()),
            SidebarPrompt::NewWorkspace(_) => (String::new(), "feature-name".to_owned()),
            SidebarPrompt::RenameFile(path) => (
                path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_owned(),
                "new-name.rs".to_owned(),
            ),
            SidebarPrompt::NewFile => (String::new(), "src/new_file.rs".to_owned()),
            SidebarPrompt::ConfirmRemoveWorkspace(_) | SidebarPrompt::None => {
                (String::new(), String::new())
            }
        };
        if let Some(input) = self.prompt_input.clone() {
            input.update(cx, |inp, cx| inp.reset(initial, placeholder, cx));
            self.pending_prompt_focus = !matches!(
                prompt,
                SidebarPrompt::None | SidebarPrompt::ConfirmRemoveWorkspace(_)
            );
        }
        self.sidebar_prompt = prompt;
        cx.notify();
    }

    pub(crate) fn dismiss_sidebar_prompt(&mut self, cx: &mut Context<Self>) {
        self.sidebar_prompt = SidebarPrompt::None;
        self.pending_prompt_focus = false;
        cx.notify();
    }

    pub(crate) fn submit_sidebar_prompt(&mut self, cx: &mut Context<Self>) {
        let value = self
            .prompt_input
            .as_ref()
            .map(|inp| inp.read(cx).text().trim().to_owned())
            .unwrap_or_default();
        let prompt = std::mem::take(&mut self.sidebar_prompt);
        self.pending_prompt_focus = false;

        if value.is_empty() {
            cx.notify();
            return;
        }

        let result: Result<(), String> = match prompt {
            SidebarPrompt::AddProject => {
                let path = PathBuf::from(&value);
                let kind = if path.join(".git").exists() {
                    ProjectKind::Repo
                } else {
                    ProjectKind::Folder
                };
                self.add_project(&path, kind, cx)
                    .map(|_| ())
                    .map_err(|e| e.message)
            }
            SidebarPrompt::NewWorkspace(project_id) => self
                .create_workspace(&project_id, value, cx)
                .map(|_| ())
                .map_err(|e| e.message),
            SidebarPrompt::RenameFile(from) => {
                let target = from.with_file_name(&value);
                self.rename_file(&from, &target, cx).map(|_| ())
            }
            SidebarPrompt::NewFile => self.create_file(&value, cx).map(|_| ()),
            SidebarPrompt::None | SidebarPrompt::ConfirmRemoveWorkspace(_) => Ok(()),
        };
        if let Err(err) = result {
            self.inline_message = Some(err);
        }
        cx.notify();
    }
}
