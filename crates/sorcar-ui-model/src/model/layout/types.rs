//! Layout and tab model types.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    /// Agent chat (an SO run); `None` until the first message starts it.
    Chat {
        /// Chat id from `chat.start`.
        chat_id: Option<String>,
        /// Workspace path the chat runs in.
        cwd: String,
    },
    /// Orchestration board for one run; `None` shows the run picker.
    Board {
        /// Orchestration run id.
        run_id: Option<String>,
    },
    /// Account and runtime preferences.
    Settings,
    /// Worker hierarchy.
    Agents,
    /// Chat attached to a worker without creating another session.
    WorkerChat {
        /// Existing SO run id, revalidated against the active profile.
        run: String,
    },
    /// Lifecycle lanes.
    Timeline {
        /// Restrict this tab to one chat when automatically opened.
        chat: Option<String>,
    },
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
