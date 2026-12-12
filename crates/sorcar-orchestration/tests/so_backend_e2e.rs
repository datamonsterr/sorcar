//! End-to-end tests for `SupervisorBackend` against an in-process SO supervisor.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod support;

use serde_json::json;
use so_core::proto::{AskParentParams, AskParentResult, METHOD_ASK_PARENT};
use sorcar_orchestration::backend::{
    SO_DEPTH_LIMIT, SoBackend, SoEventKind, SoIsolation, SoMessageKind, SoRunState, SoSession,
};
use support::{
    Env, assert_rpc_code, expect_stdin, idle_script, ok_script, turn, wait_event, wait_run_info,
    wait_state_event,
};

#[tokio::test]
async fn so_backend_spawn_isolation_none_finishes_with_summary() {
    let env = Env::new();
    env.account("claude-a", 2, &ok_script(&[]));
    let h = env.start().await;
    let backend = env.backend(&h);
    let session = backend.open_session(&env.repo).await.unwrap();
    assert!(!session.session_id().is_empty());

    let mut events = session.take_events().expect("first take_events succeeds");
    assert!(
        session.take_events().is_none(),
        "second take_events returns None"
    );

    let receipt = session
        .spawn(env.spawn_spec("claude-a", SoIsolation::None))
        .await
        .unwrap();
    assert!(!receipt.run_id.is_empty());

    let finished = wait_event(&mut events, "run_finished", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str()) && ev.kind == SoEventKind::RunFinished
    })
    .await;
    assert_eq!(finished.data["status"], "succeeded");
    assert_eq!(finished.session_id, session.session_id());

    let info = wait_run_info(&session, &receipt.run_id, "succeeded", |info| {
        info.state == SoRunState::Succeeded
    })
    .await;
    assert_eq!(info.session_id, session.session_id());
    assert_eq!(info.harness.as_deref(), Some("claude"));
    assert_eq!(info.account.as_deref(), Some("claude-a"));
    assert_eq!(info.depth, 1);
    assert_eq!(info.summary.as_deref(), Some("done"));
    assert!(info.worktree.is_none());

    h.shutdown().await;
}

#[tokio::test]
async fn so_backend_spawn_worktree_creates_so_branch() {
    let env = Env::new();
    let commit =
        json!({"shell": "git -c user.name=t -c user.email=t@e commit -q --allow-empty -m work"});
    env.account("claude-a", 2, &ok_script(&[commit]));
    let h = env.start().await;
    let backend = env.backend(&h);
    let session = backend.open_session(&env.repo).await.unwrap();
    let mut events = session.take_events().unwrap();

    let receipt = session
        .spawn(env.spawn_spec("claude-a", SoIsolation::Worktree))
        .await
        .unwrap();
    assert!(receipt.warnings.is_empty(), "{:?}", receipt.warnings);

    let wt_ev = wait_event(&mut events, "worktree_created", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str())
            && ev.kind == SoEventKind::WorktreeCreated
    })
    .await;
    let ev_branch = wt_ev.data["branch"].as_str().unwrap();
    assert!(ev_branch.starts_with("so/"), "branch={ev_branch}");
    assert!(wt_ev.data["path"].as_str().is_some());

    wait_event(&mut events, "run_finished", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str()) && ev.kind == SoEventKind::RunFinished
    })
    .await;

    let info = wait_run_info(&session, &receipt.run_id, "succeeded", |info| {
        info.state == SoRunState::Succeeded
    })
    .await;
    assert!(
        info.branch.as_deref().is_some_and(|b| b.starts_with("so/")),
        "branch={:?}",
        info.branch
    );

    h.shutdown().await;
}

#[tokio::test]
async fn so_backend_ask_parent_and_answer() {
    let env = Env::new();
    env.account("claude-a", 2, &idle_script());
    let h = env.start().await;
    let backend = env.backend(&h);
    let session = backend.open_session(&env.repo).await.unwrap();
    let mut events = session.take_events().unwrap();

    let receipt = session
        .spawn(env.spawn_spec("claude-a", SoIsolation::None))
        .await
        .unwrap();
    wait_state_event(&mut events, &receipt.run_id, SoRunState::Running).await;

    let run_client = env.as_run_client(&h, &receipt.run_id).await;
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

    let asked = wait_event(&mut events, "question_asked", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str())
            && ev.kind == SoEventKind::QuestionAsked
    })
    .await;
    assert_eq!(asked.data["question"], "which database?");
    assert_eq!(asked.data["options"], json!(["pg", "sqlite"]));

    let outcome = session
        .send_message(&receipt.run_id, "sqlite", SoMessageKind::Answer)
        .await
        .unwrap();
    assert!(!outcome.resumed);

    let answer = tokio::time::timeout(support::WAIT_TIMEOUT, asker)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(answer.answer, "sqlite");
    assert!(!answer.timed_out);

    wait_event(&mut events, "question_answered", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str())
            && ev.kind == SoEventKind::QuestionAnswered
    })
    .await;

    session.cancel(&receipt.run_id).await.unwrap();
    h.shutdown().await;
}

#[tokio::test]
async fn so_backend_review_diff_reject_and_accept() {
    let env = Env::new();
    let first_commit = json!({
        "shell": "printf 'foo' > foo.txt && git add foo.txt && git -c user.name=t -c user.email=t@e commit -q -m foo"
    });
    let resume_commit = json!({
        "shell": "printf 'bar' > bar.txt && git add bar.txt && git -c user.name=t -c user.email=t@e commit -q -m bar"
    });
    let resume_steps: Vec<_> = [expect_stdin("please add bar"), resume_commit]
        .into_iter()
        .chain(turn())
        .collect();
    env.account_resumable(
        "claude-a",
        2,
        &ok_script(&[first_commit]),
        Some(&support::script(&resume_steps)),
        None,
    );

    let h = env.start().await;
    let backend = env.backend(&h);
    let session = backend.open_session(&env.repo).await.unwrap();
    let mut events = session.take_events().unwrap();

    let mut spec = env.spawn_spec("claude-a", SoIsolation::Worktree);
    spec.review = true;
    spec.checks = vec!["cmd:true".into()];
    let receipt = session.spawn(spec).await.unwrap();

    wait_state_event(&mut events, &receipt.run_id, SoRunState::PendingReview).await;
    let info = session.get_run(&receipt.run_id, true).await.unwrap();
    assert_eq!(info.state, SoRunState::PendingReview);
    let diff = info.diff.expect("diff requested on worktree run");
    assert!(diff.error.is_none(), "{:?}", diff.error);
    assert!(diff.branch.starts_with("so/"));
    assert!(diff.stat.contains("foo.txt"), "stat={}", diff.stat);
    assert!(diff.patch.contains("foo"), "patch={}", diff.patch);

    session
        .reject(&receipt.run_id, "please add bar")
        .await
        .unwrap();
    wait_event(&mut events, "review_rejected", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str())
            && ev.kind == SoEventKind::ReviewRejected
    })
    .await;
    wait_state_event(&mut events, &receipt.run_id, SoRunState::PendingReview).await;

    let info2 = session.get_run(&receipt.run_id, true).await.unwrap();
    let diff2 = info2.diff.expect("diff after reject");
    assert!(diff2.patch.contains("bar"), "patch={}", diff2.patch);

    let accepted = session.accept(&receipt.run_id, true).await.unwrap();
    assert!(accepted.merged, "{accepted:?}");
    assert_eq!(
        std::fs::read_to_string(env.repo.join("bar.txt")).unwrap(),
        "bar"
    );

    wait_event(&mut events, "review_accepted", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str())
            && ev.kind == SoEventKind::ReviewAccepted
    })
    .await;
    wait_event(&mut events, "run_finished", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str()) && ev.kind == SoEventKind::RunFinished
    })
    .await;

    let done = wait_run_info(&session, &receipt.run_id, "succeeded", |info| {
        info.state == SoRunState::Succeeded
    })
    .await;
    assert_eq!(done.state, SoRunState::Succeeded);

    h.shutdown().await;
}

#[tokio::test]
async fn so_backend_operator_accepts_other_session_run() {
    let env = Env::new();
    env.account("claude-a", 2, &ok_script(&[]));
    let h = env.start().await;
    let backend = env.backend(&h);

    let session_a = backend.open_session(&env.repo).await.unwrap();
    let session_b = backend.open_session(&env.repo).await.unwrap();
    let operator = backend.operator().await.unwrap();
    assert!(operator.session_id().is_empty());
    let mut op_events = operator.take_events().unwrap();

    let mut spec = env.spawn_spec("claude-a", SoIsolation::None);
    spec.review = true;
    let receipt = session_b.spawn(spec).await.unwrap();

    wait_state_event(&mut op_events, &receipt.run_id, SoRunState::PendingReview).await;

    // Session A cannot accept a run owned by Session B.
    let cross_err = session_a.accept(&receipt.run_id, false).await;
    assert!(cross_err.is_err());

    let accepted = operator.accept(&receipt.run_id, false).await.unwrap();
    assert!(!accepted.merged);

    wait_event(&mut op_events, "run_finished", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str()) && ev.kind == SoEventKind::RunFinished
    })
    .await;

    let info = wait_run_info(&operator, &receipt.run_id, "succeeded", |info| {
        info.state == SoRunState::Succeeded
    })
    .await;
    assert_eq!(info.session_id, session_b.session_id());

    h.shutdown().await;
}

#[tokio::test]
async fn so_backend_cancel_stops_running_run() {
    let env = Env::new();
    env.account("claude-a", 2, &idle_script());
    let h = env.start().await;
    let backend = env.backend(&h);
    let session = backend.open_session(&env.repo).await.unwrap();
    let mut events = session.take_events().unwrap();

    let receipt = session
        .spawn(env.spawn_spec("claude-a", SoIsolation::None))
        .await
        .unwrap();
    wait_state_event(&mut events, &receipt.run_id, SoRunState::Running).await;

    session.cancel(&receipt.run_id).await.unwrap();
    let finished = wait_event(&mut events, "run_finished cancelled", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str()) && ev.kind == SoEventKind::RunFinished
    })
    .await;
    assert_eq!(finished.data["status"], "cancelled");

    let info = wait_run_info(&session, &receipt.run_id, "cancelled", |info| {
        info.state == SoRunState::Cancelled
    })
    .await;
    assert_eq!(info.state, SoRunState::Cancelled);

    h.shutdown().await;
}

#[tokio::test]
async fn so_backend_depth_limit_returns_32001() {
    let env = Env::new();
    env.account("claude-a", 4, &idle_script());
    let h = env.start().await;
    let backend = env.backend(&h);
    let session0 = backend.open_session(&env.repo).await.unwrap();
    let mut events0 = session0.take_events().unwrap();

    let r1 = session0
        .spawn(env.spawn_spec("claude-a", SoIsolation::None))
        .await
        .unwrap();
    wait_state_event(&mut events0, &r1.run_id, SoRunState::Running).await;

    let session1 = backend
        .open_run_session(&env.repo, &r1.run_id, &env.run_token(&r1.run_id))
        .await
        .unwrap();
    let r2 = session1
        .spawn(env.spawn_spec("claude-a", SoIsolation::None))
        .await
        .unwrap();
    wait_state_event(&mut events0, &r2.run_id, SoRunState::Running).await;
    assert_eq!(session0.get_run(&r2.run_id, false).await.unwrap().depth, 2);

    let session2 = backend
        .open_run_session(&env.repo, &r2.run_id, &env.run_token(&r2.run_id))
        .await
        .unwrap();
    let depth_err = session2
        .spawn(env.spawn_spec("claude-a", SoIsolation::None))
        .await;
    assert_rpc_code(depth_err, SO_DEPTH_LIMIT);

    session0.cancel(&r1.run_id).await.unwrap();
    wait_event(&mut events0, "r1 cancelled", |ev| {
        ev.run_id.as_deref() == Some(r1.run_id.as_str()) && ev.kind == SoEventKind::RunFinished
    })
    .await;
    h.shutdown().await;
}

#[tokio::test]
async fn so_backend_send_message_resumes_finished_run() {
    let env = Env::new();
    let resume_steps: Vec<_> = [expect_stdin("follow up")]
        .into_iter()
        .chain(turn())
        .collect();
    env.account_resumable(
        "claude-a",
        2,
        &ok_script(&[]),
        Some(&support::script(&resume_steps)),
        None,
    );
    let h = env.start().await;
    let backend = env.backend(&h);
    let session = backend.open_session(&env.repo).await.unwrap();
    let mut events = session.take_events().unwrap();

    let receipt = session
        .spawn(env.spawn_spec("claude-a", SoIsolation::None))
        .await
        .unwrap();
    wait_event(&mut events, "first finish", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str()) && ev.kind == SoEventKind::RunFinished
    })
    .await;

    let outcome = session
        .send_message(&receipt.run_id, "follow up", SoMessageKind::Message)
        .await
        .unwrap();
    assert!(outcome.resumed);

    wait_event(&mut events, "resumed finish", |ev| {
        ev.run_id.as_deref() == Some(receipt.run_id.as_str()) && ev.kind == SoEventKind::RunFinished
    })
    .await;
    let info = wait_run_info(&session, &receipt.run_id, "succeeded after resume", |i| {
        i.state == SoRunState::Succeeded
    })
    .await;
    assert_eq!(info.state, SoRunState::Succeeded);

    h.shutdown().await;
}

#[tokio::test]
async fn so_backend_missing_socket_returns_error_without_code() {
    let env = Env::new();
    let missing = env.inner.dir.path().join("missing.sock");
    let backend = sorcar_orchestration::so_backend::SupervisorBackend::new(
        so_supervisor::transport::Endpoint::new(missing),
        env.inner.paths.clone(),
    );
    let err = backend.open_session(&env.repo).await.unwrap_err();
    assert_eq!(err.code, None);
}
