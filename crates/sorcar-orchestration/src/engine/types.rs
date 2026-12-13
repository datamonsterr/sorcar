//! Engine inputs (one struct per command, all fields public, `Default`) and camelCase views.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sorcar_core::{DispatchId, GateId, MessageId, RequestId, RunId, SoRunId, TaskId};

use crate::model::{Dispatch, Message, Task};

/// `run-create`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunCreateInput {
    /// What the run should achieve.
    pub objective: String,
    /// Caller handle bound as the run's coordinator (`human` when omitted).
    pub from: Option<String>,
    /// Workspace directory workers start from.
    pub cwd: Option<String>,
}

/// `task-create`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCreateInput {
    /// Run id (newest run when omitted).
    pub run: Option<RunId>,
    /// Task brief.
    pub spec: String,
    /// Title (first spec line when omitted).
    pub title: Option<String>,
    /// Display name.
    pub display_name: Option<String>,
    /// Raw `--deps` text (JSON array of task ids).
    pub deps: Option<String>,
    /// Parent task id.
    pub parent: Option<TaskId>,
}

/// `task-list`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskListInput {
    /// Run id (newest run when omitted).
    pub run: Option<RunId>,
    /// Only tasks with this status.
    pub status: Option<String>,
    /// Only ready tasks (`--ready`).
    pub ready: bool,
}

/// `task-update`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskUpdateInput {
    /// Run id (checked against the task when given).
    pub run: Option<RunId>,
    /// Task id.
    pub id: TaskId,
    /// New status.
    pub status: Option<String>,
    /// Result text.
    pub result: Option<String>,
    /// Passive progress note (max 500 characters; not combinable with `status`).
    pub note: Option<String>,
    /// Raw `--deps` text replacing the task's dependencies.
    pub deps: Option<String>,
}

/// `task-cancel`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCancelInput {
    /// Run id (checked against the task when given).
    pub run: Option<RunId>,
    /// Task id.
    pub task: TaskId,
}

/// `gate-create`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateCreateInput {
    /// Task id.
    pub task: TaskId,
    /// The decision to make.
    pub question: String,
    /// Allowed answers.
    pub options: Vec<String>,
}

/// `gate-resolve`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateResolveInput {
    /// Gate id.
    pub id: GateId,
    /// Answer.
    pub resolution: String,
}

/// `worker-start`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerStartInput {
    /// Run id (the task's run, else the newest run).
    pub run: Option<RunId>,
    /// Existing task to dispatch.
    pub task: Option<TaskId>,
    /// Spec of a task to create and dispatch in one step.
    pub spec: Option<String>,
    /// Title of the created task.
    pub task_title: Option<String>,
    /// Raw `--deps` of the created task.
    pub deps: Option<String>,
    /// Parent of the created task.
    pub parent: Option<TaskId>,
    /// `new` (default, SO worktree) or `current` (the run's cwd, no isolation).
    pub worktree: Option<String>,
    /// Harness (`auto` or omitted lets SO route).
    pub harness: Option<String>,
    /// Account pin.
    pub account: Option<String>,
    /// Explicit mesh machine pin. None leaves selection to SO.
    pub machine: Option<String>,
    /// Model.
    pub model: Option<String>,
    /// Effort (requires `model`).
    pub effort: Option<String>,
    /// UI label.
    pub name: Option<String>,
    /// Dispatch this start retries.
    pub retry_of: Option<DispatchId>,
    /// Hold the run at SO's review gate.
    pub review: bool,
    /// Review checks.
    pub checks: Vec<String>,
    /// Idempotency key (ORCH-027).
    pub request_id: Option<RequestId>,
}

/// Result of `worker-start`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchReceipt {
    /// New dispatch.
    pub dispatch_id: DispatchId,
    /// Dispatched task.
    pub task_id: TaskId,
    /// SO run id.
    pub so_run_id: SoRunId,
    /// SO spawn warnings (dirty tree, ...).
    pub warnings: Vec<String>,
    /// SO branch, when already known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// `worker-list`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerListInput {
    /// Run id (newest run when omitted).
    pub run: Option<RunId>,
    /// Max rows (1-100, default 20).
    pub limit: Option<usize>,
}

/// `send`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendInput {
    /// Run id (from the sender's dispatch, else the newest run).
    pub run: Option<RunId>,
    /// Sender handle (`dispatch:<id>` for workers; `coordinator` when omitted).
    pub from: Option<String>,
    /// Recipient: omitted / `coordinator` (inbox), `dispatch:<id>` or `@all` (workers).
    pub to: Option<String>,
    /// Message type (default `status`).
    pub msg_type: Option<String>,
    /// Subject.
    pub subject: Option<String>,
    /// Body.
    pub body: Option<String>,
    /// Related task.
    pub task_id: Option<TaskId>,
    /// Related dispatch.
    pub dispatch_id: Option<DispatchId>,
    /// Priority (`normal` default; escalations are `high`).
    pub priority: Option<String>,
    /// `succeeded` | `failed` (required for `worker_done`).
    pub outcome: Option<String>,
    /// Files the worker changed.
    pub files_modified: Vec<String>,
    /// Report file path.
    pub report_path: Option<String>,
    /// Idempotency key.
    pub request_id: Option<RequestId>,
}

/// Delivery of a message to one worker run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    /// Target dispatch.
    pub dispatch_id: DispatchId,
    /// Target SO run.
    pub so_run_id: SoRunId,
    /// SO resumed the finished run to deliver it.
    pub resumed: bool,
}

/// Result of `send`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendReceipt {
    /// Stored message id (absent for a no-op replay).
    pub message_id: Option<MessageId>,
    /// Worker deliveries (`to: dispatch:<id>` / `@all`).
    pub deliveries: Vec<Delivery>,
    /// The message replayed an already applied `worker_done` and changed nothing.
    pub duplicate: bool,
}

/// `ask`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskInput {
    /// Run id (from the dispatch, else the newest run).
    pub run: Option<RunId>,
    /// Asker (`dispatch:<id>`).
    pub from: Option<String>,
    /// Question text.
    pub question: String,
    /// Allowed answers.
    pub options: Vec<String>,
    /// Wait bound in ms (1..=1_800_000, default 600_000).
    pub timeout_ms: Option<u64>,
    /// Block until the answer arrives (the CLI sets this).
    pub wait: bool,
}

/// Result of `ask`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskOutcome {
    /// Question message id.
    pub message_id: MessageId,
    /// The answer, when waited for.
    pub answer: Option<String>,
}

/// `reply`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyInput {
    /// Question message id.
    pub id: MessageId,
    /// Answer body.
    pub body: String,
}

/// Result of `reply`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyReceipt {
    /// Stored answer message id.
    pub message_id: MessageId,
    /// The question replied to.
    pub question_id: MessageId,
    /// `answer` (first reply) or `message` (later replies).
    pub delivered_as: String,
    /// SO resumed the finished run to deliver it.
    pub resumed: bool,
}

/// `check`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckInput {
    /// Run id (newest run when omitted).
    pub run: Option<RunId>,
    /// Do not mark returned messages read.
    pub peek: bool,
    /// Block until mail arrives or `timeout_ms` elapses.
    pub wait: bool,
    /// Wait bound in ms (1..=1_800_000, default 600_000).
    pub timeout_ms: Option<u64>,
    /// Only these message types.
    pub types: Vec<String>,
}

/// Result of `check`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckView {
    /// Messages, oldest first.
    pub messages: Vec<Message>,
    /// Human summary (`No messages.` when empty).
    pub text: String,
}

/// `inbox`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxInput {
    /// Run id (newest run when omitted).
    pub run: Option<RunId>,
    /// Keep the newest `limit` messages.
    pub limit: Option<usize>,
}

/// Selects a dispatch directly or through its task's latest dispatch.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchSelector {
    /// Run id (checked when given).
    pub run: Option<RunId>,
    /// Dispatch id.
    pub dispatch: Option<DispatchId>,
    /// Task id (its latest dispatch).
    pub task: Option<TaskId>,
}

/// `accept`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptInput {
    /// Which dispatch.
    #[serde(flatten)]
    pub target: DispatchSelector,
    /// Merge the branch.
    pub merge: bool,
}

/// `reject`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectInput {
    /// Which dispatch.
    #[serde(flatten)]
    pub target: DispatchSelector,
    /// Feedback for the worker (must not be blank).
    pub feedback: String,
}

/// One file's patch in a review.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    /// Path (post-image).
    pub path: String,
    /// Patch text for this file.
    pub patch: String,
}

/// Result of `review` (ORCH-019).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewView {
    /// Dispatch.
    pub dispatch_id: DispatchId,
    /// Task.
    pub task_id: TaskId,
    /// SO run.
    pub so_run_id: SoRunId,
    /// SO run state.
    pub state: String,
    /// Merge base.
    pub base: String,
    /// Run branch.
    pub branch: String,
    /// `git diff --stat`.
    pub stat: String,
    /// Per-file patches.
    pub files: Vec<FileDiff>,
    /// SO cut the patch.
    pub truncated: bool,
    /// Notice to show (truncation).
    pub notice: Option<String>,
    /// Suggested actions (`open worktree`).
    pub actions: Vec<String>,
    /// Worktree path.
    pub worktree: Option<String>,
    /// Check results.
    pub checks: Vec<Value>,
    /// Failed check names.
    pub failed_checks: Vec<String>,
    /// Why no diff could be made.
    pub error: Option<String>,
}

/// Result of `accept`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptView {
    /// Dispatch.
    pub dispatch_id: DispatchId,
    /// Task.
    pub task_id: TaskId,
    /// SO merged the branch.
    pub merged: bool,
    /// Unmerged branch.
    pub branch: Option<String>,
    /// `git -C <repo> merge <branch>` from SO.
    pub merge_command: Option<String>,
    /// SO note.
    pub note: Option<String>,
}

/// A task row (ORCH-026) with its live display state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    /// The task.
    #[serde(flatten)]
    pub task: Task,
    /// `waiting`, `pending_review`, `pending_review_blocked`, else the status.
    pub display: String,
    /// `<id> [<status>] <title>`.
    pub row: String,
    /// Live (or latest) dispatch id.
    pub dispatch_id: Option<DispatchId>,
    /// Branch of that dispatch.
    pub branch: Option<String>,
    /// Check results of that dispatch.
    pub check_results: Vec<Value>,
    /// Failed check names of that dispatch.
    pub failed_checks: Vec<String>,
}

/// Result of `convergence` (ORCH-023).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvergenceView {
    /// `empty`, `all_done`, `stuck`, `in_progress`.
    pub state: String,
    /// Diagnostic when stuck.
    pub message: Option<String>,
}

/// Result of `reconcile` (ORCH-028).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconcileReport {
    /// Dispatches settled from a finished SO run.
    pub settled: Vec<DispatchId>,
    /// Dispatches whose SO run is unknown.
    pub lost: Vec<DispatchId>,
    /// Dispatches still live.
    pub live: Vec<DispatchId>,
}

/// Dispatches listed by `worker-list`, newest first.
pub type WorkerList = Vec<Dispatch>;
