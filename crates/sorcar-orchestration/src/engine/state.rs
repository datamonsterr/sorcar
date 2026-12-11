//! Synchronous state transitions shared by commands, SO events and reconciliation.
//!
//! Failure policy (DESIGN.md "Status model", ORCH-009/010/011), applied in [`fail_dispatch`]:
//! - a failed attempt (SO run ended failed/cancelled, or `worker_done --outcome failed`) marks
//!   its dispatch `failed` and counts toward the task's breaker series;
//! - the failure that brings the series to [`dag::BREAKER_LIMIT`] marks the dispatch
//!   `circuit_broken` and the task `failed`, whatever the cause;
//! - below the limit, an SO run that ended on its own returns the task to `ready` so the
//!   coordinator can dispatch again ([`OnFailure::ReturnToReady`], ORCH-010), while a worker's
//!   explicit `worker_done --outcome failed` fails the task ([`OnFailure::FailTask`], ORCH-009:
//!   "D and T are failed"). A failed task can be re-dispatched with `worker-start --retry-of`
//!   until the breaker trips.
//!
//! `task-cancel` is the coordinator's decision and does not go through this policy: the
//! dispatch fails and the task fails with result `cancelled` (ORCH-025), and the cancel never
//! trips the breaker itself (the failed dispatch still counts in the current series).

use std::collections::HashSet;

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::backend::SoRunState;
use crate::dag;
use crate::engine::COORDINATOR;
use crate::engine::types::TaskView;
use crate::error::{OrchError, Result};
use crate::listing::format_task_row;
use crate::model::{
    Dispatch, DispatchStatus, Message, MessageType, Priority, Task, TaskStatus, new_id, now_ms,
    prefix,
};
use crate::store::OrchStore;

/// What a failed attempt below the breaker limit does to its task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnFailure {
    /// Back to `ready` (SO run ended failed/cancelled on its own).
    ReturnToReady,
    /// `failed` (worker reported failure, or the coordinator cancelled).
    FailTask,
}

/// A coordinator-inbox message with defaults.
pub(crate) fn new_message(
    run_id: &str,
    from: &str,
    to: &str,
    msg_type: MessageType,
    subject: impl Into<String>,
    body: impl Into<String>,
) -> Message {
    Message {
        id: new_id(prefix::MESSAGE),
        seq: 0,
        run_id: run_id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        msg_type,
        subject: subject.into(),
        body: body.into(),
        priority: Priority::Normal,
        task_id: None,
        dispatch_id: None,
        so_run_id: None,
        options: Vec::new(),
        thread_id: None,
        payload: Value::Null,
        read: false,
        answered: false,
        created_at: now_ms(),
    }
}

/// Inserts `msg`, filling in its `seq`.
pub(crate) fn insert_message(conn: &Connection, mut msg: Message) -> Result<Message> {
    msg.seq = OrchStore::new(conn).insert_message(&msg)?;
    Ok(msg)
}

pub(crate) fn get_task(conn: &Connection, id: &str) -> Result<Task> {
    OrchStore::new(conn)
        .get_task(id)?
        .ok_or_else(|| OrchError::not_found(format!("Task {id} not found")))
}

pub(crate) fn get_dispatch(conn: &Connection, id: &str) -> Result<Dispatch> {
    OrchStore::new(conn)
        .get_dispatch(id)?
        .ok_or_else(|| OrchError::not_found(format!("Dispatch {id} not found")))
}

/// The task's most recent dispatch.
pub(crate) fn latest_dispatch(conn: &Connection, task_id: &str) -> Result<Option<Dispatch>> {
    Ok(OrchStore::new(conn)
        .list_dispatches_for_task(task_id)?
        .into_iter()
        .last())
}

/// The task's live dispatch, if any.
pub(crate) fn live_dispatch(conn: &Connection, task_id: &str) -> Result<Option<Dispatch>> {
    Ok(latest_dispatch(conn, task_id)?.filter(|d| d.status.is_live()))
}

/// Settles `d` as completed and completes its task (promoting dependents).
pub(crate) fn complete_dispatch(
    conn: &Connection,
    d: &mut Dispatch,
    result: Option<String>,
) -> Result<()> {
    d.status = DispatchStatus::Completed;
    if result.is_some() {
        d.result.clone_from(&result);
    }
    d.finished_at = Some(now_ms());
    OrchStore::new(conn).update_dispatch(d)?;
    dag::set_status(conn, &d.task_id, TaskStatus::Completed, result, false)?;
    Ok(())
}

/// Settles `d` as failed under the failure policy (module docs). Returns whether the breaker
/// tripped.
pub(crate) fn fail_dispatch(
    conn: &Connection,
    d: &mut Dispatch,
    result: Option<String>,
    on_failure: OnFailure,
) -> Result<bool> {
    let store = OrchStore::new(conn);
    d.status = DispatchStatus::Failed;
    if result.is_some() {
        d.result.clone_from(&result);
    }
    d.finished_at = Some(now_ms());
    store.update_dispatch(d)?;
    let mut task = get_task(conn, &d.task_id)?;
    let failures = dag::breaker_failures(conn, &task)?;
    let tripped = failures >= dag::BREAKER_LIMIT;
    if tripped {
        d.status = DispatchStatus::CircuitBroken;
        store.update_dispatch(d)?;
        task.status = TaskStatus::Failed;
        task.result = Some(format!(
            "Circuit breaker: task failed {} times in this attempt series",
            dag::BREAKER_LIMIT
        ));
    } else if on_failure == OnFailure::FailTask {
        task.status = TaskStatus::Failed;
        if result.is_some() {
            task.result = result;
        }
    } else if task.status == TaskStatus::Dispatched {
        task.status = TaskStatus::Ready;
    }
    task.updated_at = now_ms();
    store.update_task(&task)?;
    Ok(tripped)
}

/// Adds a high-priority escalation about `d` to the coordinator inbox.
pub(crate) fn escalate(
    conn: &Connection,
    d: &Dispatch,
    subject: impl Into<String>,
    body: impl Into<String>,
) -> Result<Message> {
    let mut msg = new_message(
        &d.run_id,
        &format!("dispatch:{}", d.id),
        COORDINATOR,
        MessageType::Escalation,
        subject,
        body,
    );
    msg.priority = Priority::High;
    msg.task_id = Some(d.task_id.clone());
    msg.dispatch_id = Some(d.id.clone());
    msg.so_run_id = Some(d.so_run_id.clone());
    insert_message(conn, msg)
}

/// Settles a live dispatch whose SO run reached a terminal `state` (ORCH-010/011/028).
/// Returns `false` when the dispatch was already settled (nothing changed).
pub(crate) fn settle_terminal(
    conn: &Connection,
    dispatch_id: &str,
    state: SoRunState,
    summary: Option<String>,
    error_kind: Option<String>,
) -> Result<bool> {
    let mut d = get_dispatch(conn, dispatch_id)?;
    if !d.status.is_live() {
        if d.so_state != state.as_str() {
            d.so_state = state.as_str().to_string();
            OrchStore::new(conn).update_dispatch(&d)?;
        }
        return Ok(false);
    }
    d.so_state = state.as_str().to_string();
    let task = get_task(conn, &d.task_id)?;
    if state == SoRunState::Succeeded {
        complete_dispatch(conn, &mut d, summary.clone())?;
        let mut msg = new_message(
            &d.run_id,
            &format!("dispatch:{}", d.id),
            COORDINATOR,
            MessageType::WorkerDone,
            format!("Worker run succeeded: {}", task.title),
            summary.unwrap_or_default(),
        );
        msg.task_id = Some(d.task_id.clone());
        msg.dispatch_id = Some(d.id.clone());
        msg.so_run_id = Some(d.so_run_id.clone());
        msg.payload = json!({ "outcome": "succeeded", "source": "so" });
        insert_message(conn, msg)?;
        return Ok(true);
    }
    let reason = match &error_kind {
        Some(kind) => format!("SO run {} {}", state.as_str(), kind),
        None => format!("SO run {}", state.as_str()),
    };
    let tripped = fail_dispatch(conn, &mut d, Some(reason), OnFailure::ReturnToReady)?;
    let mut body = format!(
        "SO run {} for task {} ended {}",
        d.so_run_id,
        d.task_id,
        state.as_str()
    );
    if let Some(kind) = &error_kind {
        body.push_str(&format!(" (error: {kind})"));
    }
    if tripped {
        body.push_str(&format!(
            ". The task failed {} times; the circuit breaker tripped and the task is failed.",
            dag::BREAKER_LIMIT
        ));
    } else {
        body.push_str(". The task is back to ready.");
    }
    escalate(
        conn,
        &d,
        format!("Worker run {}: {}", state.as_str(), task.title),
        body,
    )?;
    Ok(true)
}

/// Dispatch ids of `run_id` with an unanswered question in the coordinator inbox.
pub(crate) fn open_question_dispatches(conn: &Connection, run_id: &str) -> Result<HashSet<String>> {
    Ok(OrchStore::new(conn)
        .list_messages_for_run(run_id, COORDINATOR, false)?
        .into_iter()
        .filter(|m| m.msg_type == MessageType::Question && !m.answered)
        .filter_map(|m| m.dispatch_id)
        .collect())
}

/// Builds the task's list view with its display state (ORCH-013/018/026).
pub(crate) fn task_view(
    conn: &Connection,
    task: Task,
    open_questions: &HashSet<String>,
) -> Result<TaskView> {
    let latest = latest_dispatch(conn, &task.id)?;
    let display = match latest.as_ref().filter(|d| d.status.is_live()) {
        Some(d) if open_questions.contains(&d.id) || d.so_state == "waiting" => {
            "waiting".to_string()
        }
        Some(d) if d.so_state == "pending_review" && d.review_blocked => {
            "pending_review_blocked".to_string()
        }
        Some(d) if d.so_state == "pending_review" => "pending_review".to_string(),
        _ => task.status.as_str().to_string(),
    };
    let row = format_task_row(&task);
    Ok(TaskView {
        display,
        row,
        dispatch_id: latest.as_ref().map(|d| d.id.clone()),
        branch: latest.as_ref().and_then(|d| d.branch.clone()),
        check_results: latest
            .as_ref()
            .map(|d| d.check_results.clone())
            .unwrap_or_default(),
        failed_checks: latest
            .as_ref()
            .map(|d| d.failed_checks.clone())
            .unwrap_or_default(),
        task,
    })
}
