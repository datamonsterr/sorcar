//! Domain types, configuration and the SQLite store.
//!
//! Shared vocabulary for every other sorcar crate: projects (registered repositories or plain
//! folders), workspaces (a git worktree or a folder that terminals and agents run in), and the
//! [`store::Store`] that persists them. Git operations live in `sorcar-git`; this crate never
//! runs `git`.

pub mod error;
pub mod ids;
pub mod naming;
pub mod paths;
pub mod store;
pub mod types;

pub use error::{CoreError, ErrorCode};
pub use ids::{
    ChatId, DispatchId, GateId, MessageId, RequestId, RunId, SoEventId, SoRunId, SoSessionId,
    TaskId, TerminalHandle,
};
pub use store::selector_suggestions;
pub use types::{
    Project, ProjectId, ProjectKind, SoOwner, Workspace, WorkspaceId, WorkspaceSelector,
};
