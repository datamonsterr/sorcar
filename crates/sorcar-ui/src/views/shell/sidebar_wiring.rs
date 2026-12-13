//! Workspace sidebar wiring backed by [`SidebarModel`], [`WorkspaceActions`], and [`Store`].
use std::path::PathBuf;

use gpui::{AppContext as _, Context};
use serde_json::{Value, json};
use sorcar_core::{ProjectId, Workspace, WorkspaceId};

use crate::model::bridge::BridgeError;
use crate::model::shell::sidebar::{AgentState, SidebarModel};

use super::{Shell, SidebarPrompt};

impl Shell {
    /// Rebuilds sidebar rows from the profile store.
    pub fn refresh_sidebar_from_store(&mut self) {
        let snapshot = self.store.as_ref().map(|store| {
            Ok::<_, sorcar_core::CoreError>((
                store.list_projects()?,
                store.list_workspaces(None)?,
                store.get_active_workspace_id()?,
            ))
        });
        let (projects, workspaces, mut active) = match snapshot {
            Some(Ok(snapshot)) => snapshot,
            Some(Err(error)) => {
                self.inline_message = Some(error.to_string());
                return;
            }
            None => (Vec::new(), Vec::new(), None),
        };
        if let Some(workspace) = self
            .so_workspaces
            .iter()
            .find(|workspace| workspace.id.as_str() == self.workspace_id)
        {
            active = Some(workspace.id.clone());
        }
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

    /// Activates a workspace and restores its pane layout.
    pub fn select_workspace(&mut self, id: &WorkspaceId, cx: &mut Context<Self>) {
        if self.so_workspaces.iter().any(|ws| ws.id == *id) {
            if !self.workspace_pending {
                self.show_workspace(id, cx);
            }
            return;
        }
        let id = id.clone();
        self.workspace_command(
            "workspace.switch",
            json!({ "workspace": format!("id:{id}") }),
            move |shell, _, cx| shell.show_workspace(&id, cx),
            cx,
        );
    }

    fn show_workspace(&mut self, id: &WorkspaceId, cx: &mut Context<Self>) {
        self.sidebar.show_active(id);
        if self.workspace_id != id.as_str() {
            self.switch_workspace(id.as_str().to_owned());
        }
        self.refresh_explorer_in(cx);
        self.sync_source_control(cx);
        cx.notify();
    }

    /// Activates the next workspace in sidebar order (`Mod+Shift+Down`).
    pub fn next_workspace(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.sidebar.relative_workspace(1) {
            self.select_workspace(&id, cx);
        }
    }

    /// Activates the previous workspace in sidebar order (`Mod+Shift+Up`).
    pub fn prev_workspace(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.sidebar.relative_workspace(-1) {
            self.select_workspace(&id, cx);
        }
    }

    /// Activates the 1-based workspace index (`Mod+1..9`).
    pub fn select_workspace_index(&mut self, index: u8, cx: &mut Context<Self>) {
        if let Some(id) = self.sidebar.workspace_at(index) {
            self.select_workspace(&id, cx);
        }
    }

    /// Registers a project directory and selects its first workspace if none was selected.
    pub fn add_project(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.workspace_command(
            "project.add",
            json!({ "path": path, "kind": "auto" }),
            |shell, value, cx| {
                shell.refresh_sidebar_from_store();
                if shell.sidebar.active.is_none()
                    && let Some(workspace) = value["workspaces"].get(0)
                {
                    shell.select_workspace_reply(workspace, false, cx);
                }
            },
            cx,
        );
    }

    /// Creates a worktree, selects it, and opens its initial terminal.
    pub fn create_workspace(
        &mut self,
        project_id: &ProjectId,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.workspace_command(
            "workspace.create",
            json!({ "project": project_id, "name": name, "adjacent": true }),
            |shell, value, cx| {
                shell.refresh_sidebar_from_store();
                shell.select_workspace_reply(&value, true, cx);
            },
            cx,
        );
    }

    fn select_workspace_reply(&mut self, value: &Value, terminal: bool, cx: &mut Context<Self>) {
        let Some(id) = value["id"].as_str().map(|id| WorkspaceId(id.to_owned())) else {
            self.inline_message = Some("Runtime response did not include a workspace ID".into());
            return;
        };
        self.workspace_command(
            "workspace.switch",
            json!({ "workspace": format!("id:{id}") }),
            move |shell, _, cx| {
                shell.show_workspace(&id, cx);
                if terminal && let Some(root) = shell.active_workspace_root() {
                    shell.open_terminal(root.to_string_lossy().into_owned(), cx);
                }
            },
            cx,
        );
    }

    /// Removes a non-main workspace through the runtime.
    pub fn remove_workspace(
        &mut self,
        id: &WorkspaceId,
        force: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), BridgeError> {
        if self.so_workspaces.iter().any(|ws| ws.id == *id) {
            let error = BridgeError::new(-32009, "SO-owned workspaces are read-only");
            self.inline_message = Some(error.to_string());
            cx.notify();
            return Err(error);
        }
        let removed = id.clone();
        self.workspace_command(
            "workspace.rm",
            json!({ "workspace": format!("id:{id}"), "force": force }),
            move |shell, _, cx| {
                shell.refresh_sidebar_from_store();
                if shell.workspace_id == removed.as_str() {
                    if let Some(fallback) = shell.sidebar.workspace_at(1) {
                        shell.select_workspace(&fallback, cx);
                    } else {
                        shell.switch_workspace("default");
                        shell.refresh_explorer_in(cx);
                        shell.sync_source_control(cx);
                    }
                }
            },
            cx,
        );
        Ok(())
    }

    fn workspace_command(
        &mut self,
        method: &'static str,
        params: Value,
        on_success: impl FnOnce(&mut Shell, Value, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.workspace_pending {
            return;
        }
        let Some(bridge) = self.bridge.clone() else {
            self.inline_message = Some("Workspace runtime unavailable".into());
            cx.notify();
            return;
        };
        self.workspace_pending = true;
        self.inline_message = None;
        let task = cx.background_spawn(async move { bridge.call(method, params) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |shell, cx| {
                shell.workspace_pending = false;
                match result {
                    Ok(value) => on_success(shell, value, cx),
                    Err(error) => shell.inline_message = Some(error.to_string()),
                }
                cx.notify();
            }); // ignore: shell window closed before the background command completed
        })
        .detach();
        cx.notify();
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

        let result = match prompt {
            SidebarPrompt::AddProject => {
                self.add_project(PathBuf::from(value), cx);
                Ok(())
            }
            SidebarPrompt::NewWorkspace(project_id) => {
                self.create_workspace(&project_id, value, cx);
                Ok(())
            }
            SidebarPrompt::RenameFile(from) => {
                let target = from.with_file_name(&value);
                self.rename_file(&from, &target, cx).map(|_| ())
            }
            SidebarPrompt::NewFile => self.create_file(&value, cx).map(|_| ()),
            SidebarPrompt::None | SidebarPrompt::ConfirmRemoveWorkspace(_) => Ok(()),
        };
        if let Err(err) = result {
            self.inline_message = Some(err.to_string());
        }
        cx.notify();
    }
}
