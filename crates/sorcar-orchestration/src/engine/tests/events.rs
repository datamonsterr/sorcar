use std::time::Duration;

use serde_json::json;

use super::*;
use crate::backend::SoRunState;
use crate::fake::run_info;
use crate::model::{DispatchStatus, MessageType, Priority, TaskStatus};

#[tokio::test]
async fn orch_010_success_without_worker_done_completes_with_report() {
    let (o, fake) = setup();
    let (run, task, r) = dispatched(&o).await;
    let mut info = run_info(&r.so_run_id, SoRunState::Succeeded);
    info.summary = Some("Parser implemented; 12 tests pass.".into());
    fake.set_run(info);
    o.handle_event(event(
        &r.so_run_id,
        "state_changed",
        json!({"to": "succeeded"}),
    ))
    .await
    .unwrap();
    let t = task_of(&o, &task.id).await;
    assert_eq!(t.status, TaskStatus::Completed);
    assert_eq!(
        t.result.as_deref(),
        Some("Parser implemented; 12 tests pass.")
    );
    assert_eq!(
        dispatch_of(&o, &r.dispatch_id).await.status,
        DispatchStatus::Completed
    );
    let inbox = inbox_of(&o, &run).await;
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].msg_type, MessageType::WorkerDone);
}

#[tokio::test]
async fn orch_010_failed_or_cancelled_run_returns_task_to_ready_and_escalates() {
    for state in ["failed", "cancelled"] {
        let (o, _) = setup();
        let (run, task, r) = dispatched(&o).await;
        o.handle_event(event(&r.so_run_id, "state_changed", json!({"to": state})))
            .await
            .unwrap();
        let d = dispatch_of(&o, &r.dispatch_id).await;
        assert_eq!(d.status, DispatchStatus::Failed, "{state}");
        assert_eq!(d.so_state, state);
        assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Ready);
        let inbox = inbox_of(&o, &run).await;
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].msg_type, MessageType::Escalation);
        assert_eq!(inbox[0].priority, Priority::High);
        assert!(
            inbox[0].body.contains(&format!("ended {state}")),
            "{}",
            inbox[0].body
        );
    }
}

#[tokio::test]
async fn orch_010_run_finished_without_state_asks_so() {
    let (o, fake) = setup();
    let (_, task, r) = dispatched(&o).await;
    let mut info = run_info(&r.so_run_id, SoRunState::Failed);
    info.error_kind = Some("quota".into());
    fake.set_run(info);
    o.handle_event(event(&r.so_run_id, "run_finished", json!({})))
        .await
        .unwrap();
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Ready);
    let d = dispatch_of(&o, &r.dispatch_id).await;
    assert_eq!(d.status, DispatchStatus::Failed);
}

#[tokio::test]
async fn orch_013_question_event_lands_in_inbox_and_task_shows_waiting() {
    let (o, _) = setup();
    let (run, task, r) = dispatched(&o).await;
    o.handle_event(event(
        &r.so_run_id,
        "question_asked",
        json!({"question": "which database?", "options": ["sqlite", "postgres"]}),
    ))
    .await
    .unwrap();
    let inbox = inbox_of(&o, &run).await;
    assert_eq!(inbox.len(), 1);
    let q = &inbox[0];
    assert_eq!(q.msg_type, MessageType::Question);
    assert_eq!(q.body, "which database?");
    assert_eq!(q.options, vec!["sqlite", "postgres"]);
    assert_eq!(q.from, format!("dispatch:{}", r.dispatch_id));
    assert_eq!(view_of(&o, &run, &task.id).await.display, "waiting");
    o.reply(ReplyInput {
        id: q.id.clone(),
        body: "sqlite".into(),
    })
    .await
    .unwrap();
    o.handle_event(event(
        &r.so_run_id,
        "state_changed",
        json!({"to": "running"}),
    ))
    .await
    .unwrap();
    assert_eq!(view_of(&o, &run, &task.id).await.display, "dispatched");
}

#[tokio::test]
async fn orch_015_so_escalation_lands_once() {
    let (o, _) = setup();
    let (run, _, r) = dispatched(&o).await;
    let escalated = event(&r.so_run_id, "escalated", json!({"nudges": 3}));
    o.handle_event(escalated.clone()).await.unwrap();
    // The same event again (second connection) and the matching state change add nothing.
    o.handle_event(escalated).await.unwrap();
    o.handle_event(event(
        &r.so_run_id,
        "state_changed",
        json!({"to": "escalated"}),
    ))
    .await
    .unwrap();
    let escalations: Vec<_> = inbox_of(&o, &run)
        .await
        .into_iter()
        .filter(|m| m.msg_type == MessageType::Escalation)
        .collect();
    assert_eq!(escalations.len(), 1);
    assert_eq!(escalations[0].priority, Priority::High);
    assert_eq!(
        escalations[0].dispatch_id.as_deref(),
        Some(r.dispatch_id.as_str())
    );
}

#[tokio::test]
async fn orch_028_reconcile_settles_runs_finished_while_closed() {
    let (o, fake) = setup();
    let (_, task, r) = dispatched(&o).await;
    let mut info = run_info(&r.so_run_id, SoRunState::Succeeded);
    info.summary = Some("done while sorcar was closed".into());
    fake.set_run(info);
    let report = o.reconcile().await.unwrap();
    assert_eq!(report.settled, vec![r.dispatch_id.clone()]);
    assert_eq!(fake.operator_opened(), 1);
    let t = task_of(&o, &task.id).await;
    assert_eq!(t.status, TaskStatus::Completed);
    assert_eq!(t.result.as_deref(), Some("done while sorcar was closed"));
}

#[tokio::test]
async fn orch_028_unknown_run_is_lost_and_escalated() {
    let (o, fake) = setup();
    let (run, task, r) = dispatched(&o).await;
    fake.forget_run(&r.so_run_id);
    let report = o.reconcile().await.unwrap();
    assert_eq!(report.lost, vec![r.dispatch_id.clone()]);
    assert_eq!(
        dispatch_of(&o, &r.dispatch_id).await.status,
        DispatchStatus::Lost
    );
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Ready);
    let inbox = inbox_of(&o, &run).await;
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].msg_type, MessageType::Escalation);
    // A second reconcile has nothing left to do.
    assert!(o.reconcile().await.unwrap().lost.is_empty());
}

#[tokio::test]
async fn orch_028_restart_uses_operator_for_older_runs() {
    let (o, fake) = setup();
    let (_, _, r) = dispatched(&o).await;
    // A new engine over the same data (restart) has no session for the old run.
    let state = o
        .with_store(|c| {
            let store = OrchStore::new(c);
            Ok((
                store.list_runs()?,
                store.list_tasks(None, None)?,
                store.list_live_dispatches()?,
            ))
        })
        .await
        .unwrap();
    let fresh = Store::open_in_memory().unwrap();
    {
        let s = OrchStore::new(fresh.conn());
        for run in &state.0 {
            s.insert_run(run).unwrap();
        }
        for t in &state.1 {
            s.insert_task(t).unwrap();
        }
        for d in &state.2 {
            s.insert_dispatch(d).unwrap();
        }
    }
    let o2 = Orchestrator::new(fake.clone(), fresh);
    o2.send(SendInput {
        to: Some(format!("dispatch:{}", r.dispatch_id)),
        body: Some("still there?".into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let sent = fake.messages();
    assert_eq!(sent.last().unwrap().session_id, "");
    assert_eq!(fake.operator_opened(), 1);
}

#[tokio::test]
async fn attached_event_streams_drive_the_engine() {
    let (o, fake) = setup();
    let (run, task, r) = dispatched(&o).await;
    // The session opened by worker_start is attached; pushed events arrive on their own.
    fake.push_event(event(
        &r.so_run_id,
        "question_asked",
        json!({"question": "ok?", "options": []}),
    ));
    let view = o
        .check(CheckInput {
            wait: true,
            timeout_ms: Some(10_000),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(view.messages.len(), 1);
    assert_eq!(view.messages[0].msg_type, MessageType::Question);
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(view_of(&o, &run, &task.id).await.display, "waiting");
}
