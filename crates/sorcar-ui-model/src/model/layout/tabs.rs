use super::tree::LayoutTreeExt;
use super::types::*;

/// Tab operations on a pane layout.
pub trait LayoutTabsExt {
    /// Moves a tab into a new split at an edge.
    fn move_tab_to_edge(
        &mut self,
        tab_id: &str,
        target_pane: &str,
        direction: SplitDirection,
        new_pane_id: impl Into<String>,
    ) -> Option<PaneId>;
    /// Opens a tab in a pane.
    fn open_tab(&mut self, pane: &str, tab: Tab) -> bool;
    /// Opens or focuses an editor by path.
    fn open_editor(
        &mut self,
        path: impl Into<String>,
        preview: bool,
        id: impl Into<String>,
    ) -> TabId;
    /// Closes tabs subject to dirty editor checks.
    fn close_tabs(
        &mut self,
        ids: &[TabId],
        force: bool,
        is_dirty: impl Fn(TabId) -> bool,
    ) -> CloseOutcome;
    /// Applies a batch of tab moves atomically.
    fn move_tabs(&mut self, moves: &[(TabId, PaneId, usize)]) -> Result<(), MoveError>;
    /// Reopens latest closed tab.
    fn reopen_closed_tab(&mut self) -> Option<TabId>;
    /// Creates an empty placeholder pane.
    fn create_empty_pane(&mut self, pane_id: String);
}

impl LayoutTabsExt for Layout {
    /// Moves a tab to a new pane split at the requested edge.
    fn move_tab_to_edge(
        &mut self,
        tab_id: &str,
        target_pane: &str,
        direction: SplitDirection,
        new_pane_id: impl Into<String>,
    ) -> Option<PaneId> {
        let (source_id, tab_index) = self.panes.iter().find_map(|(pane_id, pane)| {
            pane.tabs
                .iter()
                .position(|tab| tab.id == tab_id)
                .map(|index| (pane_id.clone(), index))
        })?;
        if !self.panes.contains_key(target_pane) {
            return None;
        }
        let new_id = new_pane_id.into();
        if self.panes.contains_key(&new_id) {
            return None;
        }
        let tab = self.panes.get_mut(&source_id)?.tabs.remove(tab_index);
        if let Some(source) = self.panes.get_mut(&source_id)
            && source.active_tab.as_deref() == Some(tab_id)
        {
            source.active_tab = source.tabs.first().map(|tab| tab.id.clone());
        }
        let new_id = self.split(target_pane, direction, new_id)?;
        self.open_tab(&new_id, tab);
        if self
            .panes
            .get(&source_id)
            .is_some_and(|pane| pane.tabs.is_empty())
        {
            remove_source_leaf(&mut self.root, &source_id);
            self.panes.remove(&source_id);
        }
        self.focused_pane = new_id.clone();
        Some(new_id)
    }
    /// Opens a tab in a pane and makes it active.
    fn open_tab(&mut self, pane: &str, tab: Tab) -> bool {
        let Some(target) = self.panes.get_mut(pane) else {
            return false;
        };
        if target.tabs.iter().any(|t| t.id == tab.id) {
            return false;
        }
        target.active_tab = Some(tab.id.clone());
        target.tabs.push(tab);
        true
    }
    /// Opens or focuses a path, reusing a matching editor anywhere. Preview replaces preview in active pane.
    fn open_editor(
        &mut self,
        path: impl Into<String>,
        preview: bool,
        id: impl Into<String>,
    ) -> TabId {
        let path = path.into();
        for pane in self.panes.values_mut() {
            if let Some(tab) = pane
                .tabs
                .iter()
                .find(|t| matches!(&t.kind, TabKind::Editor { path: p, .. } if p == &path))
            {
                let id = tab.id.clone();
                self.focused_pane = pane.id.clone();
                pane.active_tab = Some(id.clone());
                return id;
            }
        }
        let id = id.into();
        let tab = Tab {
            id: id.clone(),
            title: path.rsplit(['/', '\\']).next().unwrap_or(&path).to_owned(),
            kind: TabKind::Editor { path, preview },
        };
        if let Some(pane) = self.panes.get_mut(&self.focused_pane) {
            if preview
                && let Some(i) = pane
                    .tabs
                    .iter()
                    .position(|t| matches!(t.kind, TabKind::Editor { preview: true, .. }))
            {
                pane.tabs.remove(i);
            }
            pane.active_tab = Some(id.clone());
            pane.tabs.push(tab);
        }
        id
    }
    /// Closes requested tabs; dirty editors refuse unless `force` is true.
    fn close_tabs(
        &mut self,
        ids: &[TabId],
        force: bool,
        is_dirty: impl Fn(TabId) -> bool,
    ) -> CloseOutcome {
        let mut outcome = CloseOutcome {
            closed: Vec::new(),
            refused: Vec::new(),
        };
        for id in ids {
            let found = self.panes.iter().find_map(|(pid, p)| {
                p.tabs
                    .iter()
                    .position(|t| &t.id == id)
                    .map(|i| (pid.clone(), i))
            });
            let Some((pid, i)) = found else {
                continue;
            };
            let Some(pane) = self.panes.get_mut(&pid) else {
                continue;
            };
            let tab = &pane.tabs[i];
            if !force && matches!(tab.kind, TabKind::Editor { .. }) && is_dirty(id.clone()) {
                outcome
                    .refused
                    .push((id.clone(), CloseError::EditorTabHasUnsavedDraft));
                continue;
            }
            let tab = pane.tabs.remove(i);
            if pane.active_tab.as_deref() == Some(id) {
                pane.active_tab = pane
                    .tabs
                    .get(i.saturating_sub(1))
                    .or_else(|| pane.tabs.first())
                    .map(|t| t.id.clone());
            }
            self.closed_tabs.push((pid, tab));
            outcome.closed.push(id.clone());
        }
        outcome
    }
    /// Applies a reorder/move batch atomically; moves are `(tab id, destination pane, index)`.
    fn move_tabs(&mut self, moves: &[(TabId, PaneId, usize)]) -> Result<(), MoveError> {
        for (id, pane, _) in moves {
            if !self.panes.contains_key(pane) {
                return Err(MoveError::PaneNotFound(pane.clone()));
            }
            if !self
                .panes
                .values()
                .any(|p| p.tabs.iter().any(|t| &t.id == id))
            {
                return Err(MoveError::TabNotFound(id.clone()));
            }
        }
        let mut staged = self.panes.clone();
        let mut moving = Vec::new();
        for (id, dest, index) in moves {
            let source = staged.iter().find_map(|(p, v)| {
                v.tabs
                    .iter()
                    .position(|t| &t.id == id)
                    .map(|i| (p.clone(), i))
            });
            let (source, i) = match source {
                Some(x) => x,
                None => return Err(MoveError::TabNotFound(id.clone())),
            };
            let tab = staged
                .get_mut(&source)
                .map(|p| p.tabs.remove(i))
                .ok_or_else(|| MoveError::TabNotFound(id.clone()))?;
            moving.push((dest.clone(), *index, tab));
        }
        for (dest, index, tab) in moving {
            if let Some(p) = staged.get_mut(&dest) {
                p.tabs.insert(index.min(p.tabs.len()), tab);
            }
        }
        for p in staged.values_mut() {
            if p.active_tab
                .as_ref()
                .is_some_and(|id| !p.tabs.iter().any(|t| &t.id == id))
            {
                p.active_tab = p.tabs.first().map(|t| t.id.clone());
            }
        }
        self.panes = staged;
        Ok(())
    }
    /// Reopens the latest closed tab in its prior pane when possible.
    fn reopen_closed_tab(&mut self) -> Option<TabId> {
        let (pane, tab) = self.closed_tabs.pop()?;
        let target = if self.panes.contains_key(&pane) {
            pane
        } else {
            self.focused_pane.clone()
        };
        let id = tab.id.clone();
        if self.open_tab(&target, tab) {
            self.focused_pane = target;
            Some(id)
        } else {
            None
        }
    }
    fn create_empty_pane(&mut self, pane_id: String) {
        self.panes.insert(
            pane_id.clone(),
            Pane {
                id: pane_id,
                tabs: Vec::new(),
                active_tab: None,
            },
        );
    }
}
fn remove_source_leaf(root: &mut LayoutNode, target: &str) {
    if let LayoutNode::Split { children, .. } = root {
        if let Some(i) = children
            .iter()
            .position(|child| matches!(child, LayoutNode::Leaf(id) if id == target))
        {
            children.remove(i);
            if children.len() == 1 {
                *root = children.remove(0);
            }
            return;
        }
        for child in children.iter_mut() {
            remove_source_leaf(child, target);
        }
        if children.len() == 1 {
            *root = children.remove(0);
        }
    }
}
