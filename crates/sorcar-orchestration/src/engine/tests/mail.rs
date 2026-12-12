use std::time::{Duration, Instant};

use serde_json::json;

use super::*;
use crate::backend::SoMessageKind;
use crate::error::codes;
use crate::model::{DispatchStatus, MessageType, Priority, TaskStatus};

#[tokio::test]
async fn orch_009_worker_done_succeeded_completes_and_promotes() {
    let (o, _) = setup();
    let (run, task, r) = dispatched(&o).await;
    let dependent = o
        .task_create(TaskCreateInput {
            run: Some(run.id.clone()),
            spec: "after".into(),
            deps: Some(format!("[\"{}\"]", task.id)),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(dependent.status, TaskStatus::Pending);
    let receipt = o
        .send(worker_done(&r, Some("succeeded"), "did it"))
        .await
        .unwrap();
    assert!(receipt.message_id.is_some());
    assert_eq!(
        dispatch_of(&o, &r.dispatch_id).await.status,
        DispatchStatus::Completed
    );
    let t = task_of(&o, &task.id).await;
    assert_eq!(t.status, TaskStatus::Completed);
    assert_eq!(t.result.as_deref(), Some("did it"));
    assert_eq!(task_of(&o, &dependent.id).await.status, TaskStatus::Ready);
}

#[tokio::test]
async fn orch_009_worker_done_failed_fails_dispatch_and_task() {
    let (o, _) = setup();
    let (_, task, r) = dispatched(&o).await;
    o.send(worker_done(&r, Some("failed"), "no repo access"))
        .await
        .unwrap();
    assert_eq!(
        dispatch_of(&o, &r.dispatch_id).await.status,
        DispatchStatus::Failed
    );
    assert_eq!(task_of(&o, &task.id).await.status, TaskStatus::Failed);
    // A failed task can be retried explicitly.
    let retry = o
        .worker_start(WorkerStartInput {
            task: Some(task.id.clone()),
            retry_of: Some(r.dispatch_id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(dispatch_of(&o, &retry.dispatch_id).await.attempt, 2);
}

#[tokio::test]
async fn orch_009_identical_replay_is_a_noop_and_foreign_dispatch_is_rejected() {
    let (o, _) = setup();
    let (run, task, r) = dispatched(&o).await;
    o.send(worker_done(&r, Some("succeeded"), "did it"))
        .await
        .unwrap();
    let before_inbox = inbox_of(&o, &run).await;
    let before_task = task_of(&o, &task.id).await;
    let replay = o
        .send(worker_done(&r, Some("succeeded"), "did it"))
        .await
        .unwrap();
    assert!(replay.duplicate);
    assert_eq!(inbox_of(&o, &run).await, before_inbox);
    assert_eq!(task_of(&o, &task.id).await, before_task);

    let other = new_task(&o, &run, "other").await;
    let r_other = start(&o, &other).await;
    let mut foreign = worker_done(&r_other, Some("succeeded"), "x");
    foreign.task_id = Some(task.id.clone());
    let err = o.send(foreign).await.unwrap_err();
    assert_eq!(err.code, codes::CONFLICT);
    assert_eq!(
        dispatch_of(&o, &r_other.dispatch_id).await.status,
        DispatchStatus::Dispatched
    );
}

#[tokio::test]
async fn orch_009_worker_done_without_outcome_is_invalid() {
    let (o, _) = setup();
    let (_, _, r) = dispatched(&o).await;
    let err = o.send(worker_done(&r, None, "x")).await.unwrap_err();
    assert_eq!(err.code, codes::INVALID_ARGUMENT);
}

#[tokio::test]
async fn orch_015_worker_escalation_is_high_priority() {
    let (o, _) = setup();
    let (run, task, r) = dispatched(&o).await;
    o.send(SendInput {
        from: Some(format!("dispatch:{}", r.dispatch_id)),
        msg_type: Some("escalation".into()),
        subject: Some("Blocked: no repo access".into()),
        body: Some("cannot clone".into()),
        task_id: Some(task.id.clone()),
        dispatch_id: Some(r.dispatch_id.clone()),
        ..Default::default()
    })
    .await
    .unwrap();
    let inbox = inbox_of(&o, &run).await;
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].msg_type, MessageType::Escalation);
    assert_eq!(inbox[0].subject, "Blocked: no repo access");
    assert_eq!(inbox[0].priority, Priority::High);
}

fn status(subject: &str) -> SendInput {
    SendInput {
        subject: Some(subject.into()),
        body: Some("b".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn orch_016_check_returns_fifo_and_consumes() {
    let (o, _) = setup();
    new_run(&o).await;
    for s in ["one", "two", "three"] {
        o.send(status(s)).await.unwrap();
    }
    let first = o.check(CheckInput::default()).await.unwrap();
    let subjects: Vec<_> = first.messages.iter().map(|m| m.subject.as_str()).collect();
    assert_eq!(subjects, vec!["one", "two", "three"]);
    assert!(first.messages.iter().all(|m| m.read));
    let second = o.check(CheckInput::default()).await.unwrap();
    assert!(second.messages.is_empty());
    assert_eq!(second.text, "No messages.");
}

#[tokio::test]
async fn orch_016_peek_leaves_messages_unread() {
    let (o, _) = setup();
    new_run(&o).await;
    o.send(status("one")).await.unwrap();
    let peek = CheckInput {
        peek: true,
        ..Default::default()
    };
    assert_eq!(o.check(peek.clone()).await.unwrap().messages.len(), 1);
    assert_eq!(o.check(peek).await.unwrap().messages.len(), 1);
    assert!(
        !o.check(CheckInput::default()).await.unwrap().messages[0]
            .subject
            .is_empty()
    );
}

#[tokio::test]
async fn orch_016_check_wait_returns_when_mail_arrives() {
    let (o, _) = setup();
    let (_, _, r) = dispatched(&o).await;
    let waiter = {
        let o = Arc::clone(&o);
        tokio::spawn(async move {
            let started = Instant::now();
            let view = o
                .check(CheckInput {
                    wait: true,
                    timeout_ms: Some(30_000),
                    ..Default::default()
                })
                .await
                .unwrap();
            (view, started.elapsed())
        })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    o.send(worker_done(&r, Some("succeeded"), "ok"))
        .await
        .unwrap();
    let (view, elapsed) = waiter.await.unwrap();
    assert_eq!(view.messages.len(), 1);
    assert_eq!(view.messages[0].msg_type, MessageType::WorkerDone);
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
}

#[tokio::test]
async fn orch_013_ask_times_out_and_question_stays_pending() {
    let (o, _) = setup();
    let (run, _, r) = dispatched(&o).await;
    let err = o
        .ask(AskInput {
            from: Some(format!("dispatch:{}", r.dispatch_id)),
            question: "which database?".into(),
            timeout_ms: Some(200),
            wait: true,
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, codes::TIMEOUT);
    let id = err.data.as_ref().unwrap()["messageId"]
        .as_str()
        .unwrap()
        .to_string();
    let inbox = inbox_of(&o, &run).await;
    let q = inbox.iter().find(|m| m.id == id).unwrap();
    assert_eq!(q.msg_type, MessageType::Question);
    assert!(!q.answered);
}

#[tokio::test]
async fn orch_013_ask_timeout_bounds() {
    let (o, _) = setup();
    let (_, _, r) = dispatched(&o).await;
    for t in [0, 1_800_001] {
        let err = o
            .ask(AskInput {
                from: Some(format!("dispatch:{}", r.dispatch_id)),
                question: "q".into(),
                timeout_ms: Some(t),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, codes::INVALID_ARGUMENT, "{t}");
    }
    o.ask(AskInput {
        from: Some(format!("dispatch:{}", r.dispatch_id)),
        question: "q".into(),
        timeout_ms: Some(1_800_000),
        ..Default::default()
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn orch_014_reply_to_so_question_sends_answer_then_message() {
    let (o, fake) = setup();
    let (run, _, r) = dispatched(&o).await;
    o.handle_event(event(
        &r.so_run_id,
        "question_asked",
        json!({"question": "which database?", "options": ["sqlite", "postgres"]}),
    ))
    .await
    .unwrap();
    let q = inbox_of(&o, &run).await.pop().unwrap();
    let first = o
        .reply(ReplyInput {
            id: q.id.clone(),
            body: "sqlite".into(),
        })
        .await
        .unwrap();
    assert_eq!(first.delivered_as, "answer");
    let second = o
        .reply(ReplyInput {
            id: q.id.clone(),
            body: "actually postgres".into(),
        })
        .await
        .unwrap();
    assert_eq!(second.delivered_as, "message");
    let sent = fake.messages();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        (sent[0].run_id.as_str(), sent[0].text.as_str(), sent[0].kind),
        (r.so_run_id.as_str(), "sqlite", SoMessageKind::Answer)
    );
    assert_eq!(sent[1].kind, SoMessageKind::Message);
}

#[tokio::test]
async fn orch_014_reply_wakes_the_waiting_cli_ask() {
    let (o, fake) = setup();
    let (_, _, r) = dispatched(&o).await;
    let asker = {
        let o = Arc::clone(&o);
        let from = format!("dispatch:{}", r.dispatch_id);
        tokio::spawn(async move {
            o.ask(AskInput {
                from: Some(from),
                question: "which database?".into(),
                options: vec!["sqlite".into(), "postgres".into()],
                timeout_ms: Some(30_000),
                wait: true,
                ..Default::default()
            })
            .await
        })
    };
    let q = o
        .check(CheckInput {
            wait: true,
            timeout_ms: Some(10_000),
            ..Default::default()
        })
        .await
        .unwrap()
        .messages
        .remove(0);
    assert_eq!(q.options, vec!["sqlite", "postgres"]);
    o.reply(ReplyInput {
        id: q.id.clone(),
        body: "sqlite".into(),
    })
    .await
    .unwrap();
    let out = asker.await.unwrap().unwrap();
    assert_eq!(out.answer.as_deref(), Some("sqlite"));
    assert_eq!(out.message_id, q.id);
    // The CLI path answers in-process; SO is not messaged.
    assert!(fake.messages().is_empty());
}

#[tokio::test]
async fn orch_024_send_to_dispatch_is_delivered_live() {
    let (o, fake) = setup();
    let (_, _, r) = dispatched(&o).await;
    let receipt = o
        .send(SendInput {
            to: Some(format!("dispatch:{}", r.dispatch_id)),
            body: Some("also update docs".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(receipt.deliveries.len(), 1);
    assert!(!receipt.deliveries[0].resumed);
    let sent = fake.messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].run_id, r.so_run_id);
    assert_eq!(sent[0].text, "also update docs");
    assert_eq!(sent[0].kind, SoMessageKind::Message);
}

#[tokio::test]
async fn orch_024_message_to_finished_worker_says_resumed() {
    let (o, fake) = setup();
    let (_, _, r) = dispatched(&o).await;
    o.send(worker_done(&r, Some("succeeded"), "ok"))
        .await
        .unwrap();
    fake.set_resumed(&r.so_run_id);
    let receipt = o
        .send(SendInput {
            to: Some(format!("dispatch:{}", r.dispatch_id)),
            body: Some("one more thing".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(receipt.deliveries[0].resumed);
}

#[tokio::test]
async fn orch_024_at_all_reaches_every_live_dispatch_not_the_coordinator() {
    let (o, fake) = setup();
    let (run, _, r1) = dispatched(&o).await;
    let t2 = new_task(&o, &run, "b").await;
    let r2 = start(&o, &t2).await;
    let t3 = new_task(&o, &run, "c").await;
    let r3 = start(&o, &t3).await;
    o.send(worker_done(&r3, Some("succeeded"), "ok"))
        .await
        .unwrap();
    let inbox_before = inbox_of(&o, &run).await.len();
    let receipt = o
        .send(SendInput {
            to: Some("@all".into()),
            body: Some("rebase on main".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut targets: Vec<_> = fake.messages().into_iter().map(|m| m.run_id).collect();
    targets.sort();
    let mut expected = vec![r1.so_run_id, r2.so_run_id];
    expected.sort();
    assert_eq!(targets, expected);
    assert_eq!(receipt.deliveries.len(), 2);
    assert_eq!(inbox_of(&o, &run).await.len(), inbox_before);
}
