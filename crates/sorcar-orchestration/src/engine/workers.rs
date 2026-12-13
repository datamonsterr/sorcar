//! `worker-start`, `worker-list` and the idempotency ledger (ORCH-005/007/011/027/030).

use std::path::PathBuf;

use rusqlite::Connection;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sorcar_core::{DispatchId, RequestId, TaskId};

use crate::backend::{SoBackend, SoIsolation, SoSession, SpawnSpec};
use crate::dag::{self, NewTask};
use crate::deps_flag::parse_deps_flag;
use crate::engine::state::{get_dispatch, get_task};
use crate::engine::types::{DispatchReceipt, WorkerList, WorkerListInput, WorkerStartInput};
use crate::engine::{Orchestrator, non_blank_id, resolve_run, so_error};
use crate::error::{OrchError, Result, codes};
use crate::listing::validate_limit;
use crate::model::{
    Dispatch, DispatchStatus, Run, Task, TaskStatus, WorktreeMode, new_id, now_ms, prefix,
};
use crate::preamble::{PreambleParams, worker_prompt};
use crate::store::{OrchStore, RequestRecord};

/// Default `worker-list --limit`.
pub(super) const WORKER_LIST_DEFAULT_LIMIT: usize = 20;

/// Stable hash of a command's parameters without its `requestId` (FNV-1a 64 over canonical JSON
/// with sorted keys), stored in the idempotency ledger (ORCH-027).
pub(crate) fn params_hash<T: Serialize>(input: &T) -> Result<String> {
    let mut value = serde_json::to_value(input)?;
    if let Value::Object(map) = &mut value {
        map.remove("requestId");
    }
    let mut canonical = String::new();
    write_canonical(&value, &mut canonical);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in canonical.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Ok(format!("{hash:016x}"))
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (i, (k, v)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                write_canonical(v, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, v) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(v, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// The stored receipt for `request_id`, or `request_mismatch` when it was used with other
/// parameters or another command.
pub(crate) fn replay<R: DeserializeOwned>(
    conn: &Connection,
    request_id: &RequestId,
    method: &str,
    hash: &str,
) -> Result<Option<R>> {
    let Some(rec) = OrchStore::new(conn).get_request(request_id)? else {
        return Ok(None);
    };
    if rec.method != method || rec.params_hash != hash {
        return Err(OrchError::new(
            codes::REQUEST_MISMATCH,
            format!("Request {request_id} was already used with different parameters"),
        )
        .with_data(json!({ "requestId": request_id })));
    }
    Ok(Some(serde_json::from_str(&rec.receipt_json)?))
}

/// Records the receipt of a completed request.
pub(crate) fn record<R: Serialize>(
    conn: &Connection,
    request_id: &RequestId,
    method: &str,
    hash: &str,
    receipt: &R,
) -> Result<()> {
    OrchStore::new(conn).put_request(&RequestRecord {
        request_id: request_id.clone(),
        method: method.to_string(),
        params_hash: hash.to_string(),
        receipt_json: serde_json::to_string(receipt)?,
        created_at: now_ms(),
    })
}

fn non_blank(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

enum Prepared {
    Replay(DispatchReceipt),
    Start(Box<(Run, Task, u32)>),
}

/// Validation and task resolution for `worker-start`, before any SO call.
fn prepare_start(
    conn: &Connection,
    input: &WorkerStartInput,
    request: Option<&(RequestId, String)>,
    deps: Vec<TaskId>,
) -> Result<Prepared> {
    if let Some((rid, hash)) = request
        && let Some(receipt) = replay(conn, rid, "worker_start", hash)?
    {
        return Ok(Prepared::Replay(receipt));
    }
    let store = OrchStore::new(conn);
    let retry = match non_blank_id(input.retry_of.as_ref()) {
        Some(id) => Some(get_dispatch(conn, &id)?),
        None => None,
    };
    let task_id = if let Some(id) = non_blank_id(input.task.as_ref()) {
        id
    } else if let Some(spec) = input.spec.as_deref().filter(|s| !s.trim().is_empty()) {
        let run = resolve_run(conn, input.run.as_ref())?;
        dag::create_task(
            conn,
            NewTask {
                run_id: Some(run.id),
                title: input.task_title.clone(),
                spec: spec.to_string(),
                display_name: None,
                deps,
                parent: non_blank_id(input.parent.as_ref()),
            },
        )?
        .id
    } else if let Some(r) = &retry {
        r.task_id.clone()
    } else {
        return Err(OrchError::invalid("--task or --spec is required"));
    };
    let task = get_task(conn, &task_id)?;
    if let Some(run) = non_blank_id(input.run.as_ref())
        && run != task.run_id
    {
        return Err(OrchError::invalid(format!(
            "Task {} does not belong to run {run}",
            task.id
        )));
    }
    if let Some(r) = &retry
        && r.task_id != task.id
    {
        return Err(OrchError::invalid(format!(
            "Dispatch {} does not belong to task {}",
            r.id, task.id
        )));
    }
    let failures = dag::breaker_failures(conn, &task)?;
    if failures >= dag::BREAKER_LIMIT {
        return Err(OrchError::new(
            codes::CIRCUIT_BROKEN,
            format!(
                "Task {} failed {} times; its circuit breaker is open. Set it back to ready \
                 (task-update --status ready) to start a new attempt series.",
                task.id,
                dag::BREAKER_LIMIT
            ),
        )
        .with_data(json!({ "taskId": task.id, "failures": failures })));
    }
    let dispatchable =
        task.status == TaskStatus::Ready || (retry.is_some() && task.status == TaskStatus::Failed);
    if !dispatchable {
        let mut unmet = Vec::new();
        for dep in &task.deps {
            match store.get_task(dep)? {
                Some(t) if t.status == TaskStatus::Completed => {}
                _ => unmet.push(dep.clone()),
            }
        }
        return Err(OrchError::new(
            codes::TASK_NOT_READY,
            format!("Task {} is not ready (status: {})", task.id, task.status),
        )
        .with_data(json!({
            "taskId": task.id,
            "status": task.status.as_str(),
            "unmetDependencies": unmet,
        })));
    }
    let run = store
        .get_run(&task.run_id)?
        .ok_or_else(|| OrchError::not_found(format!("Run {} not found", task.run_id)))?;
    let attempt = u32::try_from(store.list_dispatches_for_task(&task.id)?.len())
        .unwrap_or(u32::MAX)
        .saturating_add(1);
    Ok(Prepared::Start(Box::new((run, task, attempt))))
}

impl<B: SoBackend> Orchestrator<B> {
    /// Dispatches a task as one SO run (ORCH-005/007/011/027/030).
    ///
    /// The whole start is one serialised mutation: the store lock is held from validation
    /// through `spawn_agent` to recording the dispatch, so events for the new run wait for the
    /// dispatch row and two starts cannot both claim the task.
    #[expect(
        clippy::too_many_lines,
        reason = "QUAL-010: existing long function; split it when it next changes"
    )]
    pub async fn worker_start(&self, input: WorkerStartInput) -> Result<DispatchReceipt> {
        let model = non_blank(input.model.as_deref());
        let effort = non_blank(input.effort.as_deref());
        if effort.is_some() && model.is_none() {
            return Err(OrchError::invalid("--effort requires --model"));
        }
        let mode = match non_blank(input.worktree.as_deref()) {
            None => WorktreeMode::New,
            Some(w) => WorktreeMode::parse(&w).ok_or_else(|| {
                OrchError::invalid(format!("Invalid --worktree {w}: expected new or current"))
            })?,
        };
        if non_blank_id(input.task.as_ref()).is_some()
            && input.spec.as_deref().is_some_and(|s| !s.trim().is_empty())
        {
            return Err(OrchError::invalid("--task and --spec cannot be combined"));
        }
        let deps = match input.deps.as_deref() {
            Some(raw) => parse_deps_flag(raw)?,
            None => Vec::new(),
        };
        let request = match non_blank_id(input.request_id.as_ref()) {
            Some(id) => Some((id, params_hash(&input)?)),
            None => None,
        };
        let harness = non_blank(input.harness.as_deref()).filter(|h| h != "auto");

        let guard = self.store.lock().await;
        let prepared = prepare_start(guard.conn(), &input, request.as_ref(), deps)?;
        let (mut run, task, attempt) = match prepared {
            Prepared::Replay(receipt) => return Ok(receipt),
            Prepared::Start(start) => *start,
        };
        let (session, opened) = self.run_session(&run).await?;
        if opened {
            run.so_session_id = Some(session.session_id());
            OrchStore::new(guard.conn()).update_run(&run)?;
        }
        let dispatch_id = DispatchId::from(new_id(prefix::DISPATCH));
        let prompt = worker_prompt(
            &PreambleParams {
                run_id: &run.id,
                task_id: &task.id,
                dispatch_id: &dispatch_id,
            },
            &task.spec,
        );
        let spec = SpawnSpec {
            machine: non_blank(input.machine.as_deref()),
            prompt,
            harness: harness.clone(),
            account: non_blank(input.account.as_deref()),
            model: model.clone(),
            effort,
            cwd: run.cwd.as_deref().map(PathBuf::from),
            isolation: match mode {
                WorktreeMode::New => SoIsolation::Worktree,
                WorktreeMode::Current => SoIsolation::None,
            },
            review: input.review,
            checks: input.checks.clone(),
            check_attempts: None,
            name: non_blank(input.name.as_deref()),
        };
        let spawned = session.spawn(spec).await.map_err(so_error)?;
        // Best effort: SO may already know the worktree and branch; otherwise the
        // worktree_created event fills them in.
        let info = session.get_run(&spawned.run_id, false).await.ok();

        let dispatch = Dispatch {
            id: dispatch_id,
            task_id: task.id.clone(),
            run_id: run.id.clone(),
            so_run_id: spawned.run_id.clone(),
            so_session_id: Some(session.session_id()),
            status: DispatchStatus::Dispatched,
            so_state: spawned.state.as_str().to_string(),
            attempt,
            harness: info.as_ref().and_then(|i| i.harness.clone()).or(harness),
            account: info
                .as_ref()
                .and_then(|i| i.account.clone())
                .or_else(|| non_blank(input.account.as_deref())),
            model: info.as_ref().and_then(|i| i.model.clone()).or(model),
            worktree_mode: mode,
            cwd: run.cwd.clone(),
            worktree: info.as_ref().and_then(|i| i.worktree.clone()),
            branch: info.as_ref().and_then(|i| i.branch.clone()),
            warnings: spawned.warnings.clone(),
            review: input.review,
            checks: input.checks.clone(),
            review_blocked: false,
            failed_checks: Vec::new(),
            check_results: Vec::new(),
            result: None,
            created_at: now_ms(),
            finished_at: None,
        };
        let receipt = DispatchReceipt {
            dispatch_id: dispatch.id.clone(),
            task_id: task.id.clone(),
            so_run_id: spawned.run_id,
            warnings: spawned.warnings,
            branch: dispatch.branch.clone(),
        };
        let conn = guard.conn();
        let store = OrchStore::new(conn);
        store.insert_dispatch(&dispatch)?;
        let mut task = task;
        task.status = TaskStatus::Dispatched;
        task.updated_at = now_ms();
        store.update_task(&task)?;
        if let Some((rid, hash)) = &request {
            record(conn, rid, "worker_start", hash, &receipt)?;
        }
        Ok(receipt)
    }

    /// Lists the run's dispatches, newest first (ORCH-026).
    pub async fn worker_list(&self, input: WorkerListInput) -> Result<WorkerList> {
        let limit = validate_limit(input.limit.unwrap_or(WORKER_LIST_DEFAULT_LIMIT))?;
        self.with_store(|conn| {
            let run = resolve_run(conn, input.run.as_ref())?;
            let mut all = OrchStore::new(conn).list_dispatches_for_run(&run.id)?;
            all.reverse();
            all.truncate(limit);
            Ok(all)
        })
        .await
    }
}
