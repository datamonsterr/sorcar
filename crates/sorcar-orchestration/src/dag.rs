//! Pure DAG, decision-gate, circuit-breaker, and convergence policy over [`OrchStore`].

#[cfg(test)]
mod tests;

use std::collections::{HashSet, VecDeque};

use rusqlite::Connection;
use sorcar_core::{GateId, RunId, TaskId};

use crate::error::{OrchError, Result, codes};
use crate::model::{DispatchStatus, Gate, GateStatus, Task, TaskStatus, new_id, now_ms, prefix};
use crate::store::OrchStore;

/// Maximum consecutive failures in an attempt series before the circuit breaker trips (ORCH-011).
pub const BREAKER_LIMIT: u32 = 3;

/// Parameters for creating a new task in a run's DAG.
#[derive(Debug, Clone, Default)]
pub struct NewTask {
    /// Owning run id; required.
    pub run_id: Option<RunId>,
    /// Optional explicit title; defaults to the first line of `spec`.
    pub title: Option<String>,
    /// Task specification/brief.
    pub spec: String,
    /// Optional display name.
    pub display_name: Option<String>,
    /// Dependency task ids within the same run.
    pub deps: Vec<TaskId>,
    /// Optional parent task id within the same run.
    pub parent: Option<TaskId>,
}

/// High-level state of a run's task DAG (ORCH-023).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvergenceState {
    /// The run has no tasks.
    Empty,
    /// Every task is completed or failed, with no active or blocked tasks.
    AllDone,
    /// No active tasks remain, and at least one task is blocked on a decision gate.
    Stuck,
    /// At least one task is pending, ready, or dispatched.
    InProgress,
}

impl ConvergenceState {
    /// Wire name (`empty`, `all_done`, `stuck`, `in_progress`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::AllDone => "all_done",
            Self::Stuck => "stuck",
            Self::InProgress => "in_progress",
        }
    }
}

/// Result of evaluating DAG convergence for a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Convergence {
    /// Convergence state.
    pub state: ConvergenceState,
    /// Diagnostic message when stuck.
    pub message: Option<String>,
}

/// Creates a task in a run, validating run ownership and dependencies (ORCH-002).
pub fn create_task(conn: &Connection, input: NewTask) -> Result<Task> {
    let store = OrchStore::new(conn);
    let run_id: RunId = input
        .run_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| OrchError::invalid("Run is required"))?
        .into();

    store
        .get_run(&run_id)?
        .ok_or_else(|| OrchError::not_found(format!("Run {run_id} not found")))?;

    if let Some(parent_id) = input.parent.as_ref() {
        let parent = store
            .get_task(parent_id)?
            .ok_or_else(|| OrchError::not_found(format!("Parent task {parent_id} not found")))?;
        if parent.run_id != run_id {
            return Err(OrchError::invalid(format!(
                "Parent task {parent_id} must belong to run {run_id}"
            )));
        }
    }

    let deps = dedup_preserving_order(input.deps);
    let mut all_completed = true;
    for dep_id in &deps {
        let dep = store
            .get_task(dep_id)?
            .ok_or_else(|| OrchError::not_found(format!("Dependency task {dep_id} not found")))?;
        if dep.run_id != run_id {
            return Err(OrchError::invalid(format!(
                "Dependency task {dep_id} must belong to run {run_id}"
            )));
        }
        if dep.status != TaskStatus::Completed {
            all_completed = false;
        }
    }

    let title = derive_title(input.title.as_deref(), &input.spec);
    let display_name = input
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let now = now_ms();
    let task = Task {
        id: new_id(prefix::TASK).into(),
        run_id,
        title,
        spec: input.spec,
        display_name,
        status: if all_completed {
            TaskStatus::Ready
        } else {
            TaskStatus::Pending
        },
        deps,
        parent: input.parent,
        result: None,
        note: None,
        attempt_series: 0,
        created_at: now,
        updated_at: now,
    };
    store.insert_task(&task)?;
    Ok(task)
}

/// Promotes any pending tasks in `run_id` whose dependencies are all completed (ORCH-003, ORCH-022).
///
/// Tasks with at least one pending decision gate move to [`TaskStatus::Blocked`]; others move to
/// [`TaskStatus::Ready`]. Returns the tasks that were promoted.
pub fn promote_dependents(conn: &Connection, run_id: &RunId) -> Result<Vec<Task>> {
    let store = OrchStore::new(conn);
    let pending = store.list_tasks(Some(run_id), Some(TaskStatus::Pending))?;
    let mut promoted = Vec::new();
    for mut task in pending {
        if !all_deps_completed(&store, &task.deps)? {
            continue;
        }
        task.status = if has_pending_gate(&store, &task.id)? {
            TaskStatus::Blocked
        } else {
            TaskStatus::Ready
        };
        task.updated_at = now_ms();
        store.update_task(&task)?;
        promoted.push(task);
    }
    Ok(promoted)
}

/// Promotes dependents of `task_id`'s run after `task_id` completes (ORCH-003).
pub fn on_task_completed(conn: &Connection, task_id: &TaskId) -> Result<Vec<Task>> {
    let store = OrchStore::new(conn);
    let task = store
        .get_task(task_id)?
        .ok_or_else(|| OrchError::not_found(format!("Task {task_id} not found")))?;
    promote_dependents(conn, &task.run_id)
}

/// Replaces `task_id`'s dependencies, refusing cycles with [`codes::CONFLICT`] (ORCH-003).
pub fn replace_deps(conn: &Connection, task_id: &TaskId, new_deps: Vec<TaskId>) -> Result<Task> {
    let store = OrchStore::new(conn);
    let mut task = store
        .get_task(task_id)?
        .ok_or_else(|| OrchError::not_found(format!("Task {task_id} not found")))?;
    let deps = dedup_preserving_order(new_deps);

    for dep_id in &deps {
        if dep_id == task_id {
            return Err(OrchError::new(
                codes::CONFLICT,
                format!("Dependency cycle detected for task {task_id}"),
            ));
        }
        let dep = store
            .get_task(dep_id)?
            .ok_or_else(|| OrchError::not_found(format!("Dependency task {dep_id} not found")))?;
        if dep.run_id != task.run_id {
            return Err(OrchError::invalid(format!(
                "Dependency task {dep_id} must belong to run {}",
                task.run_id
            )));
        }
    }

    if creates_cycle(&store, task_id, &deps)? {
        return Err(OrchError::new(
            codes::CONFLICT,
            format!("Dependency cycle detected for task {task_id}"),
        ));
    }

    store.replace_deps(task_id, &deps)?;
    task.deps = deps;

    if matches!(
        task.status,
        TaskStatus::Pending | TaskStatus::Ready | TaskStatus::Blocked
    ) {
        let deps_met = all_deps_completed(&store, &task.deps)?;
        task.status = if !deps_met {
            TaskStatus::Pending
        } else if has_pending_gate(&store, &task.id)? {
            TaskStatus::Blocked
        } else {
            TaskStatus::Ready
        };
    }
    task.updated_at = now_ms();
    store.update_task(&task)?;
    Ok(task)
}

/// Transitions a task's status, starting a fresh circuit-breaker series when `by_coordinator` sets
/// it to [`TaskStatus::Ready`], and promoting dependents when set to [`TaskStatus::Completed`].
pub fn set_status(
    conn: &Connection,
    task_id: &TaskId,
    status: TaskStatus,
    result: Option<String>,
    by_coordinator: bool,
) -> Result<Task> {
    let store = OrchStore::new(conn);
    let mut task = store
        .get_task(task_id)?
        .ok_or_else(|| OrchError::not_found(format!("Task {task_id} not found")))?;

    if status == TaskStatus::Ready && by_coordinator {
        let dispatches = store.list_dispatches_for_task(task_id)?;
        task.attempt_series = u32::try_from(dispatches.len()).unwrap_or(u32::MAX);
    }

    task.status = status;
    if result.is_some() {
        task.result = result;
    }
    task.updated_at = now_ms();
    store.update_task(&task)?;

    if status == TaskStatus::Completed {
        promote_dependents(conn, &task.run_id)?;
    }

    Ok(task)
}

/// Opens a decision gate on `task_id`, moving a `ready` task to `blocked` (ORCH-022).
pub fn create_gate(
    conn: &Connection,
    task_id: &TaskId,
    question: String,
    options: Vec<String>,
) -> Result<Gate> {
    let store = OrchStore::new(conn);
    let mut task = store
        .get_task(task_id)?
        .ok_or_else(|| OrchError::not_found(format!("Task {task_id} not found")))?;

    let gate = Gate {
        id: new_id(prefix::GATE).into(),
        run_id: task.run_id.clone(),
        task_id: task.id.clone(),
        question,
        options,
        status: GateStatus::Pending,
        resolution: None,
        created_at: now_ms(),
    };
    store.insert_gate(&gate)?;

    if task.status == TaskStatus::Ready {
        task.status = TaskStatus::Blocked;
        task.updated_at = now_ms();
        store.update_task(&task)?;
    }

    Ok(gate)
}

/// Resolves a decision gate (ORCH-022).
///
/// Replaying the same answer succeeds idempotently; a different answer fails with
/// [`codes::ANSWER_CONFLICT`]. Once all pending gates for a `blocked` task are resolved, the task
/// moves to `ready` if its dependencies are met (or `pending` otherwise).
pub fn resolve_gate(conn: &Connection, gate_id: &GateId, resolution: &str) -> Result<Gate> {
    let store = OrchStore::new(conn);
    let mut gate = store
        .get_gate(gate_id)?
        .ok_or_else(|| OrchError::not_found(format!("Gate {gate_id} not found")))?;

    if gate.status == GateStatus::Resolved {
        if gate.resolution.as_deref() == Some(resolution) {
            return Ok(gate);
        }
        return Err(OrchError::new(
            codes::ANSWER_CONFLICT,
            format!(
                "Gate {gate_id} is already resolved with resolution: {}",
                gate.resolution.as_deref().unwrap_or("")
            ),
        ));
    }

    gate.status = GateStatus::Resolved;
    gate.resolution = Some(resolution.to_string());
    store.update_gate(&gate)?;

    if let Some(mut task) = store.get_task(&gate.task_id)?
        && task.status == TaskStatus::Blocked
        && !has_pending_gate(&store, &task.id)?
    {
        task.status = if all_deps_completed(&store, &task.deps)? {
            TaskStatus::Ready
        } else {
            TaskStatus::Pending
        };
        task.updated_at = now_ms();
        store.update_task(&task)?;
    }

    Ok(gate)
}

/// Evaluates DAG convergence and stuck detection for `run_id` (ORCH-023).
pub fn convergence(conn: &Connection, run_id: &RunId) -> Result<Convergence> {
    let store = OrchStore::new(conn);
    let tasks = store.list_tasks(Some(run_id), None)?;
    if tasks.is_empty() {
        return Ok(Convergence {
            state: ConvergenceState::Empty,
            message: None,
        });
    }

    let mut active = 0usize;
    let mut blocked = 0usize;
    for task in &tasks {
        match task.status {
            TaskStatus::Pending | TaskStatus::Ready | TaskStatus::Dispatched => active += 1,
            TaskStatus::Blocked => blocked += 1,
            TaskStatus::Completed | TaskStatus::Failed => {}
        }
    }

    if active == 0 && blocked == 0 {
        return Ok(Convergence {
            state: ConvergenceState::AllDone,
            message: None,
        });
    }

    if active == 0 && blocked > 0 {
        return Ok(Convergence {
            state: ConvergenceState::Stuck,
            message: Some(format!(
                "Stuck: {blocked} tasks blocked with no active tasks. Resolve decision gates to continue."
            )),
        });
    }

    Ok(Convergence {
        state: ConvergenceState::InProgress,
        message: None,
    })
}

/// Counts failed or circuit-broken dispatches for `task` in its current breaker series (ORCH-011).
pub fn breaker_failures(conn: &Connection, task: &Task) -> Result<u32> {
    let store = OrchStore::new(conn);
    let dispatches = store.list_dispatches_for_task(&task.id)?;
    let count = dispatches
        .into_iter()
        .filter(|d| {
            d.attempt > task.attempt_series
                && matches!(
                    d.status,
                    DispatchStatus::Failed | DispatchStatus::CircuitBroken
                )
        })
        .count();
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

fn all_deps_completed(store: &OrchStore<'_>, deps: &[TaskId]) -> Result<bool> {
    for dep_id in deps {
        let Some(dep) = store.get_task(dep_id)? else {
            return Ok(false);
        };
        if dep.status != TaskStatus::Completed {
            return Ok(false);
        }
    }
    Ok(true)
}

fn has_pending_gate(store: &OrchStore<'_>, task_id: &TaskId) -> Result<bool> {
    let gates = store.list_gates_for_task(task_id)?;
    Ok(gates.iter().any(|g| g.status == GateStatus::Pending))
}

fn creates_cycle(store: &OrchStore<'_>, target_id: &TaskId, new_deps: &[TaskId]) -> Result<bool> {
    let mut visited = HashSet::new();
    let mut queue: VecDeque<TaskId> = new_deps.iter().cloned().collect();
    while let Some(cur) = queue.pop_front() {
        if &cur == target_id {
            return Ok(true);
        }
        if !visited.insert(cur.clone()) {
            continue;
        }
        if let Some(task) = store.get_task(&cur)? {
            for dep in task.deps {
                if !visited.contains(&dep) {
                    queue.push_back(dep);
                }
            }
        }
    }
    Ok(false)
}

fn dedup_preserving_order(items: Vec<TaskId>) -> Vec<TaskId> {
    let mut seen = HashSet::with_capacity(items.len());
    items
        .into_iter()
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

fn derive_title(explicit: Option<&str>, spec: &str) -> String {
    if let Some(t) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return t.to_string();
    }
    spec.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_string()
}
