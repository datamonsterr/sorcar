//! Workspace sidebar rows and navigation.
use crate::model::keymap::{Action, Chord, Platform};
use sorcar_core::store::Store;
use sorcar_core::{Project, Workspace, WorkspaceId};
use std::collections::BTreeMap;

/// Current agent state for a workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentState {
    /// No active agent status.
    #[default]
    Idle,
    /// Agent is executing.
    Working,
    /// Agent is waiting for input or approval.
    Waiting,
    /// Agent completed successfully.
    Done,
    /// Agent failed.
    Failed,
}
/// Icon state shown beside a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusGlyph {
    /// No status glyph.
    None,
    /// Animated working indicator.
    Spinner,
    /// Waiting question mark.
    Question,
    /// Completion checkmark.
    Done,
    /// Failure indicator.
    Error,
}
/// A displayed workspace row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarRow {
    /// Core workspace record.
    pub workspace: Workspace,
    /// Status icon kind.
    pub status: StatusGlyph,
    /// Whether the row displays an unread dot.
    pub unread: bool,
    /// Whether this workspace is active.
    pub active: bool,
    /// Checked out branch name, when available.
    pub branch: Option<String>,
    /// Whether its checkout is missing.
    pub missing: bool,
}
/// Project group in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarGroup {
    /// Group's project.
    pub project: Project,
    /// Workspaces belonging to the project.
    pub rows: Vec<SidebarRow>,
}
/// Sidebar state and workspace navigation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarModel {
    /// Project groups in display order.
    pub groups: Vec<SidebarGroup>,
    /// Active workspace id.
    pub active: Option<WorkspaceId>,
    /// Agent status for each workspace.
    pub agent_states: BTreeMap<WorkspaceId, AgentState>,
}
impl SidebarModel {
    /// Builds project-grouped rows from core records.
    pub fn new(
        projects: &[Project],
        workspaces: &[Workspace],
        active: Option<WorkspaceId>,
        states: BTreeMap<WorkspaceId, AgentState>,
    ) -> Self {
        let groups = projects
            .iter()
            .map(|project| SidebarGroup {
                project: project.clone(),
                rows: workspaces
                    .iter()
                    .filter(|w| w.project_id == project.id)
                    .map(|w| SidebarRow {
                        workspace: w.clone(),
                        status: match states.get(&w.id).copied().unwrap_or_default() {
                            AgentState::Idle => StatusGlyph::None,
                            AgentState::Working => StatusGlyph::Spinner,
                            AgentState::Waiting => StatusGlyph::Question,
                            AgentState::Done => StatusGlyph::Done,
                            AgentState::Failed => StatusGlyph::Error,
                        },
                        unread: w.unread,
                        active: active.as_ref() == Some(&w.id),
                        branch: w.branch.clone(),
                        missing: w.missing,
                    })
                    .collect(),
            })
            .collect::<Vec<_>>();
        Self {
            groups,
            active,
            agent_states: states,
        }
    }

    /// Adds transient SO workspaces under their matching project or a synthetic SO group.
    pub fn with_so_workspaces(mut self, projects: &[Project], workspaces: &[Workspace]) -> Self {
        for workspace in workspaces {
            let project = projects
                .iter()
                .find(|p| p.id == workspace.project_id)
                .cloned()
                .unwrap_or_else(|| Project {
                    id: workspace.project_id.clone(),
                    name: "SO workers".into(),
                    root: workspace.path.clone(),
                    kind: sorcar_core::ProjectKind::Folder,
                    default_base: None,
                });
            let row = SidebarRow {
                workspace: workspace.clone(),
                status: StatusGlyph::None,
                unread: false,
                active: self.active.as_ref() == Some(&workspace.id),
                branch: workspace.branch.clone(),
                missing: false,
            };
            if let Some(group) = self.groups.iter_mut().find(|g| g.project.id == project.id) {
                group.rows.push(row);
            } else {
                self.groups.push(SidebarGroup {
                    project,
                    rows: vec![row],
                });
            }
        }
        self
    }
    fn ids(&self) -> Vec<WorkspaceId> {
        self.groups
            .iter()
            .flat_map(|g| g.rows.iter().map(|r| r.workspace.id.clone()))
            .collect()
    }
    /// Activates the next workspace, wrapping at either end.
    pub fn next(&mut self, store: &Store) -> sorcar_core::error::Result<Option<WorkspaceId>> {
        self.step(store, 1)
    }
    /// Activates the previous workspace, wrapping at either end.
    pub fn prev(&mut self, store: &Store) -> sorcar_core::error::Result<Option<WorkspaceId>> {
        self.step(store, -1)
    }
    fn step(
        &mut self,
        store: &Store,
        delta: isize,
    ) -> sorcar_core::error::Result<Option<WorkspaceId>> {
        let Some(id) = self.relative_workspace(delta) else {
            return Ok(None);
        };
        self.activate(store, &id)?;
        Ok(Some(id))
    }

    /// A workspace offset in sidebar order, wrapping at either end.
    pub fn relative_workspace(&self, delta: isize) -> Option<WorkspaceId> {
        let ids = self.ids();
        if ids.is_empty() {
            return None;
        }
        let current = self
            .active
            .as_ref()
            .and_then(|id| ids.iter().position(|x| x == id))
            .unwrap_or(0);
        let i = (current as isize + delta).rem_euclid(ids.len() as isize) as usize;
        Some(ids[i].clone())
    }
    /// Activates a workspace by one-based index.
    pub fn select_index(
        &mut self,
        store: &Store,
        index: u8,
    ) -> sorcar_core::error::Result<Option<WorkspaceId>> {
        let Some(id) = self.workspace_at(index) else {
            return Ok(None);
        };
        self.activate(store, &id)?;
        Ok(Some(id))
    }
    /// Workspace at the given keyboard shortcut index.
    pub fn workspace_at(&self, index: u8) -> Option<WorkspaceId> {
        if !(1..=9).contains(&index) {
            return None;
        }
        self.ids().get(index as usize - 1).cloned()
    }

    /// Activates a workspace, persists active state, and clears unread.
    pub fn activate(&mut self, store: &Store, id: &WorkspaceId) -> sorcar_core::error::Result<()> {
        let so_owned = self
            .groups
            .iter()
            .flat_map(|g| &g.rows)
            .any(|row| row.workspace.id == *id && row.workspace.is_so_owned());
        if !so_owned {
            store.set_active_workspace(Some(id))?;
            store.set_unread(id, false)?;
        }
        self.show_active(id);
        Ok(())
    }

    /// Updates the selected row after the runtime switches workspaces.
    pub fn show_active(&mut self, id: &WorkspaceId) {
        self.active = Some(id.clone());
        for group in &mut self.groups {
            for row in &mut group.rows {
                row.active = row.workspace.id == *id;
                if row.active {
                    row.unread = false;
                    row.workspace.unread = false;
                }
            }
        }
    }
    /// Marks an inactive workspace unread after its agent finishes.
    pub fn on_agent_finished(
        &mut self,
        store: &Store,
        id: &WorkspaceId,
    ) -> sorcar_core::error::Result<()> {
        if self.active.as_ref() != Some(id) {
            store.set_unread(id, true)?;
            for row in self
                .groups
                .iter_mut()
                .flat_map(|g| g.rows.iter_mut())
                .filter(|r| r.workspace.id == *id)
            {
                row.unread = true;
                row.workspace.unread = true;
            }
        }
        Ok(())
    }
}
/// Returns the default next-workspace chord for a platform.
pub fn next_workspace_chord(platform: Platform) -> Chord {
    Chord::parse("Mod+Shift+ArrowDown", platform).unwrap_or_else(|_| Chord {
        ctrl: false,
        cmd: false,
        alt: false,
        shift: true,
        key: "Down".into(),
    })
}
/// Confirms a keymap action identifies next workspace.
pub fn next_workspace_action() -> Action {
    Action::NextWorkspace
}
