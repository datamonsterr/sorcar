//! Runs, tasks and decision gates (ORCH-001/002/017/022/023/025/026).

use crate::backend::{SoBackend, SoSession};
use crate::dag::{self, ConvergenceState, NewTask};
use crate::deps_flag::parse_deps_flag;
use crate::engine::state::{
    get_dispatch, get_task, live_dispatch, open_question_dispatches, task_view,
};
use crate::engine::types::{
    ConvergenceView, GateCreateInput, GateResolveInput, RunCreateInput, TaskCancelInput,
    TaskCreateInput, TaskListInput, TaskUpdateInput, TaskView,
};
use crate::engine::{NOTE_MAX_CHARS, Orchestrator, resolve_run, so_error};
use crate::error::{OrchError, Result};
use crate::model::{
    DispatchStatus, Gate, Run, RunStatus, Task, TaskStatus, new_id, now_ms, prefix,
};
use crate::store::OrchStore;

/// Result text of a cancelled task (ORCH-025).
pub const CANCELLED: &str = "cancelled";

fn non_blank(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn check_task_run(task: &Task, run: Option<&str>) -> Result<()> {
    match non_blank(run) {
        Some(r) if r != task.run_id => Err(OrchError::invalid(format!(
            "Task {} does not belong to run {r}",
            task.id
        ))),
        _ => Ok(()),
    }
}

impl<B: SoBackend> Orchestrator<B> {
    /// Creates a run bound to the caller; the newest run is the default for later commands
    /// (ORCH-001).
    pub async fn run_create(&self, input: RunCreateInput) -> Result<Run> {
        let objective = input.objective.trim().to_string();
        if objective.is_empty() {
            return Err(OrchError::invalid("Objective is required"));
        }
        let run = Run {
            id: new_id(prefix::RUN),
            objective,
            coordinator: non_blank(input.from.as_deref()).unwrap_or_else(|| "human".to_string()),
            status: RunStatus::Active,
            so_session_id: None,
            cwd: non_blank(input.cwd.as_deref()),
            created_at: now_ms(),
        };
        self.with_store(|conn| {
            OrchStore::new(conn).insert_run(&run)?;
            Ok(())
        })
        .await?;
        Ok(run)
    }

    /// Creates a task in the run's DAG (ORCH-002).
    pub async fn task_create(&self, input: TaskCreateInput) -> Result<Task> {
        let deps = match input.deps.as_deref() {
            Some(raw) => parse_deps_flag(raw)?,
            None => Vec::new(),
        };
        if input.spec.trim().is_empty() {
            return Err(OrchError::invalid("Spec is required"));
        }
        self.with_store(|conn| {
            let run = resolve_run(conn, input.run.as_deref())?;
            dag::create_task(
                conn,
                NewTask {
                    run_id: Some(run.id),
                    title: input.title,
                    spec: input.spec,
                    display_name: input.display_name,
                    deps,
                    parent: non_blank(input.parent.as_deref()),
                },
            )
        })
        .await
    }

    /// Lists the run's tasks with their display state and row text (ORCH-026).
    pub async fn task_list(&self, input: TaskListInput) -> Result<Vec<TaskView>> {
        let status = match non_blank(input.status.as_deref()) {
            Some(s) => Some(
                TaskStatus::parse(&s)
                    .ok_or_else(|| OrchError::invalid(format!("Invalid --status {s}")))?,
            ),
            None if input.ready => Some(TaskStatus::Ready),
            None => None,
        };
        self.with_store(|conn| {
            let run = resolve_run(conn, input.run.as_deref())?;
            let open = open_question_dispatches(conn, &run.id)?;
            OrchStore::new(conn)
                .list_tasks(Some(&run.id), status)?
                .into_iter()
                .map(|t| task_view(conn, t, &open))
                .collect()
        })
        .await
    }

    /// Updates a task: a passive note (ORCH-017), or status/result and/or deps.
    ///
    /// A note never wakes the coordinator inbox. Setting `ready` here is a coordinator action
    /// and starts a fresh breaker series (ORCH-011).
    pub async fn task_update(&self, input: TaskUpdateInput) -> Result<Task> {
        if input.note.is_some() && input.status.is_some() {
            return Err(OrchError::invalid(
                "--note is for passive worker updates and cannot be combined with --status.",
            ));
        }
        if let Some(note) = &input.note
            && note.chars().count() > NOTE_MAX_CHARS
        {
            return Err(OrchError::invalid(format!(
                "--note must be at most {NOTE_MAX_CHARS} characters"
            )));
        }
        let status = match non_blank(input.status.as_deref()) {
            Some(s) => Some(
                TaskStatus::parse(&s)
                    .ok_or_else(|| OrchError::invalid(format!("Invalid --status {s}")))?,
            ),
            None => None,
        };
        let deps = match input.deps.as_deref() {
            Some(raw) => Some(parse_deps_flag(raw)?),
            None => None,
        };
        self.with_store(|conn| {
            let mut task = get_task(conn, &input.id)?;
            check_task_run(&task, input.run.as_deref())?;
            if let Some(note) = input.note {
                task.note = Some(note);
                task.updated_at = now_ms();
                OrchStore::new(conn).update_task(&task)?;
                return Ok(task);
            }
            if let Some(deps) = deps {
                task = dag::replace_deps(conn, &task.id, deps)?;
            }
            if let Some(status) = status {
                task = dag::set_status(conn, &task.id, status, input.result, true)?;
            } else if input.result.is_some() {
                task.result = input.result;
                task.updated_at = now_ms();
                OrchStore::new(conn).update_task(&task)?;
            }
            Ok(task)
        })
        .await
    }

    /// Cancels a task: SO cancels its live run and that run's subtree; the dispatch fails and
    /// the task is failed with result `cancelled` (ORCH-025). A cancel is the coordinator's
    /// decision, so it fails the task directly and never trips the breaker itself.
    pub async fn task_cancel(&self, input: TaskCancelInput) -> Result<Task> {
        let (task, live) = self
            .with_store(|conn| {
                let task = get_task(conn, &input.task)?;
                check_task_run(&task, input.run.as_deref())?;
                Ok((task.clone(), live_dispatch(conn, &task.id)?))
            })
            .await?;
        if let Some(d) = &live {
            let session = self
                .session_for(&d.run_id, d.so_session_id.as_deref())
                .await?;
            session.cancel(&d.so_run_id).await.map_err(so_error)?;
        }
        self.with_store(|conn| {
            let store = OrchStore::new(conn);
            if let Some(d) = &live {
                let mut d = get_dispatch(conn, &d.id)?;
                if d.status.is_live() {
                    d.status = DispatchStatus::Failed;
                    d.so_state = "cancelled".to_string();
                    d.result = Some(CANCELLED.to_string());
                    d.finished_at = Some(now_ms());
                    store.update_dispatch(&d)?;
                }
            }
            let mut task = get_task(conn, &task.id)?;
            if task.status != TaskStatus::Completed {
                task.status = TaskStatus::Failed;
                task.result = Some(CANCELLED.to_string());
                task.updated_at = now_ms();
                store.update_task(&task)?;
            }
            Ok(task)
        })
        .await
    }

    /// Opens a decision gate on a task (ORCH-022).
    pub async fn gate_create(&self, input: GateCreateInput) -> Result<Gate> {
        if input.question.trim().is_empty() {
            return Err(OrchError::invalid("Question is required"));
        }
        self.with_store(|conn| dag::create_gate(conn, &input.task, input.question, input.options))
            .await
    }

    /// Resolves a decision gate; replays with the same answer succeed (ORCH-022).
    pub async fn gate_resolve(&self, input: GateResolveInput) -> Result<Gate> {
        self.with_store(|conn| dag::resolve_gate(conn, &input.id, &input.resolution))
            .await
    }

    /// DAG convergence and stuck detection for a run (ORCH-023).
    pub async fn convergence(&self, run: Option<String>) -> Result<ConvergenceView> {
        self.with_store(|conn| {
            let run = resolve_run(conn, run.as_deref())?;
            let c = dag::convergence(conn, &run.id)?;
            let state = match c.state {
                ConvergenceState::Empty => "empty",
                ConvergenceState::AllDone => "all_done",
                ConvergenceState::Stuck => "stuck",
                ConvergenceState::InProgress => "in_progress",
            };
            Ok(ConvergenceView {
                state: state.to_string(),
                message: c.message,
            })
        })
        .await
    }
}
