use std::collections::BTreeMap;

use super::types::*;

/// Tree and focus operations on a pane layout.
pub trait LayoutTreeExt {
    /// Creates a layout with one empty pane.
    fn new(pane_id: impl Into<String>) -> Self
    where
        Self: Sized;
    /// Returns pane identifiers in tree reading order.
    fn pane_order(&self) -> Vec<PaneId>;
    /// Finds a tab by stable identifier and returns its pane and tab.
    fn find_tab(&self, id: &str) -> Option<(PaneId, &Tab)>;
    /// Returns the active tab in the focused pane.
    fn active_tab(&self) -> Option<&Tab>;
    /// Splits a pane and focuses the new pane.
    fn split(
        &mut self,
        pane: &str,
        direction: SplitDirection,
        new_id: impl Into<String>,
    ) -> Option<PaneId>;
    /// Closes a pane and moves focus to its touching neighbor.
    fn close_pane(&mut self, pane: &str) -> bool;
    /// Focuses next pane in reading order.
    fn focus_next_pane(&mut self);
    /// Focuses previous pane in reading order.
    fn focus_prev_pane(&mut self);
    /// Moves focus by a signed pane-order offset.
    fn focus_by_delta(&mut self, delta: isize);
}

impl LayoutTreeExt for Layout {
    /// Creates a layout with one empty pane.
    fn new(pane_id: impl Into<String>) -> Self {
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
    fn pane_order(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        leaves(&self.root, &mut out);
        out
    }
    /// Finds a tab by stable identifier and returns its pane and tab.
    fn find_tab(&self, id: &str) -> Option<(PaneId, &Tab)> {
        self.panes.iter().find_map(|(pane_id, pane)| {
            pane.tabs
                .iter()
                .find(|tab| tab.id == id)
                .map(|tab| (pane_id.clone(), tab))
        })
    }
    /// Returns the active tab in the focused pane.
    fn active_tab(&self) -> Option<&Tab> {
        let pane = self.panes.get(&self.focused_pane)?;
        let id = pane.active_tab.as_deref()?;
        pane.tabs.iter().find(|tab| tab.id == id)
    }
    /// Splits a pane and focuses the new pane.
    fn split(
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
    fn close_pane(&mut self, pane: &str) -> bool {
        if self.panes.len() <= 1 || !self.panes.contains_key(pane) {
            return false;
        }
        let order = self.pane_order();
        let index = order.iter().position(|id| id == pane).unwrap_or(0);
        let successor = (self.focused_pane == pane)
            .then(|| focus_successor(&self.root, pane))
            .flatten()
            .or_else(|| order.get(index.saturating_sub(1)).cloned());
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
    fn focus_next_pane(&mut self) {
        self.focus_by_delta(1);
    }
    /// Moves focus to the previous pane in reading order.
    fn focus_prev_pane(&mut self) {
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
    let placement = find_placement(node, target)?;
    let mut sibling = &placement.sibling;
    while let LayoutNode::Split { axis, children, .. } = sibling {
        let index = if *axis == placement.direction && !placement.is_first {
            1
        } else {
            0
        };
        sibling = children.get(index)?;
    }
    match sibling {
        LayoutNode::Leaf(id) => Some(id.clone()),
        _ => None,
    }
}
struct Placement {
    direction: SplitAxis,
    is_first: bool,
    sibling: LayoutNode,
}
fn find_placement(node: &LayoutNode, target: &str) -> Option<Placement> {
    let LayoutNode::Split { axis, children, .. } = node else {
        return None;
    };
    for (index, child) in children.iter().enumerate() {
        if matches!(child, LayoutNode::Leaf(id) if id == target) && children.len() == 2 {
            return Some(Placement {
                direction: *axis,
                is_first: index == 0,
                sibling: children[1 - index].clone(),
            });
        }
    }
    children
        .iter()
        .find(|child| contains(child, target))
        .and_then(|child| find_placement(child, target))
}
fn contains(node: &LayoutNode, id: &str) -> bool {
    match node {
        LayoutNode::Leaf(p) => p == id,
        LayoutNode::Split { children, .. } => children.iter().any(|c| contains(c, id)),
    }
}
