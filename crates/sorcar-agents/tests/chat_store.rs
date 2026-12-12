//! The local chat record (CHAT-010): store round trips and the merge with SO's transcript.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use so_core::proto::RunView;
use sorcar_agents::composer::QueuedCard;
use sorcar_agents::history::ChatRecord;
use sorcar_agents::status::ChatStatus;
use sorcar_agents::store::ChatStore;
use sorcar_agents::transcript::{Item, LocalTurn, SendState, Transcript, TurnKind, UserTurn};

fn at(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_765_000_000 + secs, 0).unwrap()
}

fn turn(id: &str, text: &str, kind: TurnKind, send: SendState) -> UserTurn {
    UserTurn {
        id: id.into(),
        text: text.into(),
        kind,
        send,
        not_answered: false,
    }
}

#[test]
fn chat_010_store_round_trips_chat_turns_and_queue_through_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chats.db");
    let record = ChatRecord {
        id: "c1".into(),
        workspace: "/w".into(),
        title: "Fix".into(),
        harness: Some(so_core::Harness::Codex),
        account: Some("codex-a".into()),
        model: Some("gpt".into()),
        run_id: Some("run-1".into()),
        first_message: "fix it".into(),
        created_at: at(0),
        last_activity: at(5),
        unread: true,
        status: ChatStatus::Waiting,
    };
    {
        let s = ChatStore::open(&path).unwrap();
        s.save_chat(&record).unwrap();
        s.save_turn(
            "c1",
            &turn("p", "fix it", TurnKind::Prompt, SendState::Sent),
            at(0),
        )
        .unwrap();
        s.save_turn(
            "c1",
            &turn("m", "more", TurnKind::FollowUp, SendState::Sending),
            at(10),
        )
        .unwrap();
        // A later save updates the send state and keeps the first time and position.
        s.save_turn(
            "c1",
            &turn(
                "m",
                "more",
                TurnKind::FollowUp,
                SendState::NotSent {
                    error: "boom".into(),
                },
            ),
            at(99),
        )
        .unwrap();
        s.set_queue(
            "c1",
            &[
                QueuedCard {
                    id: "q1".into(),
                    text: "one".into(),
                },
                QueuedCard {
                    id: "q2".into(),
                    text: "two".into(),
                },
            ],
        )
        .unwrap();
    }
    let s = ChatStore::open(&path).unwrap();
    assert_eq!(s.chat("c1").unwrap(), Some(record.clone()));
    let turns = s.turns("c1").unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].turn.id, "p");
    assert_eq!(turns[1].at, at(10));
    assert_eq!(
        turns[1].turn.send,
        SendState::NotSent {
            error: "boom".into()
        }
    );
    assert_eq!(
        s.queue("c1")
            .unwrap()
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );
    s.delete_chat("c1").unwrap();
    assert!(s.chat("c1").unwrap().is_none());
    assert!(s.turns("c1").unwrap().is_empty() && s.queue("c1").unwrap().is_empty());
}

fn run_view(extra: serde_json::Value) -> RunView {
    let mut v = json!({"run_id": "run-1", "state": "succeeded", "harness": "claude"});
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(v).unwrap()
}

fn event(id: &str, secs: i64, ty: &str, data: serde_json::Value) -> serde_json::Value {
    json!({"id": id, "session_id": "s", "run_id": "run-1", "ts": at(secs), "type": ty, "data": data})
}

#[test]
fn chat_010_transcript_merges_so_view_with_local_turns_in_time_order() {
    let view = run_view(json!({
        "recent_events": [
            event("e1", 2, "assistant_message", json!({"excerpt": "first reply"})),
            event("e2", 12, "assistant_message", json!({"excerpt": "second reply"})),
        ],
        "messages": [{
            "id": "so-msg-1", "session_id": "s", "from_run": null, "to_run": "run-1",
            "kind": "message", "body": "follow up", "created_at": at(10), "read": true
        }],
    }));
    let local = vec![
        LocalTurn {
            at: at(0),
            turn: turn("prompt", "hi", TurnKind::Prompt, SendState::Sent),
        },
        LocalTurn {
            at: at(10),
            turn: turn("u-1", "follow up", TurnKind::FollowUp, SendState::Sending),
        },
        LocalTurn {
            at: at(20),
            turn: turn("u-2", "lost", TurnKind::FollowUp, SendState::Sending),
        },
    ];
    let t = Transcript::from_run_view_with_local(&view, &local);
    let shape: Vec<String> = t
        .items
        .iter()
        .map(|i| match i {
            Item::User(u) => format!("user:{}:{}:{:?}", u.id, u.text, u.send),
            Item::Assistant { text, .. } => format!("assistant:{text}"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        shape,
        [
            "user:prompt:hi:Sent",
            "assistant:first reply",
            // SO has the message: the local turn is the same turn, shown once and sent.
            "user:u-1:follow up:Sent",
            "assistant:second reply",
            // SO has no trace of this one: the restart cut the send off.
            "user:u-2:lost:NotSent { error: \"interrupted before SO acknowledged it\" }",
        ]
    );
}

#[test]
fn chat_010_from_local_turns_never_shows_sending() {
    let local = vec![LocalTurn {
        at: at(0),
        turn: turn("a", "x", TurnKind::Prompt, SendState::Sending),
    }];
    let t = Transcript::from_local_turns(&local);
    assert!(matches!(&t.items[0], Item::User(u) if u.retry_offered()));
    let _ = Duration::seconds(0);
}
