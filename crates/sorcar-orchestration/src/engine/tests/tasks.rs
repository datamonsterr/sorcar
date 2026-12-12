use super::*;
use crate::error::codes;
use crate::model::{DispatchStatus, TaskStatus};

#[tokio::test]
async fn orch_001_run_create_binds_caller_and_becomes_default() {
    let (o, _) = setup();
    let run = new_run(&o).await;
    assert_eq!(run.objective, "ship X");
    assert_eq!(run.coordinator, "term_coord");
    // Later commands without --run target it.
    let task = o
        .task_create(TaskCreateInput {
            spec: "a".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(task.run_id, run.id);
}

#[tokio::test]
async fn orch_001_newest_run_is_the_default() {
    let (o, _) = setup();
    let _first = new_run(&o).await;
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    let second = new_run(&o).await;
    let task = o
        .task_create(TaskCreateInput {
            spec: "a".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(task.run_id, second.id);
}

#[tokio::test]
async fn orch_002_task_create_without_run_fails() {
    let (o, _) = setup();
    let err = o
        .task_create(TaskCreateInput {
            spec: "a".into(),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.message, "Run is required");
}

#[tokio::test]
async fn orch_017_note_is_recorded_without_waking_the_coordinator() {
    let (o, _) = setup();
    let (_, task, _) = dispatched(&o).await;
    let wakes = o.inbox_wake_count();
    let updated = o
        .task_update(TaskUpdateInput {
            id: task.id.clone(),
            note: Some("step 2/5".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(updated.note.as_deref(), Some("step 2/5"));
    assert_eq!(
        task_of(&o, &task.id).await.note.as_deref(),
        Some("step 2/5")
    );
    assert_eq!(o.inbox_wake_count(), wakes);
    let check = o
        .check(CheckInput {
            peek: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(check.messages.is_empty());
}

#[tokio::test]
async fn orch_017_note_with_status_is_invalid() {
    let (o, _) = setup();
    let run = new_run(&o).await;
    let task = new_task(&o, &run, "a").await;
    let err = o
        .task_update(TaskUpdateInput {
            id: task.id,
            note: Some("x".into()),
            status: Some("completed".into()),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::INVALID_ARGUMENT);
    assert_eq!(
        err.message,
        "--note is for passive worker updates and cannot be combined with --status."
    );
}

#[tokio::test]
async fn orch_017_note_over_500_chars_is_rejected() {
    let (o, _) = setup();
    let run = new_run(&o).await;
    let task = new_task(&o, &run, "a").await;
    let err = o
        .task_update(TaskUpdateInput {
            id: task.id.clone(),
            note: Some("n".repeat(501)),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::INVALID_ARGUMENT);
    o.task_update(TaskUpdateInput {
        id: task.id,
        note: Some("n".repeat(500)),
        ..Default::default()
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn orch_026_task_list_rows_cut_titles_without_splitting_emoji() {
    let (o, _) = setup();
    let run = new_run(&o).await;
    let a = new_task(&o, &run, &format!("{}😀tail", "a".repeat(59))).await;
    let b = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "second".into(),
            deps: Some(format!("[\"{}\"]", a.id)),
            ..Default::default()
        })
        .await
        .unwrap();
    let c = new_task(&o, &run, "Audit").await;
    o.task_update(TaskUpdateInput {
        id: c.id.clone(),
        status: Some("completed".into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let rows: Vec<String> = o
        .task_list(TaskListInput::default())
        .await
        .unwrap()
        .into_iter()
        .map(|v| v.row)
        .collect();
    assert_eq!(
        rows,
        vec![
            format!("{} [ready] {}", a.id, "a".repeat(59)),
            format!("{} [pending] second", b.id),
            format!("{} [completed] Audit", c.id),
        ]
    );
}

#[tokio::test]
async fn orch_026_task_list_ready_filter() {
    let (o, _) = setup();
    let run = new_run(&o).await;
    let a = new_task(&o, &run, "a").await;
    o.task_create(TaskCreateInput {
        run: Some(run.id.clone()),
        spec: "b".into(),
        deps: Some(format!("[{}]", a.id)),
        ..Default::default()
    })
    .await
    .unwrap();
    let ready = o
        .task_list(TaskListInput {
            ready: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].task.id, a.id);
    assert_eq!(ready[0].display, "ready");
}

#[tokio::test]
async fn orch_026_worker_list_limit_is_bounded() {
    let (o, _) = setup();
    let (_, _, receipt) = dispatched(&o).await;
    let err = o
        .worker_list(WorkerListInput {
            limit: Some(101),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::INVALID_ARGUMENT);
    let list = o
        .worker_list(WorkerListInput {
            limit: Some(100),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, receipt.dispatch_id);
}

#[tokio::test]
async fn orch_025_cancel_cancels_subtree_and_fails_task() {
    let (o, fake) = setup();
    let (run, task, r) = dispatched(&o).await;
    let cancelled = o
        .task_cancel(TaskCancelInput {
            task: task.id.clone(),
            ..Default::default()
        })
        .await
        .unwrap();
    // One cancel_agent on the worker run; SO cancels its child runs with it.
    assert_eq!(fake.cancels(), vec![r.so_run_id.clone()]);
    assert_eq!(cancelled.status, TaskStatus::Failed);
    assert_eq!(cancelled.result.as_deref(), Some("cancelled"));
    let d = dispatch_of(&o, &r.dispatch_id).await;
    assert_eq!(d.status, DispatchStatus::Failed);
    // The later SO cancelled event changes nothing.
    o.handle_event(event(
        &r.so_run_id,
        "state_changed",
        serde_json::json!({"to": "cancelled"}),
    ))
    .await
    .unwrap();
    assert_eq!(
        task_of(&o, &task.id).await.result.as_deref(),
        Some("cancelled")
    );
    assert!(inbox_of(&o, &run).await.is_empty());
}

#[tokio::test]
async fn orch_022_gates_through_the_engine() {
    let (o, _) = setup();
    let run = new_run(&o).await;
    let task = new_task(&o, &run, "a").await;
    let gate = o
        .gate_create(GateCreateInput {
            task: task.id.clone(),
            question: "ship?".into(),
            options: vec!["yes".into(), "no".into()],
        })
        .await
        .unwrap();
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Blocked);
    let conv = o.convergence(None).await.unwrap();
    assert_eq!(conv.state, "stuck");
    for _ in 0..2 {
        o.gate_resolve(GateResolveInput {
            id: gate.id.clone(),
            resolution: "yes".into(),
        })
        .await
        .unwrap();
    }
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Ready);
    let err = o
        .gate_resolve(GateResolveInput {
            id: gate.id,
            resolution: "no".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::ANSWER_CONFLICT);
}
