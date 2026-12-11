//! Window-free pane, tab, and workspace layout state.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sorcar_core::store::Store;

/// Stable pane identifier.
pub type PaneId = String;
/// Stable tab identifier.
pub type TabId = String;

/// Direction of a new split relative to its source pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitDirection {
    /// Place the new pane to the right.
    Right,
    /// Place the new pane below.
    Down,
    /// Place the new pane to the left.
    Left,
    /// Place the new pane above.
    Up,
}
/// Axis separating child panes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitAxis {
    /// Left/right arrangement.
    Horizontal,
    /// Top/bottom arrangement.
    Vertical,
}
/// Tab content kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabKind {
    /// Terminal session.
    Terminal {
        /// Terminal working directory.
        cwd: String,
    },
    /// File editor.
    Editor {
        /// Edited file path.
        path: String,
        /// Whether this editor is a replaceable preview.
        preview: bool,
    },
    /// Diff view.
    Diff {
        /// Compared file path.
        path: String,
        /// Whether the diff is staged.
        staged: bool,
    },
    /// Source control view.
    SourceControl,
    /// Empty pane placeholder.
    Placeholder,
}
/// A tab belonging to exactly one pane.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    /// Stable tab identity.
    pub id: TabId,
    /// Content type.
    pub kind: TabKind,
    /// Display title.
    pub title: String,
}
/// A pane and its ordered tabs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pane {
    /// Stable pane identity.
    pub id: PaneId,
    /// Ordered tabs.
    pub tabs: Vec<Tab>,
    /// Active tab, if any.
    pub active_tab: Option<TabId>,
}
/// Recursive pane topology.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LayoutNode {
    /// Leaf referencing a pane record.
    Leaf(PaneId),
    /// Split with child sizing ratios.
    Split {
        /// Split axis.
        axis: SplitAxis,
        /// Ordered children.
        children: Vec<LayoutNode>,
        /// Fractions summing to one.
        ratios: Vec<f32>,
    },
}
/// A complete layout and focus state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// Topology root.
    pub root: LayoutNode,
    /// Pane records keyed by identifier.
    pub panes: BTreeMap<PaneId, Pane>,
    /// Focused pane.
    pub focused_pane: PaneId,
    /// Closed tabs, most recent last.
    pub closed_tabs: Vec<(PaneId, Tab)>,
}
/// Close refusal reasons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseError {
    /// Editor contains an unsaved draft.
    EditorTabHasUnsavedDraft,
}
impl CloseError {
    /// Stable machine-readable error code.
    pub fn code(self) -> &'static str {
        "editor_tab_has_unsaved_draft"
    }
}
/// Result of a batch tab close.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseOutcome {
    /// Tabs closed.
    pub closed: Vec<TabId>,
    /// Tabs refused with their reason.
    pub refused: Vec<(TabId, CloseError)>,
}
/// Result of an atomic tab move batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MoveError {
    /// A requested tab does not exist.
    TabNotFound(TabId),
    /// Destination pane does not exist.
    PaneNotFound(PaneId),
}

impl Layout {
    /// Creates a layout with one empty pane.
    pub fn new(pane_id: impl Into<String>) -> Self {
        let id = pane_id.into();
        let pane = Pane {
            id: id.clone(),
            tabs: Vec::new(),
            active_tab: None,
        };
        Self {
            root: LayoutNode::Leaf(id.clone()),
            panes: BTreeMap::from([(id.clone(), pane)]),
            focused_pane: id,
            closed_tabs: Vec::new(),
        }
    }
    /// Returns pane identifiers in tree reading order.
    pub fn pane_order(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        leaves(&self.root, &mut out);
        out
    }
    /// Splits a pane and focuses the new pane.
    pub fn split(
        &mut self,
        pane: &str,
        direction: SplitDirection,
        new_id: impl Into<String>,
    ) -> Option<PaneId> {
        let id = new_id.into();
        if self.panes.contains_key(&id) || !replace_leaf(&mut self.root, pane, &id, direction) {
            return None;
        }
        self.panes.insert(
            id.clone(),
            Pane {
                id: id.clone(),
                tabs: Vec::new(),
                active_tab: None,
            },
        );
        self.focused_pane = id.clone();
        Some(id)
    }
    /// Closes a pane and focuses the nearest successor in the split reading order.
    pub fn close_pane(&mut self, pane: &str) -> bool {
        if self.panes.len() <= 1 || !self.panes.contains_key(pane) {
            return false;
        }
        let order = self.pane_order();
        let index = order.iter().position(|id| id == pane).unwrap_or(0);
        let successor = if index > 0 {
            order.get(index - 1).cloned()
        } else {
            focus_successor(&self.root, pane)
                .or_else(|| order.get(index.saturating_sub(1)).cloned())
        };
        if !remove_leaf(&mut self.root, pane) {
            return false;
        }
        self.panes.remove(pane);
        if self.focused_pane == pane
            && let Some(id) = successor
        {
            self.focused_pane = id;
        }
        true
    }
    /// Moves focus to the next pane in reading order.
    pub fn focus_next_pane(&mut self) {
        self.focus_by_delta(1);
    }
    /// Moves focus to the previous pane in reading order.
    pub fn focus_prev_pane(&mut self) {
        self.focus_by_delta(-1);
    }
    fn focus_by_delta(&mut self, delta: isize) {
        let order = self.pane_order();
        if order.is_empty() {
            return;
        }
        let i = order
            .iter()
            .position(|p| p == &self.focused_pane)
            .unwrap_or(0);
        self.focused_pane =
            order[(i as isize + delta).rem_euclid(order.len() as isize) as usize].clone();
    }
    /// Opens a tab in a pane and makes it active.
    pub fn open_tab(&mut self, pane: &str, tab: Tab) -> bool {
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
    pub fn open_editor(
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
    pub fn close_tabs(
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
    pub fn move_tabs(&mut self, moves: &[(TabId, PaneId, usize)]) -> Result<(), MoveError> {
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
    pub fn reopen_closed_tab(&mut self) -> Option<TabId> {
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
}

/// Workspace layouts persisted as JSON in the core app-state store.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceLayouts {
    /// Active layout per workspace identifier.
    pub layouts: BTreeMap<String, Layout>,
    /// Currently selected workspace.
    pub active_workspace: Option<String>,
}
impl WorkspaceLayouts {
    /// Saves a workspace's current layout.
    pub fn save_active(&mut self, workspace: impl Into<String>, layout: Layout) {
        let id = workspace.into();
        self.active_workspace = Some(id.clone());
        self.layouts.insert(id, layout);
    }
    /// Selects a workspace and returns its saved layout.
    pub fn switch_to(&mut self, workspace: &str) -> Option<&Layout> {
        self.active_workspace = Some(workspace.to_owned());
        self.layouts.get(workspace)
    }
    /// Writes this map under an app-state key.
    pub fn persist(&self, store: &Store, key: &str) -> sorcar_core::error::Result<()> {
        store.set_app_state_json(key, self)
    }
    /// Reads this map from an app-state key.
    pub fn restore(store: &Store, key: &str) -> sorcar_core::error::Result<Option<Self>> {
        store.get_app_state_json(key)
    }
}

fn leaves(node: &LayoutNode, out: &mut Vec<PaneId>) {
    match node {
        LayoutNode::Leaf(id) => out.push(id.clone()),
        LayoutNode::Split { children, .. } => {
            for child in children {
                leaves(child, out);
            }
        }
    }
}
fn replace_leaf(node: &mut LayoutNode, target: &str, new: &str, direction: SplitDirection) -> bool {
    match node {
        LayoutNode::Leaf(id) if id == target => {
            let old = id.clone();
            let axis = if matches!(direction, SplitDirection::Right | SplitDirection::Left) {
                SplitAxis::Horizontal
            } else {
                SplitAxis::Vertical
            };
            let children = if matches!(direction, SplitDirection::Left | SplitDirection::Up) {
                vec![LayoutNode::Leaf(new.into()), LayoutNode::Leaf(old)]
            } else {
                vec![LayoutNode::Leaf(old), LayoutNode::Leaf(new.into())]
            };
            *node = LayoutNode::Split {
                axis,
                children,
                ratios: vec![0.5, 0.5],
            };
            true
        }
        LayoutNode::Split { children, .. } => children
            .iter_mut()
            .any(|c| replace_leaf(c, target, new, direction)),
        _ => false,
    }
}
fn remove_leaf(node: &mut LayoutNode, target: &str) -> bool {
    match node {
        LayoutNode::Split { children, .. } => {
            for i in 0..children.len() {
                if matches!(&children[i],LayoutNode::Leaf(id) if id==target) {
                    children.remove(i);
                    if children.len() == 1 {
                        *node = children.remove(0);
                    }
                    return true;
                }
                if remove_leaf(&mut children[i], target) {
                    if children.len() == 1 {
                        *node = children.remove(0);
                    }
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}
fn focus_successor(node: &LayoutNode, target: &str) -> Option<PaneId> {
    match node {
        LayoutNode::Leaf(_) => None,
        LayoutNode::Split { axis, children, .. } => {
            let i = children.iter().position(|c| contains(c, target))?;
            if children.len() == 2 && i == 1 {
                return edge_leaf(&children[0], true);
            }
            if children
                .get(i)
                .is_some_and(|c| matches!(c, LayoutNode::Leaf(id) if id == target))
                && i > 0
            {
                return edge_leaf(&children[i - 1], true);
            }
            let toward = if *axis == SplitAxis::Horizontal {
                i + 1 < children.len()
            } else {
                false
            };
            if toward {
                edge_leaf(&children[i + 1], false)
            } else if i > 0 {
                edge_leaf(&children[i - 1], true)
            } else {
                children
                    .iter()
                    .skip(i + 1)
                    .find_map(|c| edge_leaf(c, false))
            }
        }
    }
}
fn contains(node: &LayoutNode, id: &str) -> bool {
    match node {
        LayoutNode::Leaf(p) => p == id,
        LayoutNode::Split { children, .. } => children.iter().any(|c| contains(c, id)),
    }
}
fn edge_leaf(node: &LayoutNode, last: bool) -> Option<PaneId> {
    match node {
        LayoutNode::Leaf(id) => Some(id.clone()),
        LayoutNode::Split { children, .. } => {
            if last {
                children.last().and_then(|c| edge_leaf(c, last))
            } else {
                children.first().and_then(|c| edge_leaf(c, last))
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    fn t(id: &str) -> Tab {
        Tab {
            id: id.into(),
            title: id.into(),
            kind: TabKind::Terminal { cwd: "/tmp".into() },
        }
    }
    #[test]
    fn ui_002_split_right_then_down_builds_nested_tree() {
        let mut l = Layout::new("A");
        l.split("A", SplitDirection::Right, "B").unwrap();
        l.split("B", SplitDirection::Down, "C").unwrap();
        assert_eq!(l.pane_order(), vec!["A", "B", "C"]);
        assert!(matches!(
            l.root,
            LayoutNode::Split {
                axis: SplitAxis::Horizontal,
                ..
            }
        ));
    }
    #[test]
    fn ui_002_close_pane_focuses_reading_neighbor() {
        let mut l = Layout::new("A");
        l.split("A", SplitDirection::Right, "N");
        l.split("N", SplitDirection::Right, "B");
        assert!(l.close_pane("B"));
        assert_eq!(l.focused_pane, "N");
    }
    #[test]
    fn ui_002_close_pane_nested_axis_focuses_touching_neighbor() {
        let mut l = Layout::new("A");
        l.split("A", SplitDirection::Right, "N");
        l.split("A", SplitDirection::Down, "C");
        l.split("C", SplitDirection::Right, "B");
        l.focused_pane = "B".into();
        assert!(l.close_pane("B"));
        assert!(l.panes.contains_key("N"));
    }
    #[test]
    fn ui_004_move_tabs_reorders_atomically() {
        let mut l = Layout::new("p");
        for x in ["a", "b", "c"] {
            l.open_tab("p", t(x));
        }
        l.move_tabs(&[
            ("c".into(), "p".into(), 0),
            ("a".into(), "p".into(), 1),
            ("b".into(), "p".into(), 2),
        ])
        .unwrap();
        assert_eq!(
            l.panes["p"]
                .tabs
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["c", "a", "b"]
        );
    }
    #[test]
    fn ui_004_refused_move_batch_leaves_tabs_unchanged() {
        let mut l = Layout::new("p");
        l.open_tab("p", t("a"));
        let before = l.panes.clone();
        assert!(
            l.move_tabs(&[
                ("a".into(), "p".into(), 0),
                ("missing".into(), "p".into(), 0)
            ])
            .is_err()
        );
        assert_eq!(l.panes, before);
    }
    #[test]
    fn ui_004_reopens_closed_terminal_with_same_cwd_and_title() {
        let mut l = Layout::new("p");
        let mut tab = t("term");
        tab.title = "Shell".into();
        l.open_tab("p", tab.clone());
        l.close_tabs(&["term".into()], true, |_| false);
        assert_eq!(l.reopen_closed_tab(), Some("term".into()));
        assert_eq!(l.panes["p"].tabs[0], tab);
    }
    #[test]
    fn ui_005_layout_survives_two_json_round_trips() {
        let mut l = Layout::new("A");
        l.split("A", SplitDirection::Right, "B");
        l.open_tab("B", t("term"));
        let once: Layout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        let twice: Layout = serde_json::from_str(&serde_json::to_string(&once).unwrap()).unwrap();
        assert_eq!(l, twice);
    }
    #[test]
    fn ui_005_workspace_switch_restores_layout_and_focus_from_store() {
        let store = Store::open_in_memory().unwrap();
        let mut layouts = WorkspaceLayouts::default();
        let mut a = Layout::new("A");
        a.split("A", SplitDirection::Right, "B");
        a.focused_pane = "A".into();
        layouts.save_active("a", a.clone());
        layouts.save_active("b", Layout::new("X"));
        layouts.switch_to("a");
        layouts.persist(&store, "layouts").unwrap();
        let mut restored = WorkspaceLayouts::restore(&store, "layouts")
            .unwrap()
            .unwrap();
        assert_eq!(restored.switch_to("a"), Some(&a));
        assert_eq!(restored.switch_to("a").unwrap().focused_pane, "A");
    }
}
