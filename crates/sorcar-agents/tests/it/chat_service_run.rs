//! CHAT-001..007 against a real in-process SO supervisor and scripted fake-harness accounts.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::time::{Duration, Instant};

use serde_json::json;
use so_core::proto::{AskParentParams, AskParentResult, ListRunsParams, METHOD_ASK_PARENT};
use so_core::{Harness, RunState};
use sorcar_agents::service::{SendOutcome, start_failure_view};
use sorcar_agents::status::ChatStatus;
use sorcar_agents::tools::ToolState;
use sorcar_agents::view::ItemView;
use sorcar_so::SupervisorClient;
use sorcar_so::testing::{PROMPT, expect_stdin, init_msg, script};
use tokio::time::timeout_at;

use crate::service_support::*;

#[tokio::test]
async fn chat_001_start_spawns_run_in_workspace() {
    let fx = Fx::new(&[("claude-a", finishing())]).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();

    // The chat records its run id, and the local record holds the same one.
    let run = fx.svc.run_id(&chat).unwrap().expect("run id recorded");
    let rec = &fx.svc.list(None, None).unwrap()[0];
    assert_eq!(rec.run_id.as_deref(), Some(run.as_str()));
    assert_eq!(rec.workspace, fx.workspace());

    // SO's own view of the run: cwd = the workspace, harness claude, no worktree (isolation
    // none), and the run is the only one.
    let v = fx.run_view(&chat).await;
    assert_eq!(v.run_id, run);
    assert_eq!(v.cwd.as_deref(), Some(fx.workspace().as_str()));
    assert_eq!(v.harness, Some(Harness::Claude));
    assert!(v.worktree.is_none() && v.branch.is_none(), "{v:?}");
    let runs = fx
        .conn
        .list_runs(ListRunsParams::default())
        .await
        .unwrap()
        .runs;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, run);

    // prose_result: SO's result of the finished run is the reply text, not a structured
    // report.
    wait_status(&fx.svc, &chat, ChatStatus::Done).await;
    let v = fx.run_view(&chat).await;
    assert_eq!(v.result, Some(json!("done")), "{v:?}");
}

#[tokio::test]
async fn chat_001_auto_routing_fills_header() {
    // SoTestEnv's supervisor has no `[[router.levels]]`, so full auto (`harness: auto`) is
    // refused by SO itself ("no level lists a model"). The closest real path: harness and
    // model are pinned, the ACCOUNT is left to SO routing. The header then shows all three
    // as SO resolved them.
    let fx = Fx::new(&[("claude-a", finishing())]).await;
    let mut req = fx.req(PROMPT);
    req.model_ref = Some("claude/claude-sonnet-5-5/medium".into());
    let chat = fx.svc.start(req).await.unwrap();
    let v = wait_status(&fx.svc, &chat, ChatStatus::Done).await;
    assert_eq!(v.header.harness, "Claude", "{v:?}");
    assert_eq!(v.header.account.as_deref(), Some("claude-a"));
    assert_eq!(
        v.header.model.as_deref(),
        Some("claude-sonnet-5-5"),
        "{v:?}"
    );
    // The record keeps what routing chose.
    let rec = &fx.svc.list(None, None).unwrap()[0];
    assert_eq!(rec.harness, Some(Harness::Claude));
    assert_eq!(rec.account.as_deref(), Some("claude-a"));
}

#[tokio::test]
async fn chat_002_streams_assistant_and_tool_rows() {
    let fx = Fx::new(&[("claude-a", finishing())]).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    let v = wait_status(&fx.svc, &chat, ChatStatus::Done).await;

    // prompt, then the tool row and the reply, in event order, with the tool marked done.
    assert!(matches!(&v.items[0], ItemView::User { text, .. } if text == PROMPT));
    let tool = v
        .items
        .iter()
        .position(|i| matches!(i, ItemView::Tool { .. }))
        .expect("a tool row");
    let reply = v
        .items
        .iter()
        .position(|i| matches!(i, ItemView::Assistant { .. }))
        .expect("an assistant block");
    assert!(tool < reply, "{:#?}", v.items);
    match &v.items[tool] {
        ItemView::Tool { label, state, .. } => {
            assert_eq!(label, "Bash");
            assert_eq!(*state, ToolState::Done);
        }
        _ => unreachable!(),
    }
    assert_eq!(
        v.items
            .iter()
            .filter(|i| matches!(i, ItemView::Tool { .. }))
            .count(),
        1
    );
    assert_eq!(assistant_texts(&v), vec!["done".to_string()]);
}

#[tokio::test]
async fn chat_003_follow_up_resumes_finished_run() {
    let env = sorcar_so::testing::SoTestEnv::new();
    write_resumable(
        &env,
        "claude-a",
        &finishing(),
        &script_resume("and now add tests"),
    );
    let fx = Fx::with_env(env).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Done).await;
    let run = fx.svc.run_id(&chat).unwrap().unwrap();

    let out = fx.svc.send(&chat, "and now add tests").await.unwrap();
    assert!(matches!(out, SendOutcome::Sent { .. }), "{out:?}");
    // The run goes back to running (a second attempt on the same native session) and the
    // reply of the resumed turn arrives in the same chat.
    let v = wait_view(&fx.svc, &chat, "second reply", |v| {
        v.status == ChatStatus::Done && assistant_texts(v).len() == 2
    })
    .await;
    assert_eq!(user_texts(&v), vec![PROMPT, "and now add tests"]);
    assert_eq!(fx.svc.run_id(&chat).unwrap().unwrap(), run);
    let runs = fx
        .conn
        .list_runs(ListRunsParams::default())
        .await
        .unwrap()
        .runs;
    assert_eq!(runs.len(), 1, "a follow-up must not create a run");
    let launches = fx.launches("claude-a");
    assert_eq!(launches.len(), 2);
    assert!(launches[1].iter().any(|a| a == "--resume"), "{launches:?}");
    let sv = fx.run_view(&chat).await;
    assert!(
        sv.recent_events
            .iter()
            .any(|e| e.event_type == so_core::EventType::StateChanged
                && e.data["from"] == "succeeded"
                && e.data["to"] == "running")
    );
}

fn script_resume(expected: &str) -> String {
    script(
        &[expect_stdin(expected)]
            .into_iter()
            .chain(turn())
            .collect::<Vec<_>>(),
    )
}

#[tokio::test]
async fn chat_003_message_to_running_run_is_live() {
    let steps: Vec<_> = [
        expect_stdin(PROMPT),
        json!({"stdout": init_msg()}),
        expect_stdin("steer me"),
    ]
    .into_iter()
    .chain(turn())
    .collect();
    let fx = Fx::new(&[("claude-a", script(&steps))]).await;
    let deadline = tokio::time::Instant::now() + LIVE_STEERING_TIMEOUT;
    let chat = timeout_at(deadline, fx.svc.start(fx.req(PROMPT)))
        .await
        .expect("timed out starting the live steering chat")
        .unwrap();
    fx.wait_running(&chat, deadline).await.unwrap();

    let out = timeout_at(deadline, fx.svc.steer(&chat, "steer me"))
        .await
        .expect("timed out sending the live steer")
        .unwrap();
    assert!(matches!(out, SendOutcome::Sent { .. }), "{out:?}");
    // The harness only finishes once it has read the text: the run got it live, in its one
    // and only launch.
    let v = timeout_at(deadline, wait_status(&fx.svc, &chat, ChatStatus::Done))
        .await
        .unwrap_or_else(|_| {
            panic!(
                "timed out waiting for the steered turn to finish; chat view: {:#?}; harness input: {:?}",
                fx.svc.view(&chat),
                fx.stdin_lines("claude-a")
            )
        });
    assert_eq!(user_texts(&v), vec![PROMPT, "steer me"]);
    assert_eq!(fx.launches("claude-a").len(), 1);
    assert!(
        fx.stdin_lines("claude-a")
            .iter()
            .any(|l| l.contains("steer me"))
    );
    let turn = v.items.iter().find_map(|i| match i {
        ItemView::User {
            text, send_state, ..
        } if text == "steer me" => Some(send_state.clone()),
        _ => None,
    });
    assert_eq!(turn.as_deref(), Some("sent"));
}

#[tokio::test]
async fn chat_004_messages_queue_while_working_and_flush_as_one_follow_up() {
    let steps: Vec<_> = [
        expect_stdin(PROMPT),
        json!({"stdout": init_msg()}),
        json!({"sleep_ms": 600}),
    ]
    .into_iter()
    .chain(turn())
    .collect();
    let env = sorcar_so::testing::SoTestEnv::new();
    let resume = script_resume("Queued #1");
    write_resumable(&env, "claude-a", &script(&steps), &resume);
    let fx = Fx::with_env(env).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Working).await;
    for t in ["first", "second"] {
        let out = fx.svc.send(&chat, t).await.unwrap();
        assert!(matches!(out, SendOutcome::Queued { .. }), "{out:?}");
    }
    let v = fx.svc.view(&chat).unwrap();
    assert_eq!(
        v.queued.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
        ["first", "second"]
    );
    // Both go out as one follow-up when the turn ends.
    let v = wait_view(&fx.svc, &chat, "flushed follow-up", |v| {
        v.queued.is_empty() && v.status == ChatStatus::Done && assistant_texts(v).len() == 2
    })
    .await;
    let joined = "Queued #1\n\nfirst\n\n---\n\nQueued #2\n\nsecond";
    assert!(
        user_texts(&v).contains(&joined.to_string()),
        "{:?}",
        user_texts(&v)
    );
    assert_eq!(fx.launches("claude-a").len(), 2);
}

#[tokio::test]
async fn chat_005_send_error_marks_not_sent_and_retry() {
    let env = sorcar_so::testing::SoTestEnv::new();
    write_resumable(&env, "claude-a", &finishing(), &script_resume("again"));
    let fx = Fx::with_env(env).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Done).await;

    // SO goes away: the send fails and the message is kept as "not sent" with the error.
    fx.env.stop_supervisor().await;
    let out = fx.svc.send(&chat, "again").await.unwrap();
    let SendOutcome::NotSent { message_id, error } = out else {
        panic!("expected not sent, got {out:?}");
    };
    assert!(!error.is_empty());
    let v = fx.svc.view(&chat).unwrap();
    assert_eq!(v.status, ChatStatus::Done, "nothing runs");
    for item in &v.items {
        if let ItemView::User {
            id,
            send_state,
            retry,
            error: e,
            ..
        } = item
        {
            if *id == message_id {
                assert_eq!(send_state, "not_sent");
                assert!(*retry);
                assert_eq!(e.as_deref(), Some(error.as_str()));
            } else {
                assert!(!retry, "retry is offered only for the unsent message");
            }
        }
    }
    // A message that was sent cannot be retried.
    assert!(fx.svc.retry(&chat, "prompt").await.is_err());

    // SO is back: retry sends exactly that message and the run resumes.
    fx.env.start_supervisor().await.unwrap();
    let out = fx.svc.retry(&chat, &message_id).await.unwrap();
    assert!(matches!(out, SendOutcome::Sent { .. }), "{out:?}");
    let v = wait_view(&fx.svc, &chat, "reply to the retried message", |v| {
        v.status == ChatStatus::Done && assistant_texts(v).len() == 2
    })
    .await;
    assert_eq!(user_texts(&v), vec![PROMPT, "again"]);
}

#[tokio::test]
async fn chat_006_stop_cancels_and_idles_within_5s_keeping_queue() {
    let fx = Fx::new(&[("claude-a", idle_script())]).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Working).await;
    // A steer message the agent never answers, and a queued card.
    fx.svc.steer(&chat, "hurry up").await.unwrap();
    let out = fx.svc.send(&chat, "later").await.unwrap();
    assert!(matches!(out, SendOutcome::Queued { .. }));

    let started = Instant::now();
    fx.svc.stop(&chat).await.unwrap();
    let v = wait_status(&fx.svc, &chat, ChatStatus::Idle).await;
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    // Queued cards are kept, unsent; the cut-off steer message is marked.
    assert_eq!(v.queued.len(), 1);
    assert_eq!(v.queued[0].text, "later");
    assert!(v.items.iter().any(|i| matches!(i,
        ItemView::User { text, not_answered: true, .. } if text == "hurry up")));
    // SO really cancelled the run.
    eventually("run cancelled", || async {
        (fx.run_view(&chat).await.state == RunState::Cancelled).then_some(())
    })
    .await;
    // The run's end must not flip the chat away from idle nor flush the queue.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let v = fx.svc.view(&chat).unwrap();
    assert_eq!(v.status, ChatStatus::Idle);
    assert_eq!(v.queued.len(), 1);
    assert!(
        !fx.stdin_lines("claude-a")
            .iter()
            .any(|l| l.contains("later"))
    );
}

#[tokio::test]
async fn chat_007_question_waits_then_answer_resumes() {
    let fx = Fx::new(&[("claude-a", idle_script())]).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Working).await;

    // What SO's own ask_parent tests do: the run asks through its own authenticated
    // connection (a fake harness cannot call the MCP tool itself).
    let run = fx.svc.run_id(&chat).unwrap().unwrap();
    let token = std::fs::read_to_string(fx.env.paths().run_dir(&run).join("rpc-token")).unwrap();
    let child = SupervisorClient::connect(fx.env.socket()).await.unwrap();
    let _: serde_json::Value = child
        .call(
            "hello",
            json!({"client": "agent", "cwd": "/", "run_id": run, "run_token": token}),
        )
        .await
        .unwrap();
    let asker = tokio::spawn(async move {
        child
            .call::<_, AskParentResult>(
                METHOD_ASK_PARENT,
                AskParentParams {
                    question: "which database?".into(),
                    options: Some(vec!["sqlite".into(), "postgres".into()]),
                },
            )
            .await
            .unwrap()
    });

    let v = wait_status(&fx.svc, &chat, ChatStatus::Waiting).await;
    let q = v.question.expect("open question");
    assert_eq!(q.text, "which database?");
    assert_eq!(q.choices, ["sqlite", "postgres"]);

    let out = fx.svc.answer(&chat, "sqlite").await.unwrap();
    assert!(matches!(out, SendOutcome::Sent { .. }), "{out:?}");
    // SO delivered kind=answer to the asking run, and the chat is working again.
    let answer = tokio::time::timeout(Duration::from_secs(30), asker)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(answer.answer, "sqlite");
    assert!(!answer.timed_out);
    let v = wait_view(&fx.svc, &chat, "working again", |v| {
        v.status == ChatStatus::Working && v.question.is_none()
    })
    .await;
    assert!(v.items.iter().any(|i| matches!(i,
        ItemView::Question { answer: Some(a), .. } if a == "sqlite")));
    fx.svc.stop(&chat).await.unwrap();
}

#[tokio::test]
async fn chat_009_contradicting_ref_shows_invalid_params_and_creates_no_run() {
    let fx = Fx::new(&[("claude-a", finishing())]).await;
    let mut req = fx.req(PROMPT);
    // Harness claude, but the ref names codex.
    req.model_ref = Some("codex/gpt-6.1-sol/high".into());

    let failure = fx.svc.start(req.clone()).await.unwrap_err();
    assert_eq!(
        failure.code,
        Some(so_core::proto::INVALID_PARAMS),
        "{failure:?}"
    );
    assert!(!failure.message.is_empty());
    assert!(!failure.open_accounts, "not an accounts problem");
    // The banner shows SO's own message.
    let banner = start_failure_view(&req, failure.clone()).banner.unwrap();
    assert_eq!(banner.message, failure.message);
    // No chat record and no run in SO.
    assert!(fx.svc.list(None, None).unwrap().is_empty());
    let runs = fx
        .conn
        .list_runs(ListRunsParams::default())
        .await
        .unwrap()
        .runs;
    assert!(runs.is_empty(), "{runs:?}");
    assert!(fx.launches("claude-a").is_empty());
}

#[tokio::test]
async fn chat_016_new_command_starts_new_chat_same_workspace_and_harness() {
    let fx = Fx::new(&[("claude-a", finishing())]).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Done).await;
    let old_run = fx.svc.run_id(&chat).unwrap().unwrap();
    let stdin_before = fx.stdin_lines("claude-a");

    // `/new` is a command: nothing is sent to the old run, no turn is added.
    let out = fx.svc.send(&chat, "/new").await.unwrap();
    assert_eq!(
        out,
        SendOutcome::Command(sorcar_agents::composer::SlashCommand::New)
    );
    assert_eq!(fx.stdin_lines("claude-a"), stdin_before);
    assert_eq!(user_texts(&fx.svc.view(&chat).unwrap()), vec![PROMPT]);

    // The new chat: same workspace and harness, its own run.
    let req = fx.svc.new_chat_request(&chat, "a fresh start").unwrap();
    assert_eq!(req.workspace_path, fx.workspace());
    assert_eq!(req.harness.as_deref(), Some("claude"));
    let new_chat = fx.svc.start(req).await.unwrap();
    assert_ne!(new_chat, chat);
    let new_run = fx.svc.run_id(&new_chat).unwrap().unwrap();
    assert_ne!(new_run, old_run);
    let v = fx.run_view(&new_chat).await;
    assert_eq!(v.harness, Some(Harness::Claude));
    assert_eq!(v.cwd.as_deref(), Some(fx.workspace().as_str()));
    assert!(matches!(
        fx.svc.new_chat_request("nope", "x"),
        Err(sorcar_agents::service::ChatError::UnknownChat(_))
    ));
}
