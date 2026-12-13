//! Run data shared between the SO adapter and orchestration.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sorcar_core::{MessageId, SoEventId, SoRunId, SoSessionId};

/// SO's JSON-RPC application error code for the nesting depth limit.
pub const SO_DEPTH_LIMIT: i64 = so_core::proto::DEPTH_LIMIT;
/// SO's "not found" code (unknown run).
pub const SO_NOT_FOUND: i64 = so_core::proto::NOT_FOUND;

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
    /// Mesh machine pin. None uses SO automatic selection.
    pub machine: Option<String>,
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
    pub run_id: SoRunId,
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
    pub run_id: SoRunId,
    /// Owning SO session.
    pub session_id: SoSessionId,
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
    pub message_id: Option<MessageId>,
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
pub struct RunEvent {
    /// SO event id (dedupe key).
    pub id: SoEventId,
    /// SO session.
    pub session_id: SoSessionId,
    /// Run the event is about.
    pub run_id: Option<SoRunId>,
    /// Event time, Unix ms.
    pub ts_ms: i64,
    /// Type.
    pub kind: SoEventKind,
    /// Payload.
    pub data: Value,
}
