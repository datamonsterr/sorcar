use std::path::PathBuf;

use serde_json::json;

use super::*;
use crate::backend::{SO_DEPTH_LIMIT, SoIsolation, SoRunState, SpawnReceipt};
use crate::error::codes;
use crate::model::{DispatchStatus, TaskStatus};

#[tokio::test]
async fn orch_005_worker_start_spawns_with_spec_and_dispatches() {
    let (o, fake) = setup();
    let run = new_run(&o).await;
    let task = new_task(&o, &run, "Implement the parser").await;
    let r = o
        .worker_start(WorkerStartInput {
            task: Some(task.id.clone()),
            harness: Some("auto".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let spawns = fake.spawns();
    assert_eq!(spawns.len(), 1);
    let spec = &spawns[0].spec;
    assert!(spec.prompt.ends_with("Implement the parser"));
    assert_eq!(spec.harness, None);
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Dispatched);
    let d = dispatch_of(&o, &r.dispatch_id).await;
    assert_eq!(d.so_run_id, r.so_run_id);
    assert_eq!(d.status, DispatchStatus::Dispatched);
    // One SO session for the run, rooted at its cwd, recorded on the run.
    assert_eq!(fake.sessions_opened(), vec![PathBuf::from("/repo")]);
    let stored = o
        .with_store(|c| Ok(OrchStore::new(c).get_run(&run.id)?.unwrap()))
        .await
        .unwrap();
    assert_eq!(
        stored.so_session_id.as_deref(),
        Some(spawns[0].session_id.as_str())
    );
    // A second dispatch in the same run reuses the session.
    let t2 = new_task(&o, &run, "second").await;
    start(&o, &t2).await;
    assert_eq!(fake.sessions_opened().len(), 1);
}

#[tokio::test]
async fn orch_005_pending_task_fails_with_unmet_deps_and_no_spawn() {
    let (o, fake) = setup();
    let run = new_run(&o).await;
    let a = new_task(&o, &run, "a").await;
    let b = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "b".into(),
            deps: Some(format!("[\"{}\"]", a.id)),
            ..Default::default()
        })
        .await
        .unwrap();
    let err = o
        .worker_start(WorkerStartInput {
            task: Some(b.id.clone()),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::TASK_NOT_READY);
    assert_eq!(
        err.data,
        Some(json!({"taskId": b.id, "status": "pending", "unmetDependencies": [a.id]}))
    );
    assert!(fake.spawns().is_empty());
}

#[tokio::test]
async fn orch_005_effort_without_model_rejected_before_spawn() {
    let (o, fake) = setup();
    let run = new_run(&o).await;
    let task = new_task(&o, &run, "a").await;
    let err = o
        .worker_start(WorkerStartInput {
            task: Some(task.id.clone()),
            effort: Some("high".into()),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::INVALID_ARGUMENT);
    assert!(fake.spawns().is_empty());
    assert!(fake.sessions_opened().is_empty());
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Ready);
}

#[tokio::test]
async fn orch_006_spawn_prompt_carries_ids_and_commands() {
    let (o, fake) = setup();
    let (run, task, r) = dispatched(&o).await;
    let prompt = fake.spawns()[0].spec.prompt.clone();
    assert!(prompt.contains(&format!("Your task ID is: {}", task.id)));
    assert!(prompt.contains(&format!("Your dispatch ID is: {}", r.dispatch_id)));
    assert!(prompt.contains(&format!(
        "sorcar orchestration ask --run {} --from dispatch:{} --question",
        run.id, r.dispatch_id
    )));
    assert!(prompt.contains(&format!(
        "--type escalation --subject \"Blocked: <reason>\" --body \"<details>\" --task-id {} --dispatch-id {}",
        task.id, r.dispatch_id
    )));
    assert!(prompt.contains("--type worker_done --outcome succeeded|failed"));
}

#[tokio::test]
async fn orch_007_worktree_new_isolates_and_records_branch() {
    let (o, fake) = setup();
    let (run, task, r) = dispatched(&o).await;
    assert_eq!(fake.spawns()[0].spec.isolation, SoIsolation::Worktree);
    o.handle_event(event(
        &r.so_run_id,
        "worktree_created",
        json!({"path": "/repo/.so/wt/1", "branch": "so/parser-1"}),
    ))
    .await
    .unwrap();
    let view = view_of(&o, &run, &task.id).await;
    assert_eq!(view.branch.as_deref(), Some("so/parser-1"));
    let d = dispatch_of(&o, &r.dispatch_id).await;
    assert_eq!(d.worktree.as_deref(), Some("/repo/.so/wt/1"));

    // When SO already knows the branch at spawn, the receipt carries it.
    let mut info = crate::fake::run_info("so_run_known", SoRunState::Running);
    info.branch = Some("so/known".into());
    fake.set_run(info);
    fake.push_spawn_result(Ok(SpawnReceipt {
        run_id: "so_run_known".into(),
        state: SoRunState::Running,
        warnings: vec![],
    }));
    let t2 = new_task(&o, &run, "b").await;
    let r2 = start(&o, &t2).await;
    assert_eq!(r2.branch.as_deref(), Some("so/known"));
    assert!(r2.branch.unwrap().starts_with("so/"));
}

#[tokio::test]
async fn orch_007_worktree_current_runs_in_the_callers_workspace() {
    let (o, fake) = setup();
    let run = new_run(&o).await;
    let task = new_task(&o, &run, "a").await;
    let r = o
        .worker_start(WorkerStartInput {
            task: Some(task.id),
            worktree: Some("current".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let spec = &fake.spawns()[0].spec;
    assert_eq!(spec.isolation, SoIsolation::None);
    assert_eq!(spec.cwd, Some(PathBuf::from("/repo")));
    assert_eq!(
        dispatch_of(&o, &r.dispatch_id).await.worktree_mode,
        crate::model::WorktreeMode::Current
    );
}

#[tokio::test]
async fn orch_007_dirty_tree_warning_is_on_the_receipt() {
    let (o, fake) = setup();
    let run = new_run(&o).await;
    let task = new_task(&o, &run, "a").await;
    fake.push_spawn_result(Ok(SpawnReceipt {
        run_id: "so_run_dirty".into(),
        state: SoRunState::Starting,
        warnings: vec!["working tree is dirty; uncommitted changes are not in the worktree".into()],
    }));
    let r = start(&o, &task).await;
    assert_eq!(r.warnings.len(), 1);
    assert!(r.warnings[0].contains("dirty"));
    assert_eq!(dispatch_of(&o, &r.dispatch_id).await.warnings, r.warnings);
}

async fn fail_attempt(o: &Orch, r: &DispatchReceipt) {
    o.handle_event(event(
        &r.so_run_id,
        "state_changed",
        json!({"to": "failed"}),
    ))
    .await
    .unwrap();
}

#[tokio::test]
async fn orch_011_third_failure_trips_the_breaker() {
    let (o, _) = setup();
    let (_, task, r1) = dispatched(&o).await;
    fail_attempt(&o, &r1).await;
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Ready);
    let r2 = start(&o, &task).await;
    fail_attempt(&o, &r2).await;
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Ready);
    let r3 = start(&o, &task).await;
    fail_attempt(&o, &r3).await;
    assert_eq!(
        dispatch_of(&o, &r3.dispatch_id).await.status,
        DispatchStatus::CircuitBroken
    );
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Failed);
}

#[tokio::test]
async fn orch_011_retry_of_broken_dispatch_is_refused_without_spawn() {
    let (o, fake) = setup();
    let (_, task, r1) = dispatched(&o).await;
    fail_attempt(&o, &r1).await;
    let r2 = start(&o, &task).await;
    fail_attempt(&o, &r2).await;
    let r3 = start(&o, &task).await;
    fail_attempt(&o, &r3).await;
    let spawned = fake.spawns().len();
    let err = o
        .worker_start(WorkerStartInput {
            task: Some(task.id.clone()),
            retry_of: Some(r3.dispatch_id.clone()),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::CIRCUIT_BROKEN);
    assert!(err.message.contains("failed 3 times"), "{}", err.message);
    assert_eq!(fake.spawns().len(), spawned);
}

#[tokio::test]
async fn orch_011_coordinator_ready_starts_a_fresh_series() {
    let (o, _) = setup();
    let (_, task, r1) = dispatched(&o).await;
    fail_attempt(&o, &r1).await;
    let r2 = start(&o, &task).await;
    fail_attempt(&o, &r2).await;
    let r3 = start(&o, &task).await;
    fail_attempt(&o, &r3).await;
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Failed);
    o.task_update(TaskUpdateInput {
        id: task.id.clone(),
        status: Some("ready".into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let t = task_of(&o, &task.id).await;
    let failures = o
        .with_store(|c| crate::dag::breaker_failures(c, &t))
        .await
        .unwrap();
    assert_eq!(failures, 0);
    let r4 = start(&o, &task).await;
    fail_attempt(&o, &r4).await;
    // One failure in the new series: back to ready, not broken.
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Ready);
    assert_eq!(
        dispatch_of(&o, &r4.dispatch_id).await.status,
        DispatchStatus::Failed
    );
}

#[tokio::test]
async fn orch_027_retry_request_returns_the_original_receipt() {
    let (o, fake) = setup();
    let run = new_run(&o).await;
    let task = new_task(&o, &run, "a").await;
    let input = WorkerStartInput {
        task: Some(task.id.clone()),
        request_id: Some("req_q".into()),
        ..Default::default()
    };
    let first = o.worker_start(input.clone()).await.unwrap();
    let again = o.worker_start(input).await.unwrap();
    assert_eq!(first, again);
    assert_eq!(fake.spawns().len(), 1);
}

#[tokio::test]
async fn orch_027_reused_request_with_other_params_is_a_mismatch() {
    let (o, fake) = setup();
    let run = new_run(&o).await;
    let task = new_task(&o, &run, "a").await;
    o.worker_start(WorkerStartInput {
        task: Some(task.id.clone()),
        request_id: Some("req_q".into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let err = o
        .worker_start(WorkerStartInput {
            task: Some(task.id.clone()),
            model: Some("opus".into()),
            request_id: Some("req_q".into()),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::REQUEST_MISMATCH);
    assert_eq!(fake.spawns().len(), 1);
}

#[tokio::test]
async fn orch_030_depth_limit_is_surfaced_unchanged() {
    let (o, fake) = setup();
    let run = new_run(&o).await;
    let task = new_task(&o, &run, "helper").await;
    let so_message = "depth limit reached: a depth-2 run cannot spawn";
    fake.push_spawn_error(Some(SO_DEPTH_LIMIT), so_message);
    let err = o
        .worker_start(WorkerStartInput {
            task: Some(task.id.clone()),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::SO_ERROR);
    assert_eq!(err.message, so_message);
    assert_eq!(err.data, Some(json!({"soCode": -32001})));
    // Nothing was dispatched.
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Ready);
    assert!(
        o.worker_list(WorkerListInput::default())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn worker_start_with_spec_creates_the_task() {
    let (o, fake) = setup();
    let _run = new_run(&o).await;
    let r = o
        .worker_start(WorkerStartInput {
            spec: Some("Write docs".into()),
            task_title: Some("Docs".into()),
            model: Some("sonnet".into()),
            effort: Some("high".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let task = task_of(&o, &r.task_id).await;
    assert_eq!(task.title, "Docs");
    assert_eq!(task.status, TaskStatus::Dispatched);
    assert_eq!(fake.spawns()[0].spec.effort.as_deref(), Some("high"));
}
