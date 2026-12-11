//! Pane layout tree, tab operations, and persistence.

mod persist;
mod tabs;
#[cfg(test)]
mod tests;
mod tree;
mod types;

pub use persist::WorkspaceLayouts;
pub use tabs::LayoutTabsExt;
pub use tree::LayoutTreeExt;
pub use types::{
    CloseError, CloseOutcome, Layout, LayoutNode, MoveError, Pane, PaneId, SplitAxis,
    SplitDirection, Tab, TabId, TabKind,
};
