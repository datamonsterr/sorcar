use super::*;

impl Shell {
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
        ); // ignore: a missing focused pane makes the split a no-op.
    }

    /// Splits the focused pane downward.
    pub fn split_down(&mut self) {
        let new_id = self.next_pane_id();
        let _ = self.layout.split(
            &self.layout.focused_pane.clone(),
            SplitDirection::Down,
            new_id,
        ); // ignore: a missing focused pane makes the split a no-op.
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
