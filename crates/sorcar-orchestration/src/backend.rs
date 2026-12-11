//! The SO calls orchestration uses, behind traits so the engine runs against a fake in tests and
//! against `so_supervisor::SupervisorClient` in production (`so_backend`).
//!
//! Types here are SO-neutral: the engine never imports `so_core`.

use std::future::Future;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// SO's JSON-RPC application error code for the nesting depth limit.
pub const SO_DEPTH_LIMIT: i64 = -32001;
/// SO's "not found" code (unknown run).
pub const SO_NOT_FOUND: i64 = -32003;

/// A failed SO call.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("SO: {message}")]
pub struct SoError {
    /// SO's JSON-RPC error code, when the supervisor answered with one.
    pub code: Option<i64>,
    /// Message from SO or the transport.
    pub message: String,
}

impl SoError {
    /// Builds an error.
    pub fn new(code: Option<i64>, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// Whether SO said the run does not exist.
    pub fn is_not_found(&self) -> bool {
        self.code == Some(SO_NOT_FOUND)
    }
}

/// Result alias for SO calls.
pub type SoResult<T> = std::result::Result<T, SoError>;

/// SO run states (SPEC 7.1), as their snake_case wire names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoRunState {
    /// Waiting for a slot.
    Queued,
    /// Launching.
    Starting,
    /// Working.
    Running,
    /// Blocked in `ask_parent`.
    Waiting,
    /// No output for a while.
    Stalled,
    /// Nudged three times without progress.
    Escalated,
    /// Held at the review gate.
    PendingReview,
    /// Finished successfully.
    Succeeded,
    /// Finished with an error.
    Failed,
    /// Cancelled.
    Cancelled,
}

impl SoRunState {
    /// Wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            SoRunState::Queued => "queued",
            SoRunState::Starting => "starting",
            SoRunState::Running => "running",
            SoRunState::Waiting => "waiting",
            SoRunState::Stalled => "stalled",
            SoRunState::Escalated => "escalated",
            SoRunState::PendingReview => "pending_review",
            SoRunState::Succeeded => "succeeded",
            SoRunState::Failed => "failed",
            SoRunState::Cancelled => "cancelled",
        }
    }

    /// Parses a wire name.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => SoRunState::Queued,
            "starting" => SoRunState::Starting,
            "running" => SoRunState::Running,
            "waiting" => SoRunState::Waiting,
            "stalled" => SoRunState::Stalled,
            "escalated" => SoRunState::Escalated,
            "pending_review" => SoRunState::PendingReview,
            "succeeded" => SoRunState::Succeeded,
            "failed" => SoRunState::Failed,
            "cancelled" => SoRunState::Cancelled,
            _ => return None,
        })
    }

    /// Whether the run has finished.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            SoRunState::Succeeded | SoRunState::Failed | SoRunState::Cancelled
        )
    }
}

/// Isolation for a spawned run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoIsolation {
    /// A fresh git worktree on an `so/...` branch.
    Worktree,
    /// Run in `cwd` directly.
    None,
}

/// What to spawn (maps onto SO `SpawnParams`).
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnSpec {
    /// Full prompt (preamble + task spec).
    pub prompt: String,
    /// Harness name; `None` means `auto`.
    pub harness: Option<String>,
    /// Account pin.
    pub account: Option<String>,
    /// Model ref.
    pub model: Option<String>,
    /// Effort level (requires `model`, checked by the engine).
    pub effort: Option<String>,
    /// Working directory.
    pub cwd: Option<PathBuf>,
    /// Isolation.
    pub isolation: SoIsolation,
    /// Hold at the review gate.
    pub review: bool,
    /// Review checks (`ci`, `pr_threads`, `cmd:<shell>`).
    pub checks: Vec<String>,
    /// Check retries before blocking.
    pub check_attempts: Option<u32>,
    /// UI label.
    pub name: Option<String>,
}

/// SO's answer to a spawn.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnReceipt {
    /// New SO run id.
    pub run_id: String,
    /// Initial state.
    pub state: SoRunState,
    /// Non-fatal notes (dirty tree, not a git repo, ...).
    pub warnings: Vec<String>,
}

/// What a run changed (`get_run(diff: true)`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoDiff {
    /// Merge base.
    pub base: String,
    /// Run branch.
    pub branch: String,
    /// `git diff --stat`.
    pub stat: String,
    /// Patch, cut at 64 KiB.
    pub patch: String,
    /// Whether the patch was cut.
    pub truncated: bool,
    /// Why no diff could be made.
    pub error: Option<String>,
}

/// A run as SO reports it (subset of `RunView`).
#[derive(Debug, Clone, PartialEq)]
pub struct SoRunInfo {
    /// Run id.
    pub run_id: String,
    /// Owning SO session.
    pub session_id: String,
    /// State.
    pub state: SoRunState,
    /// Harness used.
    pub harness: Option<String>,
    /// Account used.
    pub account: Option<String>,
    /// Model used.
    pub model: Option<String>,
    /// Worktree path.
    pub worktree: Option<String>,
    /// Branch.
    pub branch: Option<String>,
    /// Working directory.
    pub cwd: Option<String>,
    /// Final result value.
    pub result: Option<Value>,
    /// One-line summary of the run report or result, if any.
    pub summary: Option<String>,
    /// SO error kind on failure (`quota`, `auth`, ...).
    pub error_kind: Option<String>,
    /// Diff, when requested and available.
    pub diff: Option<SoDiff>,
    /// Nesting depth.
    pub depth: u32,
}

/// Outcome of `accept_run`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SoAcceptOutcome {
    /// The branch was merged by this call.
    pub merged: bool,
    /// Unmerged branch.
    pub branch: Option<String>,
    /// Command that merges `branch` (`git -C <repo> merge <branch>`).
    pub merge_command: Option<String>,
    /// Extra note from SO.
    pub note: Option<String>,
}

/// Message kinds sorcar sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoMessageKind {
    /// A normal message (resumes a finished run).
    Message,
    /// The answer to an `ask_parent` question.
    Answer,
}

/// Outcome of `send_message`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SoSendOutcome {
    /// SO's message id, when returned.
    pub message_id: Option<String>,
    /// SO resumed the run's native session to deliver it (the run had finished).
    pub resumed: bool,
}

/// SO event types orchestration reacts to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SoEventKind {
    /// `state_changed` (`data.to` / `data.state` is the new state).
    StateChanged,
    /// `run_finished`.
    RunFinished,
    /// `question_asked` (`data.question`, `data.options`).
    QuestionAsked,
    /// `question_answered`.
    QuestionAnswered,
    /// `escalated` (stall nudges exhausted).
    Escalated,
    /// `worktree_created` (`data.path`, `data.branch`).
    WorktreeCreated,
    /// `worktree_removed`.
    WorktreeRemoved,
    /// `check_result` (`data.name`, `data.ok`, `data.detail`).
    CheckResult,
    /// `review_accepted`.
    ReviewAccepted,
    /// `review_rejected`.
    ReviewRejected,
    /// `failover`.
    Failover,
    /// Anything else, by wire name.
    Other(String),
}

impl SoEventKind {
    /// Maps an SO event type wire name.
    pub fn from_wire(s: &str) -> Self {
        match s {
            "state_changed" => Self::StateChanged,
            "run_finished" => Self::RunFinished,
            "question_asked" => Self::QuestionAsked,
            "question_answered" => Self::QuestionAnswered,
            "escalated" => Self::Escalated,
            "worktree_created" => Self::WorktreeCreated,
            "worktree_removed" => Self::WorktreeRemoved,
            "check_result" => Self::CheckResult,
            "review_accepted" => Self::ReviewAccepted,
            "review_rejected" => Self::ReviewRejected,
            "failover" => Self::Failover,
            other => Self::Other(other.to_string()),
        }
    }
}

/// One SO event.
#[derive(Debug, Clone, PartialEq)]
pub struct SoEvent {
    /// SO event id (dedupe key).
    pub id: String,
    /// SO session.
    pub session_id: String,
    /// Run the event is about.
    pub run_id: Option<String>,
    /// Event time, Unix ms.
    pub ts_ms: i64,
    /// Type.
    pub kind: SoEventKind,
    /// Payload.
    pub data: Value,
}

/// One SO connection: a session connection (owns a sorcar Run's spawns) or the operator
/// connection (cross-session review/message/cancel; `spawn` is refused).
pub trait SoSession: Send + Sync + 'static {
    /// SO session id (empty for the operator connection).
    fn session_id(&self) -> String;

    /// `spawn_agent` (never waits).
    fn spawn(&self, spec: SpawnSpec) -> impl Future<Output = SoResult<SpawnReceipt>> + Send;

    /// `get_run`, optionally with the diff.
    fn get_run(
        &self,
        run_id: &str,
        diff: bool,
    ) -> impl Future<Output = SoResult<SoRunInfo>> + Send;

    /// `send_message`.
    fn send_message(
        &self,
        run_id: &str,
        text: &str,
        kind: SoMessageKind,
    ) -> impl Future<Output = SoResult<SoSendOutcome>> + Send;

    /// `cancel_agent` (cancels the run's subtree).
    fn cancel(&self, run_id: &str) -> impl Future<Output = SoResult<()>> + Send;

    /// `accept_run`.
    fn accept(
        &self,
        run_id: &str,
        merge: bool,
    ) -> impl Future<Output = SoResult<SoAcceptOutcome>> + Send;

    /// `reject_run`.
    fn reject(&self, run_id: &str, feedback: &str) -> impl Future<Output = SoResult<()>> + Send;

    /// Takes the stream of live events for runs visible to this connection (once).
    fn take_events(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<SoEvent>>;
}

/// Opens SO connections.
pub trait SoBackend: Send + Sync + 'static {
    /// Connection type.
    type Session: SoSession;

    /// Opens a new SO session connection for one sorcar Run, rooted at `cwd`.
    fn open_session(
        &self,
        cwd: &std::path::Path,
    ) -> impl Future<Output = SoResult<Self::Session>> + Send;

    /// Opens (or returns) the operator connection.
    fn operator(&self) -> impl Future<Output = SoResult<Self::Session>> + Send;
}
