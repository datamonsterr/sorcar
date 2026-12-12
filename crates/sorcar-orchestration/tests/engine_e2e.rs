//! Engine-level end-to-end tests for [`Orchestrator<SupervisorBackend>`] against an in-process
//! SO supervisor (`so_supervisor::Supervisor`).
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod support;

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use so_core::proto::{AskParentParams, AskParentResult, METHOD_ASK_PARENT};
use sorcar_core::store::Store;
use sorcar_git::test_repo::hermetic_git_shell;
use sorcar_orchestration::backend::{SoBackend, SoRunState};
use sorcar_orchestration::engine::Orchestrator;
use sorcar_orchestration::engine::types::{
    AcceptInput, CheckInput, DispatchSelector, ReplyInput, RunCreateInput, TaskCancelInput,
    TaskCreateInput, TaskListInput, TaskView, WorkerListInput, WorkerStartInput,
};
use sorcar_orchestration::model::{Dispatch, DispatchStatus, MessageType, TaskStatus};
use sorcar_orchestration::so_backend::SupervisorBackend;
use support::{Env, PROMPT, WAIT_TIMEOUT, eventually, idle_script, ok_script};

type Engine = Arc<Orchestrator<SupervisorBackend>>;

fn open_engine(env: &Env, h: &so_supervisor::SupervisorHandle, store: Store) -> Engine {
    Orchestrator::new(env.backend(h), store)
}

async fn setup_task(engine: &Engine, env: &Env) -> (String, String) {
    let run = engine
        .run_create(RunCreateInput {
            objective: "e2e run".into(),
            from: Some("coord".into()),
            cwd: Some(env.repo.display().to_string()),
        })
        .await
        .unwrap();
    let task = engine
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: PROMPT.into(),
            ..Default::default()
        })
        .await
        .unwrap();
    (run.id, task.id)
}

async fn wait_until_async<T, F, Fut>(desc: &str, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + WAIT_TIMEOUT;
    loop {
        if let Some(val) = f().await {
            return val;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out after {WAIT_TIMEOUT:?} waiting for {desc}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn latest_dispatch(engine: &Engine, run_id: &str, dispatch_id: &str) -> Dispatch {
    engine
        .worker_list(WorkerListInput {
            run: Some(run_id.to_string()),
            limit: None,
        })
        .await
        .unwrap()
        .into_iter()
        .find(|d| d.id == dispatch_id)
        .unwrap()
}

async fn task_view_of(engine: &Engine, run_id: &str, task_id: &str) -> TaskView {
    engine
        .task_list(TaskListInput {
            run: Some(run_id.to_string()),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_iter()
        .find(|v| v.task.id == task_id)
        .unwrap()
}

#[tokio::test]
async fn orch_005_e2e_worker_start_spawns_real_so_run() {
    let env = Env::new();
    env.account("claude-a", 2, &ok_script(&[]));
    let h = env.start().await;
    let engine = open_engine(&env, &h, Store::open_in_memory().unwrap());
    let (run_id, task_id) = setup_task(&engine, &env).await;

    let receipt = engine
        .worker_start(WorkerStartInput {
            run: Some(run_id.clone()),
            task: Some(task_id.clone()),
            worktree: Some("current".into()),
            harness: Some("claude".into()),
            account: Some("claude-a".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(!receipt.so_run_id.is_empty());

    let view = wait_until_async("task completed from SO run", || async {
        let v = task_view_of(&engine, &run_id, &task_id).await;
        (v.task.status == TaskStatus::Completed).then_some(v)
    })
    .await;
    assert_eq!(view.task.result.as_deref(), Some("done"));

    let dispatch = latest_dispatch(&engine, &run_id, &receipt.dispatch_id).await;
    assert_eq!(dispatch.status, DispatchStatus::Completed);
    assert_eq!(dispatch.so_state, "succeeded");
    assert_eq!(dispatch.result.as_deref(), Some("done"));

    let mail = engine
        .check(CheckInput {
            run: Some(run_id),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        mail.messages
            .iter()
            .any(|m| m.msg_type == MessageType::WorkerDone)
    );

    h.shutdown().await;
}

#[tokio::test]
async fn orch_007_e2e_worktree_new_records_so_branch() {
    let env = Env::new();
    let commit = json!({"shell": hermetic_git_shell("git commit -q --allow-empty -m work")});
    env.account("claude-a", 2, &ok_script(&[commit]));
    let h = env.start().await;
    let engine = open_engine(&env, &h, Store::open_in_memory().unwrap());
    let (run_id, task_id) = setup_task(&engine, &env).await;

    let receipt = engine
        .worker_start(WorkerStartInput {
            run: Some(run_id.clone()),
            task: Some(task_id.clone()),
            worktree: Some("new".into()),
            harness: Some("claude".into()),
            account: Some("claude-a".into()),
            ..Default::default()
        })
        .await
        .unwrap();

    let dispatch = wait_until_async("worktree branch recorded and run settled", || async {
        let d = latest_dispatch(&engine, &run_id, &receipt.dispatch_id).await;
        (d.status == DispatchStatus::Completed
            && d.branch.as_deref().is_some_and(|b| b.starts_with("so/")))
        .then_some(d)
    })
    .await;
    assert!(
        dispatch
            .branch
            .as_deref()
            .is_some_and(|b| b.starts_with("so/")),
        "branch={:?}",
        dispatch.branch
    );
    let view = task_view_of(&engine, &run_id, &task_id).await;
    assert_eq!(view.branch, dispatch.branch);

    h.shutdown().await;
}

#[tokio::test]
async fn orch_013_e2e_ask_parent_reaches_inbox_and_reply_answers() {
    let env = Env::new();
    env.account("claude-a", 2, &idle_script());
    let h = env.start().await;
    let engine = open_engine(&env, &h, Store::open_in_memory().unwrap());
    let (run_id, task_id) = setup_task(&engine, &env).await;

    let receipt = engine
        .worker_start(WorkerStartInput {
            run: Some(run_id.clone()),
            task: Some(task_id.clone()),
            worktree: Some("current".into()),
            harness: Some("claude".into()),
            account: Some("claude-a".into()),
            ..Default::default()
        })
        .await
        .unwrap();

    wait_until_async("dispatch running", || async {
        let d = latest_dispatch(&engine, &run_id, &receipt.dispatch_id).await;
        (d.so_state == "running").then_some(())
    })
    .await;

    let run_client = env.as_run_client(&h, &receipt.so_run_id).await;
    let asker = tokio::spawn(async move {
        run_client
            .call::<_, AskParentResult>(
                METHOD_ASK_PARENT,
                AskParentParams {
                    question: "which database?".into(),
                    options: Some(vec!["pg".into(), "sqlite".into()]),
                },
            )
            .await
            .unwrap()
    });

    let mail = engine
        .check(CheckInput {
            run: Some(run_id.clone()),
            wait: true,
            timeout_ms: Some(u64::try_from(WAIT_TIMEOUT.as_millis()).unwrap()),
            types: vec!["question".into()],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(mail.messages.len(), 1);
    let q = &mail.messages[0];
    assert_eq!(q.msg_type, MessageType::Question);
    assert_eq!(q.body, "which database?");
    assert_eq!(q.options, vec!["pg", "sqlite"]);

    let waiting = task_view_of(&engine, &run_id, &task_id).await;
    assert_eq!(waiting.display, "waiting");

    let reply = engine
        .reply(ReplyInput {
            id: q.id.clone(),
            body: "sqlite".into(),
        })
        .await
        .unwrap();
    assert_eq!(reply.delivered_as, "answer");
    assert!(!reply.resumed);

    let answer = tokio::time::timeout(WAIT_TIMEOUT, asker)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(answer.answer, "sqlite");
    assert!(!answer.timed_out);

    engine
        .task_cancel(TaskCancelInput {
            run: Some(run_id),
            task: task_id,
        })
        .await
        .unwrap();
    h.shutdown().await;
}

#[tokio::test]
async fn orch_018_e2e_review_gate_pending_review_then_accept() {
    let env = Env::new();
    let commit = json!({
        "shell": hermetic_git_shell("printf 'hello' > feature.txt && git add feature.txt && git commit -q -m feature")
    });
    env.account("claude-a", 2, &ok_script(&[commit]));
    let h = env.start().await;
    let engine = open_engine(&env, &h, Store::open_in_memory().unwrap());
    let (run_id, task_id) = setup_task(&engine, &env).await;

    let receipt = engine
        .worker_start(WorkerStartInput {
            run: Some(run_id.clone()),
            task: Some(task_id.clone()),
            worktree: Some("new".into()),
            harness: Some("claude".into()),
            account: Some("claude-a".into()),
            review: true,
            checks: vec!["cmd:true".into()],
            ..Default::default()
        })
        .await
        .unwrap();

    let view = wait_until_async("task pending_review", || async {
        let v = task_view_of(&engine, &run_id, &task_id).await;
        (v.display == "pending_review").then_some(v)
    })
    .await;
    assert_eq!(view.task.status, TaskStatus::Dispatched);

    let review = engine
        .review(DispatchSelector {
            dispatch: Some(receipt.dispatch_id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(review.state, "pending_review");
    assert!(review.branch.starts_with("so/"), "branch={}", review.branch);
    assert!(
        review.files.iter().any(|f| f.path == "feature.txt"),
        "files={:?}",
        review.files
    );

    let accepted = engine
        .accept(AcceptInput {
            target: DispatchSelector {
                dispatch: Some(receipt.dispatch_id.clone()),
                ..Default::default()
            },
            merge: true,
        })
        .await
        .unwrap();
    assert!(accepted.merged, "{accepted:?}");
    assert_eq!(
        std::fs::read_to_string(env.repo.join("feature.txt")).unwrap(),
        "hello"
    );

    let done = task_view_of(&engine, &run_id, &task_id).await;
    assert_eq!(done.task.status, TaskStatus::Completed);

    h.shutdown().await;
}

#[tokio::test]
async fn orch_025_e2e_cancel_fails_task() {
    let env = Env::new();
    env.account("claude-a", 2, &idle_script());
    let h = env.start().await;
    let engine = open_engine(&env, &h, Store::open_in_memory().unwrap());
    let (run_id, task_id) = setup_task(&engine, &env).await;

    let receipt = engine
        .worker_start(WorkerStartInput {
            run: Some(run_id.clone()),
            task: Some(task_id.clone()),
            worktree: Some("current".into()),
            harness: Some("claude".into()),
            account: Some("claude-a".into()),
            ..Default::default()
        })
        .await
        .unwrap();

    wait_until_async("dispatch running before cancel", || async {
        let d = latest_dispatch(&engine, &run_id, &receipt.dispatch_id).await;
        (d.so_state == "running").then_some(())
    })
    .await;

    let cancelled = engine
        .task_cancel(TaskCancelInput {
            run: Some(run_id.clone()),
            task: task_id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(cancelled.status, TaskStatus::Failed);
    assert_eq!(cancelled.result.as_deref(), Some("cancelled"));

    let op = env.backend(&h).operator().await.unwrap();
    let info = eventually(&op, &receipt.so_run_id, "cancelled", |i| {
        i.state == SoRunState::Cancelled
    })
    .await;
    assert_eq!(info.state, SoRunState::Cancelled);

    let dispatch = latest_dispatch(&engine, &run_id, &receipt.dispatch_id).await;
    assert_eq!(dispatch.status, DispatchStatus::Failed);
    assert_eq!(dispatch.so_state, "cancelled");

    h.shutdown().await;
}

#[tokio::test]
async fn orch_028_e2e_reconcile_after_restart() {
    let env = Env::new();
    let marker = env.inner.dir.path().join("allow-finish");
    let wait_for_marker = json!({
        "shell": format!("while [ ! -f '{}' ]; do sleep 0.02; done", marker.display())
    });
    env.account("claude-a", 2, &ok_script(&[wait_for_marker]));
    let h = env.start().await;

    let db_path = env.inner.dir.path().join("sorcar.db");
    let engine_a = open_engine(&env, &h, Store::open(&db_path).unwrap());
    let (run_id, task_id) = setup_task(&engine_a, &env).await;

    let receipt = engine_a
        .worker_start(WorkerStartInput {
            run: Some(run_id.clone()),
            task: Some(task_id.clone()),
            worktree: Some("current".into()),
            harness: Some("claude".into()),
            account: Some("claude-a".into()),
            ..Default::default()
        })
        .await
        .unwrap();

    wait_until_async("dispatch running before restart", || async {
        let d = latest_dispatch(&engine_a, &run_id, &receipt.dispatch_id).await;
        (d.so_state == "running").then_some(())
    })
    .await;

    // Simulate sorcar shutting down while the SO run is still running.
    drop(engine_a);
    std::fs::write(&marker, "go").unwrap();

    let op = env.backend(&h).operator().await.unwrap();
    eventually(&op, &receipt.so_run_id, "succeeded", |i| {
        i.state == SoRunState::Succeeded
    })
    .await;
    drop(op);

    // Restart: new engine over the same store settles via the operator connection.
    let engine_b = open_engine(&env, &h, Store::open(&db_path).unwrap());
    let report = engine_b.reconcile().await.unwrap();
    assert_eq!(report.settled, vec![receipt.dispatch_id.clone()]);
    assert!(report.lost.is_empty());
    assert!(report.live.is_empty());

    let view = task_view_of(&engine_b, &run_id, &task_id).await;
    assert_eq!(view.task.status, TaskStatus::Completed);
    assert_eq!(view.task.result.as_deref(), Some("done"));

    let dispatch = latest_dispatch(&engine_b, &run_id, &receipt.dispatch_id).await;
    assert_eq!(dispatch.status, DispatchStatus::Completed);
    assert_eq!(dispatch.so_state, "succeeded");

    h.shutdown().await;
}
