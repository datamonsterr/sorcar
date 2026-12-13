//! Transcript, session and view behaviour: CHAT-001/002/005/006/007/015/019.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use crate::common::*;
use chrono::Duration;
use serde_json::json;
use so_core::proto::{self, RunView};
use so_core::{EventType, Harness, HeadroomStatus, MessageKind, RunState};
use sorcar_agents::session::{ChatSession, Effect, Submit};
use sorcar_agents::spawn::{start_failure_from_rpc, start_failure_unreachable};
use sorcar_agents::status::ChatStatus;
use sorcar_agents::tools::ToolState;
use sorcar_agents::transcript::{Item, Notice, SendState, Transcript};
use sorcar_agents::view::{ChatViewModel, ItemView};

fn running_session() -> ChatSession {
    let mut s = ChatSession::new("chat-1", "/work/w");
    s.started("run-1", RunState::Running);
    s
}

fn finished_session() -> ChatSession {
    let mut s = ChatSession::new("chat-1", "/work/w");
    s.started("run-1", RunState::Succeeded);
    s
}

#[test]
fn chat_001_header_shows_harness_account_and_model_after_routing() {
    let view: RunView = serde_json::from_value(json!({
        "run_id": "run-1", "state": "running",
        "harness": "codex", "account": "codex-b", "model": "gpt-6.1-sol"
    }))
    .unwrap();
    let mut s = ChatSession::new("c", "/work/w");
    s.load_run(&view);
    let vm = ChatViewModel::from_session(&s, now());
    assert_eq!(vm.header.harness, "Codex");
    assert_eq!(vm.header.account.as_deref(), Some("codex-b"));
    assert_eq!(vm.header.model.as_deref(), Some("gpt-6.1-sol"));
    assert_eq!(s.run_id.as_deref(), Some("run-1"));
}

#[test]
fn chat_002_assistant_block_and_one_done_tool_row_in_event_order() {
    let mut t = Transcript::new();
    t.apply_event(&said(1, "Looking at the repo"));
    t.apply_event(&ev(2, EventType::ToolCallStarted, json!({"name": "Bash"})));
    t.apply_event(&ev(
        3,
        EventType::ToolCallFinished,
        json!({"name": "Bash", "ok": true}),
    ));
    assert_eq!(t.items.len(), 2);
    assert!(matches!(&t.items[0], Item::Assistant { text, .. } if text == "Looking at the repo"));
    match &t.items[1] {
        Item::Tool(row) => {
            assert_eq!(row.label.text(), "Bash");
            assert_eq!(row.state, ToolState::Done);
        }
        other => panic!("expected tool row, got {other:?}"),
    }
}

#[test]
fn chat_002_failed_tool_and_duplicate_events() {
    let mut t = Transcript::new();
    let start = ev(1, EventType::ToolCallStarted, json!({"name": "Edit"}));
    assert!(t.apply_event(&start));
    assert!(!t.apply_event(&start), "same event id is applied once");
    t.apply_event(&ev(
        2,
        EventType::ToolCallFinished,
        json!({"name": "Edit", "ok": false}),
    ));
    assert_eq!(t.items.len(), 1);
    assert!(matches!(&t.items[0], Item::Tool(r) if r.state == ToolState::Failed));
}

fn with_reply(text: &str, then_tool: bool) -> Transcript {
    let mut t = Transcript::new();
    t.apply_event(&said(1, text));
    if then_tool {
        t.apply_event(&ev(2, EventType::ToolCallStarted, json!({"name": "Bash"})));
    }
    t
}

fn shown(t: &mut Transcript, preview: &str) -> Option<String> {
    t.set_preview(Some(preview.to_string()));
    t.visible_preview(true)
}

#[test]
fn chat_002_preview_hidden_when_final_reply_has_same_text() {
    let mut crlf = with_reply("Step 1\r\n\r\n\r\nStep 2\u{2028}Step 3", true);
    assert_eq!(shown(&mut crlf, "Step 1\n\nStep 2\nStep 3"), None);
    assert_eq!(shown(&mut crlf, "Step 1 Step 2 Step 3"), None);
    let mut single = with_reply("Step 1 Step 2 Step 3", true);
    assert_eq!(shown(&mut single, "Step 1\u{2028}Step 2\r\nStep 3"), None);

    let prefix = "shared prefix text ".repeat(5);
    let mut multi = with_reply(&format!("{prefix}first\r\n{prefix}second"), true);
    assert_eq!(
        shown(&mut multi, &format!("{}\n\nsecond", prefix.trim())),
        None
    );
    let third = format!("{}\n\nthird", prefix.trim());
    assert_eq!(shown(&mut multi, &third), Some(third));
}

#[test]
fn chat_002_extending_preview_hidden_only_on_trailing_reply() {
    let mut open = with_reply("Line 1\r\nLine 2", false);
    assert_eq!(shown(&mut open, "Line 1 Line 2 Line 3"), None);
    let mut after_tool = with_reply("Done.", true);
    assert_eq!(
        shown(&mut after_tool, "Done. Tests passed."),
        Some("Done. Tests passed.".to_string())
    );
    let mut same = with_reply("Done.", false);
    assert_eq!(shown(&mut same, "Done."), None);
}

#[test]
fn chat_002_new_shorter_reply_and_user_turn_keep_preview_visible() {
    let mut longer = with_reply("Checking the full workspace now.", false);
    assert_eq!(shown(&mut longer, "Done."), Some("Done.".to_string()));
    let mut again = with_reply("Done.", false);
    again.push_user("u2", "Again", sorcar_agents::transcript::TurnKind::FollowUp);
    assert_eq!(shown(&mut again, "Done."), Some("Done.".to_string()));
    let mut idle = with_reply("x", false);
    idle.set_preview(Some("y".into()));
    assert_eq!(
        idle.visible_preview(false),
        None,
        "no preview unless working"
    );
}

#[test]
fn chat_005_send_states_and_retry_only_for_the_failed_message() {
    let mut s = finished_session();
    let Submit::Send { message_id: m1, .. } = s.submit("m1", "first") else {
        panic!("send")
    };
    let Submit::Send { message_id: m2, .. } = s.steer("m2", "second") else {
        panic!("send")
    };
    assert_eq!(s.transcript.turn(&m1).unwrap().send, SendState::Sending);
    s.ack(&m1);
    assert_eq!(s.transcript.turn(&m1).unwrap().send, SendState::Sent);

    s.send_failed(&m2, "SO unreachable");
    assert_eq!(
        s.transcript.turn(&m2).unwrap().send,
        SendState::NotSent {
            error: "SO unreachable".into()
        }
    );
    let vm = ChatViewModel::from_session(&s, now());
    let retries: Vec<(&str, bool)> = vm
        .items
        .iter()
        .filter_map(|i| match i {
            ItemView::User { id, retry, .. } => Some((id.as_str(), *retry)),
            _ => None,
        })
        .collect();
    assert_eq!(retries, vec![("m1", false), ("m2", true)]);
    assert!(s.retry("m1").is_none(), "a sent message offers no retry");
    assert!(matches!(s.retry("m2"), Some(Submit::Send { .. })));
    assert_eq!(s.transcript.turn("m2").unwrap().send, SendState::Sending);
}

#[test]
fn chat_006_stop_idles_keeps_cards_and_marks_cut_off_steer() {
    let mut s = running_session();
    assert!(matches!(
        s.submit("c1", "queued one"),
        Submit::Queued { .. }
    ));
    assert!(matches!(s.steer("s1", "also check x"), Submit::Send { .. }));
    s.ack("s1");

    let effects = s.stop();
    assert_eq!(
        effects,
        vec![Effect::CancelRun {
            run: "run-1".into()
        }]
    );
    assert_eq!(s.status, ChatStatus::Idle);
    assert_eq!(s.composer.cards().len(), 1, "queued cards stay unsent");
    assert!(s.transcript.turn("s1").unwrap().not_answered);

    // SO's late cancellation does not overwrite the local idle state.
    s.apply_event(&state(10, "cancelled"));
    assert_eq!(s.status, ChatStatus::Idle);
    let vm = ChatViewModel::from_session(&s, now());
    assert!(
        vm.items
            .iter()
            .any(|i| matches!(i, ItemView::User { id, not_answered: true, .. } if id == "s1"))
    );
    assert!(!vm.composer.stop_visible);
}

#[test]
fn chat_006_answered_steer_is_not_marked() {
    let mut s = running_session();
    s.steer("s1", "also check x");
    s.apply_event(&said(1, "On it"));
    s.stop();
    assert!(!s.transcript.turn("s1").unwrap().not_answered);
}

#[test]
fn chat_007_question_options_render_and_answer_goes_out_as_kind_answer() {
    let mut s = running_session();
    s.apply_event(&ev(
        1,
        EventType::QuestionAsked,
        json!({"question": "which database?", "options": ["sqlite", "postgres"], "to": null}),
    ));
    s.apply_event(&state(2, "waiting"));
    assert_eq!(s.status, ChatStatus::Waiting);
    let vm = ChatViewModel::from_session(&s, now());
    let q = vm.question.unwrap();
    assert_eq!(q.text, "which database?");
    assert_eq!(q.choices, vec!["sqlite", "postgres"]);

    let Submit::Send { params, .. } = s.answer("a1", "sqlite") else {
        panic!("send")
    };
    assert_eq!(params.run, "run-1");
    assert_eq!(params.text, "sqlite");
    assert_eq!(params.kind, Some(MessageKind::Answer));
    assert_eq!(s.status, ChatStatus::Working);
    assert!(s.transcript.open_question().is_none());
}

#[test]
fn chat_007_typed_text_while_waiting_is_an_answer() {
    let mut s = running_session();
    s.apply_event(&ev(
        1,
        EventType::QuestionAsked,
        json!({"question": "ok?", "options": null}),
    ));
    s.apply_event(&state(2, "waiting"));
    let Submit::Send { params, .. } = s.submit("a1", "yes") else {
        panic!("send")
    };
    assert_eq!(params.kind, Some(MessageKind::Answer));
}

#[test]
fn chat_015_failover_divider_names_both_accounts_and_run_continues() {
    let mut s = running_session();
    s.apply_event(&ev(
        1,
        EventType::Failover,
        json!({"from": "codex-a", "to": "codex-b", "reason": "quota", "error_kind": "quota"}),
    ));
    let vm = ChatViewModel::from_session(&s, now());
    let text = vm
        .items
        .iter()
        .find_map(|i| match i {
            ItemView::Divider { text } => Some(text.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        text.contains("codex-a") && text.contains("codex-b"),
        "{text}"
    );
    assert_eq!(s.status, ChatStatus::Working);
    assert_eq!(s.run_id.as_deref(), Some("run-1"));
}

#[test]
fn chat_015_quota_failure_shows_usage_limit_with_earliest_reset() {
    let mut s = running_session();
    s.header.harness = Some(Harness::Codex);
    s.apply_event(&state(1, "failed"));
    s.apply_event(&finished(2, "failed", Some("quota")));
    assert_eq!(s.status, ChatStatus::Failed);

    let soon = now() + Duration::minutes(90);
    let later = now() + Duration::hours(30);
    let mut a = account("codex-a", Harness::Codex, 0, 2);
    a.headroom = vec![headroom(
        "codex-a",
        HeadroomStatus::Exhausted,
        Some(0.0),
        Some(later),
        Some(40.0),
        None,
    )];
    let mut b = account("codex-b", Harness::Codex, 0, 2);
    b.headroom = vec![headroom(
        "codex-b",
        HeadroomStatus::Exhausted,
        Some(0.0),
        Some(soon),
        Some(40.0),
        None,
    )];
    let mut other = account("claude-a", Harness::Claude, 0, 2);
    other.headroom = vec![headroom(
        "claude-a",
        HeadroomStatus::Exhausted,
        Some(0.0),
        Some(now() + Duration::minutes(5)),
        None,
        None,
    )];
    s.resolve_usage_limit(&harnesses(vec![a, b, other]), now());

    assert!(s.transcript.items.iter().any(
        |i| matches!(i, Item::Notice(Notice::UsageLimit { reset_at: Some(t) }) if *t == soon)
    ));
    let banner = ChatViewModel::from_session(&s, now()).banner.unwrap();
    assert!(
        banner.message.to_lowercase().contains("usage limit"),
        "{}",
        banner.message
    );
    assert!(banner.message.contains("1h 30m"), "{}", banner.message);
    assert!(banner.open_accounts);
}

#[test]
fn chat_019_unavailable_shows_so_message_with_accounts_link_and_no_run_id() {
    let failure = start_failure_from_rpc(proto::UNAVAILABLE, "no eligible account for codex");
    let mut s = ChatSession::new("c", "/work/w");
    s.start_failed(failure);
    assert_eq!(s.run_id, None);
    let banner = ChatViewModel::from_session(&s, now()).banner.unwrap();
    assert_eq!(banner.message, "no eligible account for codex");
    assert!(banner.open_accounts);

    let invalid = start_failure_from_rpc(
        proto::INVALID_PARAMS,
        "model ref names codex but harness is claude",
    );
    assert!(!invalid.open_accounts);
    assert_eq!(invalid.code, Some(proto::INVALID_PARAMS));
}

#[test]
fn chat_019_unreachable_daemon_names_the_socket_path() {
    let f = start_failure_unreachable("/run/user/1000/so/so.sock");
    assert!(f.message.contains("unreachable"));
    assert!(f.message.contains("/run/user/1000/so/so.sock"));
    assert_eq!(f.code, None);
}

#[test]
fn chat_007_question_event_alone_makes_the_chat_wait_and_the_answer_resumes_it() {
    // SO records the question without always emitting a `state_changed` for the wait.
    let mut s = running_session();
    s.apply_event(&ev(
        1,
        EventType::QuestionAsked,
        json!({"question": "which database?", "options": ["sqlite"], "to": null}),
    ));
    assert_eq!(s.status, ChatStatus::Waiting);
    s.apply_event(&ev(
        2,
        EventType::QuestionAnswered,
        json!({"answer": "sqlite"}),
    ));
    assert_eq!(s.status, ChatStatus::Working);
}

#[test]
fn chat_006_late_state_changes_after_stop_keep_the_chat_idle() {
    let mut s = running_session();
    s.stop();
    s.apply_event(&state(1, "running"));
    s.apply_event(&state(2, "cancelled"));
    assert_eq!(s.status, ChatStatus::Idle);
}

#[test]
fn chat_007_late_running_state_change_keeps_waiting_while_a_question_is_open() {
    let mut s = running_session();
    s.apply_event(&ev(
        1,
        EventType::QuestionAsked,
        json!({"question": "which database?", "options": ["sqlite"], "to": null}),
    ));
    assert_eq!(s.status, ChatStatus::Waiting);
    // SO's own `running` bookkeeping can arrive after the question: it is not an answer.
    s.apply_event(&state(2, "running"));
    assert_eq!(s.status, ChatStatus::Waiting);
    assert!(ChatViewModel::from_session(&s, now()).question.is_some());
    // Answering is what puts the chat back to working.
    s.apply_event(&ev(
        3,
        EventType::QuestionAnswered,
        json!({"answer": "sqlite"}),
    ));
    assert_eq!(s.status, ChatStatus::Working);
}

#[test]
fn chat_020_deltas_survive_tool_events_and_reconcile_once() {
    let mut t = Transcript::new();
    let delta = |id, text: &str| {
        ev(
            id,
            EventType::AssistantDelta,
            json!({"item_id":"m1","text":text}),
        )
    };
    assert!(t.apply_event(&delta(1, "Project ")));
    assert!(!t.apply_event(&delta(1, "Project ")));
    t.apply_event(&delta(2, "summary"));
    assert_eq!(t.visible_preview(true).as_deref(), Some("Project summary"));
    t.apply_event(&ev(3, EventType::ToolCallStarted, json!({"name":"Read"})));
    t.apply_event(&ev(
        4,
        EventType::ToolCallFinished,
        json!({"name":"Read","ok":true}),
    ));
    assert_eq!(t.visible_preview(true).as_deref(), Some("Project summary"));
    t.apply_event(&ev(
        5,
        EventType::AssistantMessage,
        json!({"item_id":"m1","excerpt":"Project…","text":"Project summary."}),
    ));
    assert_eq!(t.visible_preview(true), None);
    assert!(
        matches!(&t.items[..], [Item::Tool(row), Item::Assistant { text, .. }] if row.state == ToolState::Done && text == "Project summary.")
    );
}

#[test]
fn chat_021_native_decisions_are_separate_from_worker_questions() {
    let mut t = Transcript::new();
    t.apply_event(&ev(
        1,
        EventType::QuestionAsked,
        json!({"question":"which database?","options":["sqlite","postgres"]}),
    ));
    t.apply_event(&ev(
        2,
        EventType::ApprovalRequested,
        json!({"request_id":"R","description":"Read file"}),
    ));
    t.apply_event(&ev(
        3,
        EventType::ApprovalResolved,
        json!({"request_id":"other","allowed":true}),
    ));
    assert!(matches!(
        t.items.last(),
        Some(Item::Approval { allowed: None, .. })
    ));
    t.apply_event(&ev(
        4,
        EventType::ApprovalResolved,
        json!({"request_id":"R","allowed":false}),
    ));
    assert!(matches!(
        t.items.last(),
        Some(Item::Approval {
            allowed: Some(false),
            ..
        })
    ));
    assert!(matches!(t.items.first(),Some(Item::Question(q)) if q.answer.is_none()));
}
