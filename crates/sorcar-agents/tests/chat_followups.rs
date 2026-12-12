//! CHAT-003 without a supervisor, so it runs on every platform: a follow-up to a finished run
//! is the `send_message` that resumes the same run; a message to a running run is delivered
//! live and shown as a user turn.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod common;

use chrono::Utc;
use common::*;
use so_core::proto::RunView;
use so_core::{MessageKind, RunState};
use sorcar_agents::session::{ChatSession, Submit};
use sorcar_agents::status::ChatStatus;
use sorcar_agents::transcript::{SendState, TurnKind};
use sorcar_agents::view::{ChatViewModel, ItemView};

fn session_in(state: RunState) -> ChatSession {
    let mut s = ChatSession::new("chat-1", "/work/w");
    s.started("run-7", state);
    s
}

fn user_rows(s: &ChatSession) -> Vec<(String, String)> {
    ChatViewModel::from_session(s, Utc::now())
        .items
        .into_iter()
        .filter_map(|i| match i {
            ItemView::User {
                text, send_state, ..
            } => Some((text, send_state)),
            _ => None,
        })
        .collect()
}

#[test]
fn chat_003_follow_up_to_a_finished_run_resumes_the_same_run() {
    let mut s = session_in(RunState::Succeeded);
    assert_eq!(s.status, ChatStatus::Done);

    let Submit::Send { message_id, params } = s.submit("m1", "and now add tests") else {
        panic!("a finished chat sends the follow-up, it does not queue it");
    };
    assert_eq!(message_id, "m1");
    // The effect is SO `send_message` on the run the chat already has: no new run.
    assert_eq!(params.run, "run-7");
    assert_eq!(params.text, "and now add tests");
    assert_eq!(params.kind, Some(MessageKind::Message));
    assert_eq!(s.run_id.as_deref(), Some("run-7"));
    // The chat goes back to working at once; the turn is a follow-up, not yet acknowledged.
    assert_eq!(s.status, ChatStatus::Working);
    let turn = s.transcript.turn("m1").unwrap();
    assert_eq!(turn.kind, TurnKind::FollowUp);
    assert_eq!(turn.send, SendState::Sending);

    s.ack("m1");
    assert_eq!(s.transcript.turn("m1").unwrap().send, SendState::Sent);
}

#[test]
fn chat_003_run_returning_to_running_keeps_the_follow_up_in_the_transcript() {
    let mut s = session_in(RunState::Succeeded);
    s.apply_event(&said(1, "first reply"));
    assert!(matches!(
        s.submit("m1", "and now add tests"),
        Submit::Send { .. }
    ));
    s.ack("m1");
    // SO resumes the same native session: `succeeded` -> `running` on the same run id.
    let effects = s.apply_event(&state(2, "running"));
    assert!(effects.is_empty());
    s.apply_event(&said(3, "tests added"));
    assert_eq!(s.run_id.as_deref(), Some("run-7"));
    assert_eq!(
        user_rows(&s),
        vec![("and now add tests".to_string(), "sent".to_string())]
    );
}

#[test]
fn chat_003_message_to_a_running_run_is_delivered_live_and_shown_as_a_user_turn() {
    let mut s = session_in(RunState::Running);
    assert!(s.status.is_live());

    let Submit::Send { message_id, params } = s.steer("m1", "use the other crate") else {
        panic!("a live message is sent to the run now");
    };
    assert_eq!(message_id, "m1");
    assert_eq!(params.run, "run-7");
    assert_eq!(params.text, "use the other crate");
    assert_eq!(s.status, ChatStatus::Working, "the run stays live");
    assert_eq!(s.transcript.turn("m1").unwrap().kind, TurnKind::Steer);
    // It is in the transcript at once, then marked sent when SO acknowledges.
    assert_eq!(
        user_rows(&s),
        vec![("use the other crate".to_string(), "sending".to_string())]
    );
    s.ack("m1");
    assert_eq!(
        user_rows(&s),
        vec![("use the other crate".to_string(), "sent".to_string())]
    );
}

#[test]
fn chat_003_plain_submit_while_the_agent_waits_is_live_not_a_new_run() {
    // `waiting` with no open question is live too: the text goes to the same run as a steer.
    let mut s = session_in(RunState::Running);
    s.status = ChatStatus::Waiting;
    let Submit::Send { params, .. } = s.submit("m1", "go ahead") else {
        panic!("sent live");
    };
    assert_eq!(params.run, "run-7");
    assert_eq!(s.transcript.turn("m1").unwrap().kind, TurnKind::Steer);
}

#[test]
fn chat_003_failed_follow_up_is_marked_not_sent_and_retries_on_the_same_run() {
    let mut s = session_in(RunState::Succeeded);
    assert!(matches!(
        s.submit("m1", "and now add tests"),
        Submit::Send { .. }
    ));
    s.send_failed("m1", "run not found");
    assert!(matches!(
        s.transcript.turn("m1").unwrap().send,
        SendState::NotSent { .. }
    ));
    let Some(Submit::Send { params, .. }) = s.retry("m1") else {
        panic!("a not-sent message can be retried");
    };
    assert_eq!(
        (params.run.as_str(), params.text.as_str()),
        ("run-7", "and now add tests")
    );
}

#[test]
fn chat_003_chat_without_a_run_sends_nothing() {
    let mut s = ChatSession::new("chat-1", "/work/w");
    assert_eq!(s.submit("m1", "hello"), Submit::NoRun);
    assert!(user_rows(&s).is_empty());
    // Reloading the finished run from SO makes the same follow-up possible.
    let view: RunView = serde_json::from_value(serde_json::json!({
        "run_id": "run-9", "state": "succeeded", "harness": "claude"
    }))
    .unwrap();
    s.load_run(&view);
    let Submit::Send { params, .. } = s.submit("m2", "hello") else {
        panic!("sent");
    };
    assert_eq!(params.run, "run-9");
}
