//! Main application shell view.
mod actions;
mod agents_wiring;
mod content;
mod git_ops;
pub(crate) mod prompt_input;
mod render;
mod sidebar_wiring;
mod terminals;

#[cfg(test)]
mod terminals_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_agents;
#[cfg(all(test, unix))]
mod tests_chat_journey;
#[cfg(test)]
mod tests_content;
#[cfg(test)]
mod tests_journeys;
#[cfg(test)]
mod tests_quality;
#[cfg(test)]
mod tests_theme;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, Subscription, Window, div, prelude::*,
};
use sorcar_core::store::Store;
use sorcar_core::{ProjectId, Workspace, WorkspaceId};

use crate::model::bridge::SharedBridge;
use crate::model::files::{OsTrash, TrashBackend, TreeEntry};
use crate::model::layout::{
    Layout, LayoutTreeExt, SplitDirection, Tab, TabId, TabKind, WorkspaceLayouts,
};
use crate::model::shell::palette::PaletteItem;
use crate::model::shell::sidebar::{AgentState, SidebarModel};
use crate::model::shell::theme::{Appearance, Palette, ThemeMode, resolve as resolve_theme};
use crate::model::shell::toasts::Toasts;
use crate::views::board::BoardView;
use crate::views::chat::ChatView;
use crate::views::diff::DiffView;
use crate::views::editor::EditorView;
use crate::views::palette::{PaletteEvent, PaletteOverlay};
use crate::views::source_control::SourceControlPanel;
use crate::views::status_bar::{SETTINGS_KEY, StatusBarState};
use crate::views::terminal_slot::TerminalPane;

use prompt_input::{InlineTextInput, PromptInputEvent};

/// Content renderer registered for a tab kind.
pub trait TabContent: 'static {
    /// Renders one tab's content.
    fn render_tab(&mut self, tab: &Tab, window: &mut Window, cx: &mut Context<Shell>)
    -> AnyElement;
}

/// Content renderer for the right sidebar.
pub trait RightSidebarContent: 'static {
    /// Renders the selected right sidebar tab.
    fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement;
}

/// Factory that creates a terminal surface for a terminal tab.
pub type TerminalSurfaceFactory =
    Arc<dyn Fn(&Tab) -> Box<dyn crate::views::terminal_slot::TerminalSurface> + Send + Sync>;

/// Active tab displayed inside the right sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RightSidebarTab {
    /// Workspace file explorer.
    #[default]
    Explorer,
    /// Workspace Git source control panel.
    SourceControl,
}

/// Active modal overlay rendered above the pane area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverlayMode {
    /// No overlay visible.
    #[default]
    None,
    /// Command and workspace palette (`Mod+K`).
    CommandPalette,
    /// Fuzzy file quick open (`Mod+P`).
    QuickOpen,
}

/// Inline prompt state inside the left or right sidebar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SidebarPrompt {
    /// No inline prompt open.
    #[default]
    None,
    /// Inputting a path to register a project.
    AddProject,
    /// Inputting a name for a new git worktree workspace under a project.
    NewWorkspace(ProjectId),
    /// Confirming removal of a non-main workspace.
    ConfirmRemoveWorkspace(WorkspaceId),
    /// Inputting a new filename for an explorer rename.
    RenameFile(PathBuf),
    /// Inputting a workspace-relative path for a new file.
    NewFile,
}

pub(crate) fn tab_kind_key(kind: &TabKind) -> &'static str {
    match kind {
        TabKind::Terminal { .. } => "terminal",
        TabKind::Editor { .. } => "editor",
        TabKind::Diff { .. } => "diff",
        TabKind::SourceControl => "source_control",
        TabKind::Chat { .. } => "chat",
        TabKind::Board { .. } => "board",
        TabKind::Placeholder => "placeholder",
    }
}

struct WorkspaceReads {
    source_control: Option<Entity<SourceControlPanel>>,
    source_control_workspace: Option<WorkspaceId>,
    source_control_subscription: Option<Subscription>,
    source_control_dirty: bool,
    explorer_entries: Vec<TreeEntry>,
    explorer_task: Option<gpui::Task<()>>,
    #[cfg(test)]
    test_git_ops: Option<Arc<dyn crate::model::source_control::GitOps>>,
}

/// GPUI application shell containing sidebars, nested panes, content views, and overlays.
pub struct Shell {
    /// Current workspace pane layout.
    pub layout: Layout,
    pub(crate) left_visible: bool,
    pub(crate) right_visible: bool,
    pub(crate) right_sidebar_tab: RightSidebarTab,
    pub(crate) tab_labels: BTreeMap<String, String>,
    pub(crate) tab_contents: BTreeMap<String, Box<dyn TabContent>>,
    pub(crate) right_sidebar_content: Option<Box<dyn RightSidebarContent>>,
    pub(crate) terminal_factory: Option<TerminalSurfaceFactory>,
    pub(crate) trash_backend: Box<dyn TrashBackend>,
    pub(crate) focus_handle: Option<FocusHandle>,
    pub(crate) workspace_layouts: WorkspaceLayouts,
    pub(crate) workspace_id: String,
    pub(crate) store: Option<Rc<Store>>,
    pub(crate) sidebar: SidebarModel,
    pub(crate) workspace_pending: bool,
    pub(crate) status_bar: StatusBarState,
    pub(crate) so_workspaces: Vec<Workspace>,
    pub(crate) agent_states: BTreeMap<WorkspaceId, AgentState>,
    pub(crate) sidebar_prompt: SidebarPrompt,
    pub(crate) prompt_input: Option<Entity<InlineTextInput>>,
    pub(crate) overlay_mode: OverlayMode,
    pub(crate) palette_overlay: Option<Entity<PaletteOverlay>>,
    pub(crate) palette_items: Vec<PaletteItem>,
    pub(crate) quick_open_paths: Vec<String>,
    pub(crate) quick_open_matches: Vec<String>,
    pub(crate) editors: BTreeMap<TabId, Entity<EditorView>>,
    pub(crate) editor_placeholders: BTreeMap<TabId, String>,
    pub(crate) diffs: BTreeMap<TabId, Entity<DiffView>>,
    pub(crate) terminals: BTreeMap<TabId, Entity<TerminalPane>>,
    pub(crate) bridge: Option<SharedBridge>,
    pub(crate) chats: BTreeMap<TabId, Entity<ChatView>>,
    pub(crate) boards: BTreeMap<TabId, Entity<BoardView>>,
    workspace_reads: WorkspaceReads,
    quick_open_task: Option<gpui::Task<()>>,
    pub(crate) inline_message: Option<String>,
    pub(crate) notice: Option<String>,
    pub(crate) toasts: Toasts,
    pub(crate) zoom_scale: f32,
    pub(crate) next_tab_seq: u64,
    pub(crate) next_pane_seq: u64,
    pub(crate) theme: Palette,
    pub(crate) pending_overlay_focus: bool,
    pub(crate) pending_prompt_focus: bool,
    pub(crate) _overlay_sub: Option<Subscription>,
    pub(crate) _prompt_sub: Option<Subscription>,
}

impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}

impl Shell {
    /// Creates a shell with one pane and the standard sidebars.
    pub fn new() -> Self {
        Self {
            layout: Layout::new("pane-1"),
            left_visible: true,
            right_visible: true,
            right_sidebar_tab: RightSidebarTab::Explorer,
            tab_labels: BTreeMap::new(),
            tab_contents: BTreeMap::new(),
            right_sidebar_content: None,
            terminal_factory: None,
            trash_backend: Box::new(OsTrash),
            focus_handle: None,
            workspace_layouts: WorkspaceLayouts::default(),
            workspace_id: "default".into(),
            store: None,
            sidebar: SidebarModel::default(),
            workspace_pending: false,
            status_bar: StatusBarState::default(),
            so_workspaces: Vec::new(),
            agent_states: BTreeMap::new(),
            sidebar_prompt: SidebarPrompt::None,
            prompt_input: None,
            overlay_mode: OverlayMode::None,
            palette_overlay: None,
            palette_items: Vec::new(),
            quick_open_paths: Vec::new(),
            quick_open_matches: Vec::new(),
            editors: BTreeMap::new(),
            editor_placeholders: BTreeMap::new(),
            diffs: BTreeMap::new(),
            terminals: BTreeMap::new(),
            bridge: None,
            chats: BTreeMap::new(),
            boards: BTreeMap::new(),
            workspace_reads: WorkspaceReads {
                source_control: None,
                source_control_workspace: None,
                source_control_subscription: None,
                source_control_dirty: false,
                explorer_entries: Vec::new(),
                explorer_task: None,
                #[cfg(test)]
                test_git_ops: None,
            },
            quick_open_task: None,
            inline_message: None,
            notice: None,
            toasts: Toasts::default(),
            zoom_scale: 1.0,
            next_tab_seq: 1,
            next_pane_seq: 2,
            theme: resolve_theme(ThemeMode::Dark, Appearance::Dark),
            pending_overlay_focus: false,
            pending_prompt_focus: false,
            _overlay_sub: None,
            _prompt_sub: None,
        }
    }

    /// Creates a shell with a GPUI focus handle and interactive child overlay/input entities.
    pub fn new_in(cx: &mut Context<Self>) -> Self {
        let mut shell = Self::new();
        shell.focus_handle = Some(cx.focus_handle());
        cx.observe_global::<ThemeMode>(|_, cx| cx.notify()).detach();

        let theme = shell.theme.clone();
        let overlay = cx.new(|cx| PaletteOverlay::new(theme, cx));
        let overlay_sub = cx.subscribe(&overlay, |this, _, event: &PaletteEvent, cx| {
            this.handle_palette_event(event, cx);
        });
        shell.palette_overlay = Some(overlay);
        shell._overlay_sub = Some(overlay_sub);

        let prompt_input = cx.new(|cx| InlineTextInput::new("sidebar-inline-input", cx));
        let prompt_sub =
            cx.subscribe(
                &prompt_input,
                |this, _, event: &PromptInputEvent, cx| match event {
                    PromptInputEvent::Submit(_) => this.submit_sidebar_prompt(cx),
                    PromptInputEvent::Dismiss => this.dismiss_sidebar_prompt(cx),
                    PromptInputEvent::Changed(_) => {}
                },
            );
        shell.prompt_input = Some(prompt_input);
        shell._prompt_sub = Some(prompt_sub);

        shell
    }

    /// Attaches the profile Store used to restore and persist workspace layouts and sidebar state.
    pub fn attach_store(&mut self, store: Rc<Store>) {
        if let Ok(Some(layouts)) = WorkspaceLayouts::restore(&store, "ui.workspace_layouts") {
            self.workspace_layouts = layouts;
        }
        match store.get_app_state_json(SETTINGS_KEY) {
            Ok(Some(hidden)) => self.status_bar.hidden = hidden,
            Ok(None) => self.status_bar.hidden.clear(),
            Err(error) => self.inline_message = Some(error.to_string()),
        }
        self.store = Some(store);
        self.refresh_sidebar_from_store();
        if let Some(active) = self.sidebar.active.clone() {
            self.workspace_id = active.as_str().to_owned();
            if let Some(layout) = self.workspace_layouts.layouts.get(&self.workspace_id) {
                self.layout = layout.clone();
            }
        } else if let Some(first) = self
            .sidebar
            .groups
            .iter()
            .flat_map(|g| g.rows.iter())
            .next()
            .map(|r| r.workspace.id.clone())
        {
            self.sidebar.show_active(&first);
            self.workspace_id = first.as_str().to_owned();
            if let Some(layout) = self.workspace_layouts.layouts.get(&self.workspace_id) {
                self.layout = layout.clone();
            }
        } else if let Some(active) = self.workspace_layouts.active_workspace.clone() {
            self.workspace_id = active.clone();
            if let Some(layout) = self.workspace_layouts.layouts.get(&active) {
                self.layout = layout.clone();
            }
        }
        self.workspace_reads.explorer_entries.clear();
        self.workspace_reads.explorer_task = None;
        self.workspace_reads.source_control_dirty = true;
    }

    /// Attaches the profile Store and immediately initializes GPUI content views.
    pub fn attach_store_in(&mut self, store: Rc<Store>, cx: &mut Context<Self>) {
        let select_first = match store.get_active_workspace_id() {
            Ok(None) => true,
            Ok(Some(_)) => false,
            Err(error) => {
                self.inline_message = Some(error.to_string());
                false
            }
        };
        self.attach_store(store);
        self.refresh_explorer_in(cx);
        self.sync_source_control(cx);
        if select_first
            && self.bridge.is_some()
            && let Some(id) = self.sidebar.active.clone()
        {
            self.select_workspace(&id, cx);
        }
        if let Some(tab) = self.layout.active_tab().cloned() {
            self.ensure_tab_view(&tab.id, cx);
        }
        cx.notify();
    }

    /// Replaces the trash backend used by explorer file deletions (e.g. fake backend in tests).
    pub fn set_trash_backend(&mut self, backend: Box<dyn TrashBackend>) {
        self.trash_backend = backend;
    }

    /// Sets a visible top-level notice banner (for example when `sorcar-ptyd` cannot start).
    pub fn set_notice(&mut self, message: impl Into<String>) {
        self.notice = Some(message.into());
    }

    /// Returns the active top-level notice, if any.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Returns the latest inline message (such as a dirty-close refusal code).
    pub fn inline_message(&self) -> Option<&str> {
        self.inline_message.as_deref()
    }

    /// Clears the inline message banner.
    pub fn clear_inline_message(&mut self) {
        self.inline_message = None;
    }

    /// Persists the active workspace layout into the attached profile store.
    pub(crate) fn persist_workspace_layouts(&mut self) {
        if self.workspace_id.is_empty() {
            return;
        }
        self.workspace_layouts
            .save_active(self.workspace_id.clone(), self.layout.clone());
        if let Some(store) = &self.store
            && let Err(error) = self
                .workspace_layouts
                .persist(store, "ui.workspace_layouts")
        {
            self.inline_message = Some(error.to_string());
        }
    }

    /// Updates a chat tab's associated `chat_id` and persists the workspace layout.
    pub(crate) fn set_chat_tab_id(
        &mut self,
        tab_id: &str,
        chat_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for pane in self.layout.panes.values_mut() {
            if let Some(tab) = pane.tabs.iter_mut().find(|t| t.id == tab_id)
                && let TabKind::Chat { chat_id: slot, .. } = &mut tab.kind
            {
                *slot = chat_id.clone();
                if chat_id.is_none() {
                    tab.title = "Chat".to_owned();
                }
                changed = true;
                break;
            }
        }
        if changed {
            self.persist_workspace_layouts();
            cx.notify();
        }
    }

    /// Updates a chat tab's title and persists the workspace layout.
    pub(crate) fn set_chat_tab_title(
        &mut self,
        tab_id: &str,
        title: String,
        cx: &mut Context<Self>,
    ) {
        if title.trim().is_empty() {
            return;
        }
        let mut changed = false;
        for pane in self.layout.panes.values_mut() {
            if let Some(tab) = pane.tabs.iter_mut().find(|t| t.id == tab_id)
                && matches!(tab.kind, TabKind::Chat { .. })
                && tab.title != title
            {
                tab.title = title;
                changed = true;
                break;
            }
        }
        if changed {
            self.persist_workspace_layouts();
            cx.notify();
        }
    }

    /// Switches workspace by string identifier and restores its saved pane layout.
    pub fn switch_workspace(&mut self, workspace: impl Into<String>) {
        let workspace = workspace.into();
        self.workspace_layouts
            .save_active(self.workspace_id.clone(), self.layout.clone());
        self.layout = self
            .workspace_layouts
            .switch_to(&workspace)
            .cloned()
            .unwrap_or_else(|| Layout::new("pane-1"));
        self.workspace_id = workspace;
        if self.overlay_mode == OverlayMode::QuickOpen {
            self.quick_open_task = None;
            self.overlay_mode = OverlayMode::None;
        }
        if let Some(store) = &self.store
            && let Err(error) = self
                .workspace_layouts
                .persist(store, "ui.workspace_layouts")
        {
            self.inline_message = Some(error.to_string());
        }
        self.workspace_reads.explorer_entries.clear();
        self.workspace_reads.explorer_task = None;
        self.workspace_reads.source_control_dirty = true;
    }

    /// Registers a display title for a tab kind.
    pub fn register_tab_label(&mut self, kind: impl Into<String>, label: impl Into<String>) {
        self.tab_labels.insert(kind.into(), label.into());
    }

    /// Registers a custom renderer for the requested tab kind (`terminal`, `editor`, `diff`, or `source_control`).
    pub fn register_tab_content(&mut self, kind: impl Into<String>, content: impl TabContent) {
        self.tab_contents.insert(kind.into(), Box::new(content));
    }

    /// Attaches custom content to the right sidebar.
    pub fn attach_right_sidebar_content(&mut self, content: impl RightSidebarContent) {
        self.right_sidebar_content = Some(Box::new(content));
    }

    /// Installs the factory used to create terminal surfaces for terminal tabs.
    pub fn set_terminal_surface_factory(&mut self, factory: TerminalSurfaceFactory) {
        self.terminal_factory = Some(factory);
    }

    /// Creates a terminal surface for a tab using the installed factory.
    pub fn make_terminal_surface(
        &self,
        tab: &Tab,
    ) -> Option<Box<dyn crate::views::terminal_slot::TerminalSurface>> {
        self.terminal_factory.as_ref().map(|factory| factory(tab))
    }

    /// Returns the currently selected right sidebar tab.
    pub fn right_sidebar_tab(&self) -> RightSidebarTab {
        self.right_sidebar_tab
    }

    /// Switches the right sidebar between Explorer and Source Control.
    pub fn set_right_sidebar_tab(&mut self, tab: RightSidebarTab, cx: &mut Context<Self>) {
        let changed = self.right_sidebar_tab != tab;
        self.right_sidebar_tab = tab;
        if tab == RightSidebarTab::SourceControl
            && (changed || self.workspace_reads.source_control_dirty)
        {
            self.sync_source_control(cx);
        }
        cx.notify();
    }

    /// Returns the active UI zoom scale (`1.0` = 100%).
    pub fn zoom_scale(&self) -> f32 {
        self.zoom_scale
    }

    /// Returns the current workspace sidebar model.
    pub fn sidebar_model(&self) -> &SidebarModel {
        &self.sidebar
    }

    /// Returns the active workspace identifier string.
    pub fn active_workspace_id(&self) -> &str {
        &self.workspace_id
    }

    /// Returns the active core [`Workspace`] record if a store is attached.
    pub fn active_workspace(&self) -> Option<Workspace> {
        let active = self.sidebar.active.as_ref()?;
        self.sidebar
            .groups
            .iter()
            .flat_map(|g| g.rows.iter())
            .find(|r| &r.workspace.id == active)
            .map(|r| r.workspace.clone())
    }

    /// Returns the active workspace root directory on disk, if any.
    pub fn active_workspace_root(&self) -> Option<PathBuf> {
        self.active_workspace().map(|ws| ws.path)
    }

    /// Returns the active explorer file listing.
    pub fn explorer_entries(&self) -> &[TreeEntry] {
        &self.workspace_reads.explorer_entries
    }

    /// Returns the active source control panel entity, if the active workspace is a Git repo.
    pub fn source_control_panel(&self) -> Option<&Entity<SourceControlPanel>> {
        self.workspace_reads.source_control.as_ref()
    }

    /// Returns the live [`EditorView`] entity for a tab id, if open.
    pub fn editor_view(&self, tab_id: &str) -> Option<&Entity<EditorView>> {
        self.editors.get(tab_id)
    }

    /// Returns the live [`DiffView`] entity for a tab id, if open.
    pub fn diff_view(&self, tab_id: &str) -> Option<&Entity<DiffView>> {
        self.diffs.get(tab_id)
    }

    /// Returns the live [`TerminalPane`] entity for a tab id, if open.
    pub fn terminal_pane(&self, tab_id: &str) -> Option<&Entity<TerminalPane>> {
        self.terminals.get(tab_id)
    }

    /// Returns the active modal overlay mode.
    pub fn overlay_mode(&self) -> OverlayMode {
        self.overlay_mode
    }

    /// Returns the interactive overlay entity, if created in a GPUI context.
    pub fn palette_overlay(&self) -> Option<&Entity<PaletteOverlay>> {
        self.palette_overlay.as_ref()
    }

    /// Returns the active sidebar inline prompt state.
    pub fn sidebar_prompt(&self) -> &SidebarPrompt {
        &self.sidebar_prompt
    }

    /// Renders the sidebar inline prompt text input.
    pub(crate) fn render_prompt_input(&self) -> AnyElement {
        match &self.prompt_input {
            Some(input) => div().child(input.clone()).into_any_element(),
            None => div().into_any_element(),
        }
    }

    /// Adds a terminal tab in the focused pane without requiring a GPUI context.
    pub fn new_terminal(&mut self, cwd: impl Into<String>) -> TabId {
        let id = self.next_tab_id("terminal");
        let number = self.next_tab_seq - 1;
        let tab = Tab {
            id: id.clone(),
            title: format!("Terminal {number}"),
            kind: TabKind::Terminal { cwd: cwd.into() },
        };
        if let Some(pane) = self.layout.panes.get_mut(&self.layout.focused_pane) {
            pane.active_tab = Some(tab.id.clone());
            pane.tabs.push(tab);
        }
        id
    }

    /// Splits the focused pane to the right.
    pub fn split_right(&mut self) {
        let new_id = self.next_pane_id();
        let _ = self.layout.split(
            &self.layout.focused_pane.clone(),
            SplitDirection::Right,
            new_id,
        );
    }

    /// Splits the focused pane downward.
    pub fn split_down(&mut self) {
        let new_id = self.next_pane_id();
        let _ = self.layout.split(
            &self.layout.focused_pane.clone(),
            SplitDirection::Down,
            new_id,
        );
    }

    pub(crate) fn next_tab_id(&mut self, prefix: &str) -> TabId {
        let n = self.next_tab_seq;
        self.next_tab_seq += 1;
        format!("{prefix}-{n}")
    }

    pub(crate) fn next_pane_id(&mut self) -> String {
        loop {
            let candidate = format!("pane-{}", self.next_pane_seq);
            self.next_pane_seq += 1;
            if !self.layout.panes.contains_key(&candidate) {
                return candidate;
            }
        }
    }
}

impl Focusable for Shell {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.focus_handle
            .clone()
            .unwrap_or_else(|| cx.focus_handle())
    }
}
