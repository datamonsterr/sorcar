//! Engine tests against [`FakeBackend`] and an in-memory store.

mod events;
mod mail;
mod review;
mod tasks;
mod workers;

use std::sync::Arc;

use serde_json::{Value, json};
use sorcar_core::store::Store;
use sorcar_core::{DispatchId, TaskId};

use crate::backend::{SO_DEPTH_LIMIT, SoError, SoEvent, SoEventKind};
use crate::engine::types::*;
use crate::engine::{COORDINATOR, Orchestrator, so_error};
use crate::error::codes;
use crate::fake::FakeBackend;
use crate::model::{Dispatch, Message, Run, Task};
use crate::store::OrchStore;

type Orch = Arc<Orchestrator<FakeBackend>>;

#[cfg(debug_assertions)]
#[tokio::test]
#[should_panic(expected = "cannot acquire Store while holding Sessions")]
async fn qual_014_sessions_then_store_panics() {
    let (orchestrator, _) = setup();
    // The block_on future has no Tokio task ID. Exercise the check in a spawned task.
    if let Err(error) = tokio::spawn(async move {
        let _sessions = orchestrator.sessions.lock().await;
        tokio::task::yield_now().await;
        let _store = orchestrator.store.lock().await;
    })
    .await
    {
        std::panic::resume_unwind(error.into_panic());
    }
}

#[cfg(debug_assertions)]
#[tokio::test]
#[should_panic(expected = "cannot acquire Store while holding Sessions")]
async fn qual_014_root_future_inversion_panics() {
    let (orchestrator, _) = setup();
    let _sessions = orchestrator.sessions.lock().await;
    tokio::task::yield_now().await;
    let _store = orchestrator.store.lock().await;
}

#[test]
fn qual_001_rpc_error_keeps_so_message_and_code() {
    let err = so_error(SoError::Rpc {
        code: SO_DEPTH_LIMIT,
        message: "too deep".into(),
    });

    assert_eq!(err.code, codes::SO_ERROR);
    assert_eq!(err.message, "too deep");
    assert_eq!(err.data, Some(json!({ "soCode": SO_DEPTH_LIMIT })));
}

#[tokio::test]
async fn qual_014_store_then_sessions_ok() {
    let (orchestrator, _) = setup();
    tokio::spawn(async move {
        let store = orchestrator.store.lock().await;
        let sessions = orchestrator.sessions.lock().await;
        let operator = orchestrator.operator.lock().await;
        drop(store);

        let child = Arc::clone(&orchestrator);
        tokio::spawn(async move {
            let _store = child.store.lock().await;
        })
        .await
        .unwrap();

        drop(operator);
        drop(sessions);
        let _store = orchestrator.store.lock().await;
    })
    .await
    .unwrap();
}

fn setup() -> (Orch, FakeBackend) {
    let fake = FakeBackend::new();
    let store = Store::open_in_memory().unwrap();
    (Orchestrator::new(fake.clone(), store), fake)
}

async fn new_run(o: &Orch) -> Run {
    o.run_create(RunCreateInput {
        objective: "ship X".into(),
        from: Some("term_coord".into()),
        cwd: Some("/repo".into()),
    })
    .await
    .unwrap()
}

async fn new_task(o: &Orch, run: &Run, spec: &str) -> Task {
    o.task_create(TaskCreateInput {
        run: Some(run.id.clone()),
        spec: spec.into(),
        ..Default::default()
    })
    .await
    .unwrap()
}

async fn start(o: &Orch, task: &Task) -> DispatchReceipt {
    o.worker_start(WorkerStartInput {
        task: Some(task.id.clone()),
        ..Default::default()
    })
    .await
    .unwrap()
}

/// Run + ready task + live dispatch.
async fn dispatched(o: &Orch) -> (Run, Task, DispatchReceipt) {
    let run = new_run(o).await;
    let task = new_task(o, &run, "Implement the parser").await;
    let receipt = start(o, &task).await;
    (run, task, receipt)
}

fn event(so_run: &str, kind: &str, data: Value) -> SoEvent {
    SoEvent {
        id: format!("ev_{}", uuid::Uuid::new_v4().simple()).into(),
        session_id: "so_sess_1".into(),
        run_id: Some(so_run.into()),
        ts_ms: 1,
        kind: SoEventKind::from_wire(kind),
        data,
    }
}

async fn task_of(o: &Orch, id: &TaskId) -> Task {
    o.with_store(|c| Ok(OrchStore::new(c).get_task(id)?.unwrap()))
        .await
        .unwrap()
}

async fn dispatch_of(o: &Orch, id: &DispatchId) -> Dispatch {
    o.with_store(|c| Ok(OrchStore::new(c).get_dispatch(id)?.unwrap()))
        .await
        .unwrap()
}

async fn inbox_of(o: &Orch, run: &Run) -> Vec<Message> {
    o.with_store(|c| OrchStore::new(c).list_messages_for_run(&run.id, COORDINATOR, false))
        .await
        .unwrap()
}

async fn view_of(o: &Orch, run: &Run, task_id: &str) -> TaskView {
    o.task_list(TaskListInput {
        run: Some(run.id.clone()),
        ..Default::default()
    })
    .await
    .unwrap()
    .into_iter()
    .find(|v| v.task.id == task_id)
    .unwrap()
}

fn worker_done(r: &DispatchReceipt, outcome: Option<&str>, body: &str) -> SendInput {
    SendInput {
        from: Some(format!("dispatch:{}", r.dispatch_id)),
        msg_type: Some("worker_done".into()),
        subject: Some("done".into()),
        body: Some(body.into()),
        task_id: Some(r.task_id.clone()),
        dispatch_id: Some(r.dispatch_id.clone()),
        outcome: outcome.map(str::to_string),
        ..Default::default()
    }
}
