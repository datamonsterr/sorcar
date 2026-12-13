//! Keymap action handlers, overlay execution, and tab drag-and-drop handlers for [`Shell`].
use gpui::{AppContext as _, Context, Focusable, Window};

use crate::model::files::{collect_files_recursive, rank_quick_open_paths};
use crate::model::keymap::{Action, Keymap, Platform};
use crate::model::layout::{LayoutTabsExt, LayoutTreeExt, SplitDirection, TabKind};
use crate::model::shell::palette::{PaletteItem, search as palette_search};
use crate::views::keys;
use crate::views::palette::{PaletteEvent, PaletteRow};

use super::{OverlayMode, Shell, SidebarPrompt};

impl Shell {
    /// Reports whether the left sidebar is visible.
    pub fn left_sidebar_visible(&self) -> bool {
        self.left_visible
    }

    /// Reports whether the right sidebar is visible.
    pub fn right_sidebar_visible(&self) -> bool {
        self.right_visible
    }

    /// Toggles the left sidebar.
    pub fn toggle_left_sidebar(&mut self) {
        self.left_visible = !self.left_visible;
    }

    /// Toggles the right sidebar.
    pub fn toggle_right_sidebar(&mut self) {
        self.right_visible = !self.right_visible;
    }

    /// Drops a dragged tab onto a target pane's tab bar.
    pub fn drop_tab_on_pane(&mut self, tab_id: &str, target_pane: &str, cx: &mut Context<Self>) {
        let index = self
            .layout
            .panes
            .get(target_pane)
            .map_or(0, |pane| pane.tabs.len());
        if self
            .layout
            .move_tabs(&[(tab_id.to_owned(), target_pane.to_owned(), index)])
            .is_ok()
        {
            self.layout.focused_pane = target_pane.to_owned();
            if let Some(pane) = self.layout.panes.get_mut(target_pane) {
                pane.active_tab = Some(tab_id.to_owned());
            }
            cx.notify();
        }
    }

    /// Drops a dragged tab onto a target pane's edge to create a split pane.
    pub fn drop_tab_on_edge(
        &mut self,
        tab_id: &str,
        target_pane: &str,
        direction: SplitDirection,
        cx: &mut Context<Self>,
    ) {
        let new_pane = self.next_pane_id();
        if self
            .layout
            .move_tab_to_edge(tab_id, target_pane, direction, new_pane)
            .is_some()
        {
            cx.notify();
        }
    }

    /// Activates a specific tab and focuses its pane.
    pub fn activate_tab(&mut self, pane_id: &str, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(pane) = self.layout.panes.get_mut(pane_id)
            && pane.tabs.iter().any(|tab| tab.id == tab_id)
        {
            pane.active_tab = Some(tab_id.to_owned());
            self.layout.focused_pane = pane_id.to_owned();
            cx.notify();
        }
    }

    /// Opens the command palette overlay.
    pub fn open_command_palette(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.open_commands(OverlayMode::CommandPalette, window, cx);
    }

    pub(crate) fn open_tab_menu(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.open_commands(OverlayMode::NewTab, window, cx);
    }

    fn open_commands(
        &mut self,
        mode: OverlayMode,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.quick_open_task = None;
        self.overlay_mode = mode;
        let (title, hint) = if self.overlay_mode == OverlayMode::NewTab {
            ("New Tab", "Choose a tab…")
        } else {
            ("Command Palette", "Type a command or workspace…")
        };
        let rows = self.compute_palette_rows("");
        if let Some(overlay) = self.palette_overlay.clone() {
            overlay.update(cx, |ov, cx| {
                ov.reset(title, hint, rows, cx);
            });
            if let Some(window) = window {
                let handle = overlay.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            } else {
                self.pending_overlay_focus = true;
            }
        }
        cx.notify();
    }

    /// Opens the quick-open file overlay (`Mod+P`).
    pub fn open_quick_open(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.overlay_mode = OverlayMode::QuickOpen;
        self.quick_open_task = None;
        self.quick_open_paths.clear();
        let rows = self.compute_quick_open_rows("");
        if let Some(overlay) = self.palette_overlay.clone() {
            overlay.update(cx, |ov, cx| {
                ov.reset("Go to File", "Search workspace files…", rows, cx);
            });
            if let Some(window) = window {
                let handle = overlay.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            } else {
                self.pending_overlay_focus = true;
            }
        }
        if let Some((root, exclude_prefixes)) = self.quick_open_location() {
            let task = cx.background_spawn(async move {
                let mut files = Vec::new();
                collect_files_recursive(&root, &root, &exclude_prefixes, &mut files);
                files.sort();
                files
            });
            self.quick_open_task = Some(cx.spawn(async move |this, cx| {
                let files = task.await;
                let _ = this.update(cx, |shell, cx| {
                    let Some(overlay) = shell.palette_overlay.clone() else {
                        return;
                    };
                    let query = overlay.read(cx).query().to_owned();
                    shell.quick_open_paths = files;
                    let rows = shell.compute_quick_open_rows(&query);
                    overlay.update(cx, |overlay, cx| overlay.set_rows(rows, cx));
                    cx.notify();
                }); // ignore: the shell was dropped during the background scan
            }));
        }
        cx.notify();
    }

    /// Closes any open modal overlay.
    pub fn close_overlay(&mut self, cx: &mut Context<Self>) {
        self.quick_open_task = None;
        self.overlay_mode = OverlayMode::None;
        cx.notify();
    }

    /// Sets the active overlay query programmatically (useful in tests and automation).
    pub fn set_overlay_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        let query = query.into();
        if let Some(overlay) = self.palette_overlay.clone() {
            overlay.update(cx, |ov, cx| ov.set_query(query, cx));
        }
    }

    /// Submits the currently selected row in the active overlay.
    pub fn submit_overlay(&mut self, cx: &mut Context<Self>) {
        let index = self
            .palette_overlay
            .as_ref()
            .map_or(0, |ov| ov.read(cx).selected_index());
        self.execute_overlay_selection(index, cx);
    }

    pub(crate) fn handle_palette_event(&mut self, event: &PaletteEvent, cx: &mut Context<Self>) {
        match event {
            PaletteEvent::QueryChanged(query) => {
                let rows = match self.overlay_mode {
                    OverlayMode::CommandPalette | OverlayMode::NewTab => {
                        self.compute_palette_rows(query)
                    }
                    OverlayMode::QuickOpen => self.compute_quick_open_rows(query),
                    OverlayMode::None => return,
                };
                if let Some(overlay) = self.palette_overlay.clone() {
                    overlay.update(cx, |ov, cx| ov.set_rows(rows, cx));
                }
                cx.notify();
            }
            PaletteEvent::Submit(index) => {
                self.execute_overlay_selection(*index, cx);
            }
            PaletteEvent::Dismiss => {
                self.close_overlay(cx);
            }
        }
    }

    fn compute_palette_rows(&mut self, query: &str) -> Vec<PaletteRow> {
        let platform = Platform::current();
        let keymap = Keymap::default_for(platform);
        let actions = keys::palette_actions();
        let recent: Vec<_> = self
            .sidebar
            .groups
            .iter()
            .flat_map(|g| g.rows.iter().map(|r| r.workspace.clone()))
            .collect();
        self.palette_items = palette_search(query, &actions, &keymap, platform, &recent);
        if self.overlay_mode == OverlayMode::NewTab {
            self.palette_items.retain(|row| {
                matches!(
                    row,
                    PaletteItem::Command {
                        action: Action::NewTerminal
                            | Action::NewChat
                            | Action::OpenAgents
                            | Action::OpenTimeline
                            | Action::OpenBoard
                            | Action::OpenSettings,
                        ..
                    }
                )
            });
        }
        self.palette_items
            .iter()
            .map(|item| match item {
                PaletteItem::Command { label, chord, .. } => PaletteRow {
                    label: label.clone(),
                    detail: chord.clone(),
                },
                PaletteItem::Workspace { name, .. } => PaletteRow {
                    label: format!("Workspace: {name}"),
                    detail: None,
                },
                PaletteItem::CreateWorkspace(name) => PaletteRow {
                    label: format!("Create workspace \"{name}\""),
                    detail: None,
                },
            })
            .collect()
    }

    fn compute_quick_open_rows(&mut self, query: &str) -> Vec<PaletteRow> {
        let matches = if query.trim().is_empty() {
            self.quick_open_paths.iter().take(50).cloned().collect()
        } else {
            rank_quick_open_paths(query, &self.quick_open_paths, 50)
        };
        self.quick_open_matches = matches;
        self.quick_open_matches
            .iter()
            .map(|path| PaletteRow {
                label: path.clone(),
                detail: None,
            })
            .collect()
    }

    fn execute_overlay_selection(&mut self, index: usize, cx: &mut Context<Self>) {
        let mode = self.overlay_mode;
        self.quick_open_task = None;
        self.overlay_mode = OverlayMode::None;
        match mode {
            OverlayMode::CommandPalette | OverlayMode::NewTab => {
                let Some(item) = self.palette_items.get(index).cloned() else {
                    cx.notify();
                    return;
                };
                match item {
                    PaletteItem::Command { action, .. } => self.run_keymap_action(action, None, cx),
                    PaletteItem::Workspace { id, .. } => self.select_workspace(&id, cx),
                    PaletteItem::CreateWorkspace(name) => {
                        if let Some(project_id) = self
                            .sidebar
                            .groups
                            .first()
                            .map(|group| group.project.id.clone())
                        {
                            self.create_workspace(&project_id, name, cx);
                        }
                    }
                }
            }
            OverlayMode::QuickOpen => {
                if let Some(rel) = self.quick_open_matches.get(index).cloned() {
                    let path = self
                        .active_workspace_root()
                        .map_or_else(|| std::path::PathBuf::from(&rel), |root| root.join(&rel));
                    if let Err(error) = self.open_file(&path, false, cx) {
                        self.inline_message = Some(error.to_string());
                    }
                }
            }
            OverlayMode::None => {}
        }
        cx.notify();
    }

    /// Dispatches a window-free [`Action`] directly on the shell.
    pub fn run_keymap_action(
        &mut self,
        action: Action,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match action {
            Action::NewTerminal => {
                let cwd = self
                    .active_workspace_root()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| ".".to_owned());
                self.open_terminal(cwd, cx);
            }
            Action::CloseTab => {
                if let Some(tab_id) = self.layout.active_tab().map(|tab| tab.id.clone()) {
                    self.close_tab_by_id(&tab_id, false, cx);
                }
            }
            Action::GoToFile => self.open_quick_open(window, cx),
            Action::CommandPalette => {
                if self.overlay_mode == OverlayMode::CommandPalette {
                    self.close_overlay(cx);
                } else {
                    self.open_command_palette(window, cx);
                }
            }
            Action::Save => self.save_active_editor(cx),
            Action::NewWorkspace => {
                let project_id = self
                    .active_workspace()
                    .map(|ws| ws.project_id)
                    .or_else(|| self.sidebar.groups.first().map(|g| g.project.id.clone()));
                if let Some(pid) = project_id {
                    self.open_sidebar_prompt(SidebarPrompt::NewWorkspace(pid), cx);
                } else {
                    self.open_sidebar_prompt(SidebarPrompt::AddProject, cx);
                }
            }
            Action::SelectWorkspace(index) => self.select_workspace_index(index, cx),
            Action::SplitRight => {
                self.split_right();
                cx.notify();
            }
            Action::SplitDown => {
                self.split_down();
                cx.notify();
            }
            Action::FocusNextPane => {
                self.layout.focus_next_pane();
                cx.notify();
            }
            Action::FocusPrevPane => {
                self.layout.focus_prev_pane();
                cx.notify();
            }
            Action::ReopenClosedTab => {
                if let Some(tab_id) = self.layout.reopen_closed_tab() {
                    self.ensure_tab_view(&tab_id, cx);
                    cx.notify();
                }
            }
            Action::ToggleLeftSidebar => {
                self.toggle_left_sidebar();
                cx.notify();
            }
            Action::ToggleRightSidebar => {
                self.toggle_right_sidebar();
                cx.notify();
            }
            Action::NextWorkspace => self.next_workspace(cx),
            Action::PrevWorkspace => self.prev_workspace(cx),
            Action::ZoomIn => {
                self.zoom_scale = (self.zoom_scale + 0.1).min(2.0);
                cx.notify();
            }
            Action::ZoomOut => {
                self.zoom_scale = (self.zoom_scale - 0.1).max(0.6);
                cx.notify();
            }
            Action::ZoomReset => {
                self.zoom_scale = 1.0;
                cx.notify();
            }
            Action::NewChat => self.new_workspace_chat(cx),
            Action::OpenAgents => {
                self.open_tab_of("Agents", TabKind::Agents, cx);
            }
            Action::ToggleAutoTimeline => self.toggle_auto_timeline(cx),
            Action::OpenTimeline => {
                self.open_tab_of("Timeline", TabKind::Timeline { chat: None }, cx);
            }
            Action::OpenSettings => {
                self.open_tab_of("Settings", TabKind::Settings, cx);
            }
            Action::OpenBoard => {
                self.open_board(None, cx);
            }
            Action::Find | Action::Replace | Action::Undo | Action::Redo => {
                // Editor actions are dispatched directly when an EditorView is focused.
                cx.notify();
            }
        }
    }

    pub(crate) fn save_active_editor(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.layout.active_tab().map(|tab| tab.id.clone()) else {
            return;
        };
        if let Some(editor) = self.editors.get(&tab_id).cloned() {
            editor.update(cx, |view, cx| view.save(cx));
            cx.notify();
        }
    }
}

impl Shell {
    fn new_workspace_chat(&mut self, cx: &mut Context<Self>) {
        let cwd = self
            .active_workspace_root()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| ".".to_owned());
        self.open_chat(None, cwd, cx);
    }
}
