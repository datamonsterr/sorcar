//! Headless board view-model for the future GPUI orchestration board.
//!
//! [`BoardModel::build`] computes a pure, serialisable snapshot from a SQLite store connection
//! without pulling in any UI crates.

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sorcar_core::{DispatchId, RunId, SoRunId, TaskId};

use crate::dag;
use crate::engine::COORDINATOR;
use crate::error::{OrchError, Result};
use crate::model::{Dispatch, MessageType, Priority, RunStatus, Task, TaskStatus};
use crate::store::OrchStore;

const INBOX_SUBJECT_LIMIT: usize = 5;

const COLUMN_ORDER: [(TaskStatus, &str); 6] = [
    (TaskStatus::Pending, "Pending"),
    (TaskStatus::Ready, "Ready"),
    (TaskStatus::Blocked, "Blocked"),
    (TaskStatus::Dispatched, "In Progress"),
    (TaskStatus::Completed, "Completed"),
    (TaskStatus::Failed, "Failed"),
];

/// Full headless board snapshot for one orchestration run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardModel {
    /// Run metadata and DAG convergence header.
    pub run: BoardRunHeader,
    /// Columns in fixed workflow order: `pending`, `ready`, `blocked`, `dispatched`, `completed`, `failed`.
    pub columns: Vec<BoardColumn>,
    /// Unread coordinator inbox summary.
    pub inbox: BoardInboxSummary,
}

/// Header describing the run and its DAG convergence state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardRunHeader {
    /// Run id (`run_...`).
    pub id: RunId,
    /// What the run should achieve.
    pub objective: String,
    /// Coordinator handle bound to the run.
    pub coordinator: String,
    /// Run lifecycle status.
    pub status: RunStatus,
    /// DAG convergence state (`empty`, `all_done`, `stuck`, `in_progress`).
    pub convergence: BoardConvergence,
}

/// DAG convergence summary for the run header (ORCH-023).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardConvergence {
    /// `empty`, `all_done`, `stuck`, or `in_progress`.
    pub state: String,
    /// Diagnostic message when `stuck`.
    pub message: Option<String>,
}

/// One column on the Kanban board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardColumn {
    /// Task status represented by this column.
    pub status: TaskStatus,
    /// Human-readable column heading (e.g. `"In Progress"` for `dispatched`).
    pub title: String,
    /// Task cards currently in this status.
    pub cards: Vec<BoardCard>,
}

/// Dependency summary displayed on a task card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardDep {
    /// Dependency task id.
    pub task_id: TaskId,
    /// Current status of the dependency task.
    pub status: TaskStatus,
}

/// Live SO dispatch summary attached to an active card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardDispatch {
    /// Dispatch id (`ctx_...`).
    pub id: DispatchId,
    /// SO run id.
    pub so_run_id: SoRunId,
    /// Mirrored SO run state (`running`, `waiting`, `pending_review`, ...).
    pub so_state: String,
    /// Harness name, if known.
    pub harness: Option<String>,
    /// Account name, if known.
    pub account: Option<String>,
    /// Model ref, if known.
    pub model: Option<String>,
    /// SO git branch, when isolated.
    pub branch: Option<String>,
    /// SO git worktree path, when isolated.
    pub worktree: Option<String>,
}

/// Status, review, warning, or retry-attempt badge on a card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BoardBadge {
    /// Live worker has an unanswered question waiting for coordinator reply.
    QuestionWaiting,
    /// Live worker is at SO's review gate with no failed checks.
    ReviewPending,
    /// Live worker is at SO's review gate with failing checks.
    #[serde(rename_all = "camelCase")]
    ReviewBlocked {
        /// Names of checks that failed.
        failed_checks: Vec<String>,
    },
    /// Non-fatal SO spawn warnings (e.g. dirty tree).
    #[serde(rename_all = "camelCase")]
    Warnings {
        /// Warning messages.
        messages: Vec<String>,
    },
    /// Attempt counter within the task's active circuit-breaker series.
    #[serde(rename_all = "camelCase")]
    Attempt {
        /// 1-based attempt count within the current series.
        attempt: u32,
        /// Circuit-breaker failure limit.
        limit: u32,
    },
}

/// One task card on the board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardCard {
    /// Task id (`task_...`).
    pub task_id: TaskId,
    /// Card title (`display_name` when set and non-blank, otherwise `task.title`).
    pub title: String,
    /// Underlying task status.
    pub status: TaskStatus,
    /// Effective display state (`waiting`, `pending_review`, `pending_review_blocked`, or `status`).
    pub display: String,
    /// Dependencies with their current statuses.
    pub deps: Vec<BoardDep>,
    /// Live dispatch details, when a dispatch is currently live.
    pub live_dispatch: Option<BoardDispatch>,
    /// Attention, warning, and attempt badges.
    pub badges: Vec<BoardBadge>,
    /// Latest passive worker note (ORCH-017).
    pub note: Option<String>,
}

/// Summary of unread coordinator inbox mail for the run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardInboxSummary {
    /// Total unread coordinator messages.
    pub unread_count: usize,
    /// Unread coordinator messages with `high` or `urgent` priority.
    pub unread_high_priority_count: usize,
    /// Subjects of the oldest unread messages, capped at 5.
    pub oldest_unread_subjects: Vec<String>,
}

/// Derives a task's display state from its status, latest dispatch, and open questions.
pub(crate) fn display_state(
    status: TaskStatus,
    latest_dispatch: Option<&Dispatch>,
    open_questions: &HashSet<DispatchId>,
) -> String {
    match latest_dispatch.filter(|d| d.status.is_live()) {
        Some(d) if open_questions.contains(&d.id) || d.so_state == "waiting" => {
            "waiting".to_string()
        }
        Some(d) if d.so_state == "pending_review" && d.review_blocked => {
            "pending_review_blocked".to_string()
        }
        Some(d) if d.so_state == "pending_review" => "pending_review".to_string(),
        _ => status.as_str().to_string(),
    }
}

impl BoardModel {
    /// Builds a complete board snapshot for `run_id` from `conn`.
    pub fn build(conn: &Connection, run_id: &RunId) -> Result<Self> {
        let store = OrchStore::new(conn);
        let run = store
            .get_run(run_id)?
            .ok_or_else(|| OrchError::not_found(format!("Run {run_id} not found")))?;
        let conv = dag::convergence(conn, &run.id)?;
        let tasks = store.list_tasks(Some(&run.id), None)?;
        let dispatches = store.list_dispatches_for_run(&run.id)?;
        let messages = store.list_messages_for_run(&run.id, COORDINATOR, false)?;

        let mut open_questions = HashSet::new();
        let mut unread_count = 0usize;
        let mut unread_high_priority_count = 0usize;
        let mut oldest_unread_subjects = Vec::new();
        for msg in &messages {
            if msg.msg_type == MessageType::Question
                && !msg.answered
                && let Some(did) = &msg.dispatch_id
            {
                open_questions.insert(did.clone());
            }
            if !msg.read {
                unread_count += 1;
                if matches!(msg.priority, Priority::High | Priority::Urgent) {
                    unread_high_priority_count += 1;
                }
                if oldest_unread_subjects.len() < INBOX_SUBJECT_LIMIT {
                    oldest_unread_subjects.push(msg.subject.clone());
                }
            }
        }

        let mut dispatches_by_task: HashMap<TaskId, Vec<Dispatch>> = HashMap::new();
        for d in dispatches {
            dispatches_by_task
                .entry(d.task_id.clone())
                .or_default()
                .push(d);
        }
        for list in dispatches_by_task.values_mut() {
            list.sort_by_key(|d| d.attempt);
        }

        let tasks_by_id: HashMap<&TaskId, &Task> = tasks.iter().map(|t| (&t.id, t)).collect();
        let mut cards_by_status: HashMap<TaskStatus, Vec<BoardCard>> = HashMap::new();
        for task in &tasks {
            let task_dispatches = dispatches_by_task
                .get(&task.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let card = build_card(&store, task, &tasks_by_id, task_dispatches, &open_questions)?;
            cards_by_status.entry(task.status).or_default().push(card);
        }

        let columns = COLUMN_ORDER
            .iter()
            .map(|(status, title)| BoardColumn {
                status: *status,
                title: (*title).to_string(),
                cards: cards_by_status.remove(status).unwrap_or_default(),
            })
            .collect();

        Ok(Self {
            run: BoardRunHeader {
                id: run.id,
                objective: run.objective,
                coordinator: run.coordinator,
                status: run.status,
                convergence: BoardConvergence {
                    state: conv.state.as_str().to_string(),
                    message: conv.message,
                },
            },
            columns,
            inbox: BoardInboxSummary {
                unread_count,
                unread_high_priority_count,
                oldest_unread_subjects,
            },
        })
    }
}

fn build_card(
    store: &OrchStore<'_>,
    task: &Task,
    tasks_by_id: &HashMap<&TaskId, &Task>,
    task_dispatches: &[Dispatch],
    open_questions: &HashSet<DispatchId>,
) -> Result<BoardCard> {
    let title = task
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&task.title)
        .to_string();

    let mut deps = Vec::with_capacity(task.deps.len());
    for dep_id in &task.deps {
        let status = match tasks_by_id.get(dep_id).copied() {
            Some(dep) => dep.status,
            None => {
                store
                    .get_task(dep_id)?
                    .ok_or_else(|| {
                        OrchError::not_found(format!("Dependency task {dep_id} not found"))
                    })?
                    .status
            }
        };
        deps.push(BoardDep {
            task_id: dep_id.clone(),
            status,
        });
    }

    let latest = task_dispatches.last();
    let display = display_state(task.status, latest, open_questions);
    let live = latest.filter(|d| d.status.is_live());

    let mut badges = Vec::new();
    if let Some(d) = live {
        match display.as_str() {
            "waiting" => badges.push(BoardBadge::QuestionWaiting),
            "pending_review" => badges.push(BoardBadge::ReviewPending),
            "pending_review_blocked" => badges.push(BoardBadge::ReviewBlocked {
                failed_checks: d.failed_checks.clone(),
            }),
            _ => {}
        }
        if !d.warnings.is_empty() {
            badges.push(BoardBadge::Warnings {
                messages: d.warnings.clone(),
            });
        }
    }

    let attempts_in_series = task_dispatches
        .iter()
        .filter(|d| d.attempt > task.attempt_series)
        .count();
    if task.status != TaskStatus::Completed && attempts_in_series > 0 {
        badges.push(BoardBadge::Attempt {
            attempt: u32::try_from(attempts_in_series).unwrap_or(u32::MAX),
            limit: dag::BREAKER_LIMIT,
        });
    }

    let live_dispatch = live.map(|d| BoardDispatch {
        id: d.id.clone(),
        so_run_id: d.so_run_id.clone(),
        so_state: d.so_state.clone(),
        harness: d.harness.clone(),
        account: d.account.clone(),
        model: d.model.clone(),
        branch: d.branch.clone(),
        worktree: d.worktree.clone(),
    });

    Ok(BoardCard {
        task_id: task.id.clone(),
        title,
        status: task.status,
        display,
        deps,
        live_dispatch,
        badges,
        note: task.note.clone(),
    })
}
