//! Orchestration records: runs, tasks, dispatches, inbox messages and decision gates.
//!
//! Timestamps are Unix milliseconds. Records serialise to camelCase JSON for RPC results.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sorcar_core::{DispatchId, GateId, MessageId, RunId, SoRunId, SoSessionId, TaskId};

/// Generates a prefixed id such as `task_3f2a...`.
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::new_v4().simple())
}

/// Id prefixes.
pub mod prefix {
    /// Orchestration run.
    pub const RUN: &str = "run";
    /// Task.
    pub const TASK: &str = "task";
    /// Dispatch (Orca calls these dispatch contexts).
    pub const DISPATCH: &str = "ctx";
    /// Inbox message.
    pub const MESSAGE: &str = "msg";
    /// Decision gate.
    pub const GATE: &str = "gate";
}

/// Current wall-clock time in Unix milliseconds.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

macro_rules! str_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident => $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($(#[$vm])* $v),+ }

        impl $name {
            /// All variants in declaration order.
            pub const ALL: &'static [$name] = &[$($name::$v),+];

            /// The snake_case wire name.
            pub fn as_str(self) -> &'static str {
                match self { $($name::$v => $s),+ }
            }

            /// Parses a wire name.
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some($name::$v),)+ _ => None }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

str_enum!(
    /// Lifecycle of an orchestration run.
    RunStatus {
        /// Accepting tasks and dispatches.
        Active => "active",
        /// Closed by the coordinator.
        Closed => "closed",
    }
);

str_enum!(
    /// Task status (Orca's task-store vocabulary).
    TaskStatus {
        /// Waiting on unmet dependencies.
        Pending => "pending",
        /// Dependencies met; can be dispatched.
        Ready => "ready",
        /// A live dispatch owns the task.
        Dispatched => "dispatched",
        /// Done.
        Completed => "completed",
        /// Failed (including circuit broken and cancelled).
        Failed => "failed",
        /// Dependencies met but an unresolved decision gate holds it.
        Blocked => "blocked",
    }
);

impl TaskStatus {
    /// Whether the status is final for dependency purposes.
    pub fn is_terminal(self) -> bool {
        matches!(self, TaskStatus::Completed | TaskStatus::Failed)
    }
}

str_enum!(
    /// Dispatch status.
    DispatchStatus {
        /// Live: an SO run is working on it.
        Dispatched => "dispatched",
        /// Settled successfully.
        Completed => "completed",
        /// Settled as failed.
        Failed => "failed",
        /// Failed and tripped the task's circuit breaker.
        CircuitBroken => "circuit_broken",
        /// The SO run is unknown to SO (reconcile).
        Lost => "lost",
    }
);

impl DispatchStatus {
    /// Whether the dispatch is still live.
    pub fn is_live(self) -> bool {
        self == DispatchStatus::Dispatched
    }
}

str_enum!(
    /// Worker isolation requested by `--worktree`.
    WorktreeMode {
        /// A fresh SO worktree (`isolation: worktree`), the default.
        New => "new",
        /// The caller's workspace (`isolation: none`).
        Current => "current",
    }
);

str_enum!(
    /// Inbox message type.
    MessageType {
        /// Generic status update.
        Status => "status",
        /// A worker reports completion.
        WorkerDone => "worker_done",
        /// A worker or SO escalates a blocker.
        Escalation => "escalation",
        /// A worker asks the coordinator.
        Question => "question",
        /// A coordinator answer.
        Answer => "answer",
        /// Free-form message.
        Message => "message",
        /// A run reached the review gate.
        Review => "review",
        /// A decision gate was opened.
        DecisionGate => "decision_gate",
    }
);

str_enum!(
    /// Inbox message priority.
    Priority {
        /// Default.
        Normal => "normal",
        /// Escalations.
        High => "high",
        /// Needs immediate attention.
        Urgent => "urgent",
    }
);

str_enum!(
    /// Decision gate status.
    GateStatus {
        /// Unresolved; blocks its task.
        Pending => "pending",
        /// Resolved with an answer.
        Resolved => "resolved",
    }
);

/// An orchestration run: an objective, its coordinator and its task DAG.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    /// `run_...`.
    pub id: RunId,
    /// What the run should achieve.
    pub objective: String,
    /// Handle of the coordinator bound at creation (`human` for the board).
    pub coordinator: String,
    /// Lifecycle status.
    pub status: RunStatus,
    /// SO session id of the run's session connection, once opened.
    pub so_session_id: Option<SoSessionId>,
    /// Workspace directory workers start from (caller cwd).
    pub cwd: Option<String>,
    /// Creation time.
    pub created_at: i64,
}

/// A unit of work in a run's DAG.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    /// `task_...`.
    pub id: TaskId,
    /// Owning run.
    pub run_id: RunId,
    /// Short title (defaults to the first spec line).
    pub title: String,
    /// The task brief given to workers.
    pub spec: String,
    /// Optional display name.
    pub display_name: Option<String>,
    /// Status.
    pub status: TaskStatus,
    /// Ids of tasks this one depends on (same run).
    pub deps: Vec<TaskId>,
    /// Optional parent task.
    pub parent: Option<TaskId>,
    /// Final result or failure reason.
    pub result: Option<String>,
    /// Latest passive worker note (ORCH-017).
    pub note: Option<String>,
    /// First dispatch counted by the circuit breaker's current series (ORCH-011).
    pub attempt_series: u32,
    /// Creation time.
    pub created_at: i64,
    /// Last change.
    pub updated_at: i64,
}

/// One attempt at a task: exactly one SO run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dispatch {
    /// `ctx_...`.
    pub id: DispatchId,
    /// Task worked on.
    pub task_id: TaskId,
    /// Owning run.
    pub run_id: RunId,
    /// SO run id.
    pub so_run_id: SoRunId,
    /// SO session that spawned the run.
    pub so_session_id: Option<SoSessionId>,
    /// Status.
    pub status: DispatchStatus,
    /// Mirror of the SO run state (`running`, `waiting`, `pending_review`, ...).
    pub so_state: String,
    /// Attempt number within the task's lifetime, from 1.
    pub attempt: u32,
    /// Requested or reported harness.
    pub harness: Option<String>,
    /// Requested or reported account.
    pub account: Option<String>,
    /// Requested or reported model.
    pub model: Option<String>,
    /// Isolation mode.
    pub worktree_mode: WorktreeMode,
    /// Working directory the run started in.
    pub cwd: Option<String>,
    /// SO worktree path, when isolated.
    pub worktree: Option<String>,
    /// SO branch (prefix `so/`), when isolated.
    pub branch: Option<String>,
    /// Non-fatal SO spawn warnings (dirty tree, ...).
    pub warnings: Vec<String>,
    /// Whether the run stops at SO's review gate.
    pub review: bool,
    /// Review checks requested.
    pub checks: Vec<String>,
    /// Review gate blocked by failed checks.
    pub review_blocked: bool,
    /// Names of failed checks.
    pub failed_checks: Vec<String>,
    /// Raw check results (`[{name, ok, detail}]`).
    pub check_results: Vec<Value>,
    /// Result text (worker_done body or SO report summary).
    pub result: Option<String>,
    /// Creation time.
    pub created_at: i64,
    /// Settle time.
    pub finished_at: Option<i64>,
}

/// A coordinator inbox (or worker-addressed) message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    /// `msg_...`.
    pub id: MessageId,
    /// Monotonic sequence used for FIFO order.
    pub seq: i64,
    /// Owning run.
    pub run_id: RunId,
    /// Sender handle (`dispatch:<id>`, `coordinator`, `so`).
    pub from: String,
    /// Recipient handle (`coordinator`, `dispatch:<id>`).
    pub to: String,
    /// Type.
    pub msg_type: MessageType,
    /// Subject line.
    pub subject: String,
    /// Body.
    pub body: String,
    /// Priority.
    pub priority: Priority,
    /// Related task.
    pub task_id: Option<TaskId>,
    /// Related dispatch.
    pub dispatch_id: Option<DispatchId>,
    /// SO run related to the message.
    pub so_run_id: Option<SoRunId>,
    /// Question options.
    pub options: Vec<String>,
    /// Thread id (a reply's question id).
    pub thread_id: Option<MessageId>,
    /// Extra structured payload (outcome, filesModified, reportPath, ...).
    pub payload: Value,
    /// Consumed by `check`.
    pub read: bool,
    /// For questions: already answered.
    pub answered: bool,
    /// Creation time.
    pub created_at: i64,
}

/// A decision gate holding a task until resolved (ORCH-022).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gate {
    /// `gate_...`.
    pub id: GateId,
    /// Owning run.
    pub run_id: RunId,
    /// Gated task.
    pub task_id: TaskId,
    /// The decision to make.
    pub question: String,
    /// Allowed answers (empty = free text).
    pub options: Vec<String>,
    /// Status.
    pub status: GateStatus,
    /// Answer once resolved.
    pub resolution: Option<String>,
    /// Creation time.
    pub created_at: i64,
}
