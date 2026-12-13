use std::sync::Arc;

use serde_json::json;
use sorcar_core::store::Store;

use super::*;
use crate::backend::{SoEvent, SoEventKind, SoRunState, SpawnReceipt};
use crate::engine::Orchestrator;
use crate::engine::types::{
    CheckInput, GateCreateInput, ReplyInput, RunCreateInput, SendInput, TaskCreateInput,
    TaskUpdateInput, WorkerStartInput,
};
use crate::fake::{FakeBackend, run_info};
use crate::model::Priority;

type Orch = Arc<Orchestrator<FakeBackend>>;

fn setup() -> (Orch, FakeBackend) {
    let fake = FakeBackend::new();
    let store = Store::open_in_memory().unwrap();
    (Orchestrator::new(fake.clone(), store), fake)
}

fn ev(so_run: &str, kind: &str, data: serde_json::Value) -> SoEvent {
    SoEvent {
        id: format!("ev_{}", uuid::Uuid::new_v4().simple()).into(),
        session_id: "so_sess_1".into(),
        run_id: Some(so_run.into()),
        ts_ms: 1,
        kind: SoEventKind::from_wire(kind),
        data,
    }
}

#[tokio::test]
async fn orch_board_empty_run_has_all_columns_in_order() {
    let (o, _) = setup();
    let run = o
        .run_create(RunCreateInput {
            objective: "Ship board".into(),
            from: Some("coord".into()),
            cwd: Some("/repo".into()),
        })
        .await
        .unwrap();

    let board = o.board(None).await.unwrap();
    assert_eq!(board.run.id, run.id);
    assert_eq!(board.run.objective, "Ship board");
    assert_eq!(board.run.coordinator, "coord");
    assert_eq!(board.run.status, RunStatus::Active);
    assert_eq!(board.run.convergence.state, "empty");
    assert_eq!(board.run.convergence.message, None);

    let statuses: Vec<_> = board.columns.iter().map(|c| c.status).collect();
    assert_eq!(
        statuses,
        vec![
            TaskStatus::Pending,
            TaskStatus::Ready,
            TaskStatus::Blocked,
            TaskStatus::Dispatched,
            TaskStatus::Completed,
            TaskStatus::Failed,
        ]
    );
    let titles: Vec<_> = board.columns.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(
        titles,
        vec![
            "Pending",
            "Ready",
            "Blocked",
            "In Progress",
            "Completed",
            "Failed",
        ]
    );
    assert!(board.columns.iter().all(|c| c.cards.is_empty()));
    assert_eq!(board.inbox, BoardInboxSummary::default());

    let missing = o.board(Some("run_missing".into())).await.unwrap_err();
    assert_eq!(missing.code, "not_found");
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
async fn orch_board_columns_place_tasks_and_deps_with_statuses() {
    let (o, _) = setup();
    let run = o
        .run_create(RunCreateInput {
            objective: "DAG board".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    let t_done = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "First step".into(),
            display_name: Some("Step 1".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let r_done = o
        .worker_start(WorkerStartInput {
            task: Some(t_done.id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    o.send(SendInput {
        from: Some(format!("dispatch:{}", r_done.dispatch_id)),
        msg_type: Some("worker_done".into()),
        outcome: Some("succeeded".into()),
        subject: Some("finished".into()),
        task_id: Some(t_done.id.clone()),
        dispatch_id: Some(r_done.dispatch_id.clone()),
        ..Default::default()
    })
    .await
    .unwrap();

    let t_ready = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "Ready work".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    o.task_update(TaskUpdateInput {
        id: t_ready.id.clone(),
        note: Some("waiting for slot".into()),
        ..Default::default()
    })
    .await
    .unwrap();

    let t_pending = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "Depends on done and ready".into(),
            deps: Some(serde_json::to_string(&[&t_done.id, &t_ready.id]).unwrap()),
            ..Default::default()
        })
        .await
        .unwrap();

    let t_blocked = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "Needs decision".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    o.gate_create(GateCreateInput {
        task: t_blocked.id.clone(),
        question: "Ship?".into(),
        options: vec!["yes".into(), "no".into()],
    })
    .await
    .unwrap();

    let t_dispatched = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "In flight".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    o.worker_start(WorkerStartInput {
        task: Some(t_dispatched.id.clone()),
        ..Default::default()
    })
    .await
    .unwrap();

    let t_failed = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "Failing work".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let r_fail = o
        .worker_start(WorkerStartInput {
            task: Some(t_failed.id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    o.send(SendInput {
        from: Some(format!("dispatch:{}", r_fail.dispatch_id)),
        msg_type: Some("worker_done".into()),
        outcome: Some("failed".into()),
        subject: Some("boom".into()),
        task_id: Some(t_failed.id.clone()),
        dispatch_id: Some(r_fail.dispatch_id.clone()),
        ..Default::default()
    })
    .await
    .unwrap();

    let board = o.board(Some(run.id.clone())).await.unwrap();
    assert_eq!(board.run.convergence.state, "in_progress");

    let col = |s: TaskStatus| {
        board
            .columns
            .iter()
            .find(|c| c.status == s)
            .unwrap()
            .cards
            .as_slice()
    };

    assert_eq!(col(TaskStatus::Pending).len(), 1);
    assert_eq!(col(TaskStatus::Pending)[0].task_id, t_pending.id);
    assert_eq!(
        col(TaskStatus::Pending)[0].deps,
        vec![
            BoardDep {
                task_id: t_done.id.clone(),
                status: TaskStatus::Completed,
            },
            BoardDep {
                task_id: t_ready.id.clone(),
                status: TaskStatus::Ready,
            },
        ]
    );

    assert_eq!(col(TaskStatus::Ready).len(), 1);
    assert_eq!(col(TaskStatus::Ready)[0].task_id, t_ready.id);
    assert_eq!(
        col(TaskStatus::Ready)[0].note.as_deref(),
        Some("waiting for slot")
    );

    assert_eq!(col(TaskStatus::Blocked).len(), 1);
    assert_eq!(col(TaskStatus::Blocked)[0].task_id, t_blocked.id);

    assert_eq!(col(TaskStatus::Dispatched).len(), 1);
    assert_eq!(col(TaskStatus::Dispatched)[0].task_id, t_dispatched.id);

    assert_eq!(col(TaskStatus::Completed).len(), 1);
    assert_eq!(col(TaskStatus::Completed)[0].title, "Step 1");
    assert!(col(TaskStatus::Completed)[0].live_dispatch.is_none());

    assert_eq!(col(TaskStatus::Failed).len(), 1);
    assert_eq!(col(TaskStatus::Failed)[0].task_id, t_failed.id);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
async fn orch_board_live_dispatch_metadata_and_badges() {
    let (o, fake) = setup();
    let run = o
        .run_create(RunCreateInput {
            objective: "Badges".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let task = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "Work with review".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    fake.push_spawn_result(Ok(SpawnReceipt {
        run_id: "so_run_1".into(),
        state: SoRunState::Running,
        warnings: vec!["dirty working tree".into()],
    }));
    let mut info = run_info("so_run_1", SoRunState::Running);
    info.harness = Some("claude".into());
    info.account = Some("acct-1".into());
    info.model = Some("claude-sonnet".into());
    info.branch = Some("so/task-1".into());
    info.worktree = Some("/tmp/wt-1".into());
    fake.set_run(info);

    let receipt = o
        .worker_start(WorkerStartInput {
            task: Some(task.id.clone()),
            review: true,
            ..Default::default()
        })
        .await
        .unwrap();

    // Ask question -> display = waiting + QuestionWaiting badge.
    o.handle_event(ev(
        &receipt.so_run_id,
        "question_asked",
        json!({ "question": "Proceed?", "options": ["yes", "no"] }),
    ))
    .await
    .unwrap();

    let board = o.board(None).await.unwrap();
    let card = &board.columns[3].cards[0];
    assert_eq!(card.display, "waiting");
    assert_eq!(
        card.live_dispatch,
        Some(BoardDispatch {
            id: receipt.dispatch_id.clone(),
            so_run_id: "so_run_1".into(),
            so_state: "waiting".into(),
            harness: Some("claude".into()),
            account: Some("acct-1".into()),
            model: Some("claude-sonnet".into()),
            branch: Some("so/task-1".into()),
            worktree: Some("/tmp/wt-1".into()),
        })
    );
    assert!(card.badges.contains(&BoardBadge::QuestionWaiting));
    assert!(card.badges.contains(&BoardBadge::Warnings {
        messages: vec!["dirty working tree".into()],
    }));
    assert!(card.badges.contains(&BoardBadge::Attempt {
        attempt: 1,
        limit: 3,
    }));

    // Reply removes QuestionWaiting.
    let q_id = o
        .check(CheckInput {
            run: Some(run.id.clone()),
            types: vec!["question".into()],
            ..Default::default()
        })
        .await
        .unwrap()
        .messages[0]
        .id
        .clone();
    o.reply(ReplyInput {
        id: q_id,
        body: "yes".into(),
    })
    .await
    .unwrap();
    o.handle_event(ev(&receipt.so_run_id, "question_answered", json!({})))
        .await
        .unwrap();

    let board = o.board(None).await.unwrap();
    let card = &board.columns[3].cards[0];
    assert_eq!(card.display, "dispatched");
    assert!(!card.badges.contains(&BoardBadge::QuestionWaiting));

    // PendingReview -> ReviewPending badge.
    o.handle_event(ev(
        &receipt.so_run_id,
        "state_changed",
        json!({ "to": "pending_review" }),
    ))
    .await
    .unwrap();
    let board = o.board(None).await.unwrap();
    let card = &board.columns[3].cards[0];
    assert_eq!(card.display, "pending_review");
    assert!(card.badges.contains(&BoardBadge::ReviewPending));

    // Failing check -> ReviewBlocked badge with failed check names.
    o.handle_event(ev(
        &receipt.so_run_id,
        "check_result",
        json!({ "name": "cmd:cargo test", "ok": false, "detail": "1 failed" }),
    ))
    .await
    .unwrap();
    let board = o.board(None).await.unwrap();
    let card = &board.columns[3].cards[0];
    assert_eq!(card.display, "pending_review_blocked");
    assert!(card.badges.contains(&BoardBadge::ReviewBlocked {
        failed_checks: vec!["cmd:cargo test".into()],
    }));
}

#[tokio::test]
async fn orch_board_attempt_badge_counts_series_and_resets() {
    let (o, _) = setup();
    let run = o
        .run_create(RunCreateInput {
            objective: "Retries".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let task = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "Flaky task".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    for attempt in 1..=3u32 {
        let r = o
            .worker_start(WorkerStartInput {
                task: Some(task.id.clone()),
                ..Default::default()
            })
            .await
            .unwrap();
        let b = o.board(None).await.unwrap();
        assert!(
            b.columns[3].cards[0]
                .badges
                .contains(&BoardBadge::Attempt { attempt, limit: 3 })
        );
        o.handle_event(ev(&r.so_run_id, "state_changed", json!({ "to": "failed" })))
            .await
            .unwrap();
    }

    // Circuit-broken task sits in Failed with attempt 3 of 3.
    let board = o.board(None).await.unwrap();
    assert_eq!(board.columns[5].cards.len(), 1);
    assert!(
        board.columns[5].cards[0]
            .badges
            .contains(&BoardBadge::Attempt {
                attempt: 3,
                limit: 3,
            })
    );

    // Coordinator resets task to ready -> fresh breaker series clears the Attempt badge.
    o.task_update(TaskUpdateInput {
        id: task.id.clone(),
        status: Some("ready".into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let board = o.board(None).await.unwrap();
    assert_eq!(board.columns[1].cards.len(), 1);
    assert!(
        !board.columns[1].cards[0]
            .badges
            .iter()
            .any(|b| matches!(b, BoardBadge::Attempt { .. }))
    );
}

#[tokio::test]
async fn orch_board_inbox_summary_counts_and_caps_oldest_five_subjects() {
    let (o, _) = setup();
    let run = o
        .run_create(RunCreateInput {
            objective: "Inbox".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    // First message will be read via check().
    o.send(SendInput {
        run: Some(run.id.clone()),
        subject: Some("already read".into()),
        ..Default::default()
    })
    .await
    .unwrap();
    o.check(CheckInput {
        run: Some(run.id.clone()),
        ..Default::default()
    })
    .await
    .unwrap();

    let specs = [
        ("s1", Priority::Normal),
        ("s2", Priority::High),
        ("s3", Priority::Normal),
        ("s4", Priority::Urgent),
        ("s5", Priority::Normal),
        ("s6", Priority::High),
    ];
    for (subj, prio) in specs {
        o.send(SendInput {
            run: Some(run.id.clone()),
            subject: Some(subj.into()),
            priority: Some(prio.as_str().into()),
            ..Default::default()
        })
        .await
        .unwrap();
    }

    let board = o.board(None).await.unwrap();
    assert_eq!(board.inbox.unread_count, 6);
    assert_eq!(board.inbox.unread_high_priority_count, 3);
    assert_eq!(
        board.inbox.oldest_unread_subjects,
        vec!["s1", "s2", "s3", "s4", "s5"]
    );
}

#[tokio::test]
async fn orch_board_serializes_to_camel_case_json_and_stuck_header() {
    let (o, _) = setup();
    let run = o
        .run_create(RunCreateInput {
            objective: "Serialize".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let task = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "Blocked work".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    o.gate_create(GateCreateInput {
        task: task.id.clone(),
        question: "Continue?".into(),
        options: vec!["yes".into()],
    })
    .await
    .unwrap();

    let board = o.board(None).await.unwrap();
    assert_eq!(board.run.convergence.state, "stuck");
    assert!(
        board
            .run
            .convergence
            .message
            .as_deref()
            .is_some_and(|m| m.contains("1 tasks blocked"))
    );

    let json = serde_json::to_value(&board).unwrap();
    assert!(json["run"]["convergence"]["state"].as_str() == Some("stuck"));
    assert!(json["columns"].as_array().unwrap().len() == 6);
    assert!(json["columns"][2]["cards"][0]["taskId"].as_str() == Some(task.id.as_str()));
    assert!(json["inbox"]["unreadCount"] == 0);
    assert!(json["inbox"]["unreadHighPriorityCount"] == 0);
    assert!(json["inbox"]["oldestUnreadSubjects"].is_array());
}
