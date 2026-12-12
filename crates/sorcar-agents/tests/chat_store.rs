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

#[test]
fn qual_008_chats_db_migrates_old_file() {
    const OLD_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS chats (
    id TEXT PRIMARY KEY,
    workspace TEXT NOT NULL,
    title TEXT NOT NULL,
    harness TEXT,
    account TEXT,
    model TEXT,
    run_id TEXT,
    first_message TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_activity INTEGER NOT NULL,
    unread INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS turns (
    chat_id TEXT NOT NULL,
    id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    at INTEGER NOT NULL,
    text TEXT NOT NULL,
    kind TEXT NOT NULL,
    send TEXT NOT NULL,
    error TEXT,
    not_answered INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (chat_id, id)
);
CREATE TABLE IF NOT EXISTS queue (
    chat_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    id TEXT NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (chat_id, id)
);";

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chats.db");

    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(OLD_SCHEMA).unwrap();
        let version: u32 = conn.pragma_query_one(None, "user_version").unwrap();
        assert_eq!(version, 0);

        let ts = at(0).timestamp_millis();
        conn.execute(
            "INSERT INTO chats (id, workspace, title, harness, account, model, run_id,
                first_message, created_at, last_activity, unread, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            rusqlite::params![
                "c-old",
                "/w",
                "Legacy",
                "codex",
                "acct",
                "gpt",
                "run-old",
                "hello",
                ts,
                ts,
                1i64,
                "waiting",
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO turns (chat_id, id, seq, at, text, kind, send, error, not_answered)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                "c-old",
                "t-1",
                1i64,
                ts,
                "hello",
                "prompt",
                "sent",
                Option::<String>::None,
                0i64,
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO queue (chat_id, seq, id, text) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params!["c-old", 0i64, "q-1", "queued item"],
        )
        .unwrap();
    }

    let store = ChatStore::open(&path).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let version: u32 = conn.pragma_query_one(None, "user_version").unwrap();
    assert_eq!(version, 1);

    let chat = store.chat("c-old").unwrap().unwrap();
    assert_eq!(chat.title, "Legacy");
    assert_eq!(chat.first_message, "hello");
    assert!(chat.unread);

    let turns = store.turns("c-old").unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].turn.text, "hello");

    let queue = store.queue("c-old").unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].text, "queued item");
}

#[tokio::test(flavor = "current_thread")]
async fn qual_008_store_work_off_async_thread() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration as StdDuration, Instant};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chats.db");
    let store = ChatStore::open(&path).unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let ticker = tokio::spawn(async move {
        let mut last = Instant::now();
        let mut max_gap = StdDuration::ZERO;
        while !stop_flag.load(Ordering::Relaxed) {
            tokio::time::sleep(StdDuration::from_millis(10)).await;
            let now = Instant::now();
            max_gap = max_gap.max(now.duration_since(last));
            last = now;
        }
        max_gap
    });

    let record = ChatRecord {
        id: "c-async".into(),
        workspace: "/w".into(),
        title: "Async".into(),
        harness: Some(so_core::Harness::Codex),
        account: None,
        model: None,
        run_id: None,
        first_message: "hi".into(),
        created_at: at(0),
        last_activity: at(0),
        unread: false,
        status: ChatStatus::Waiting,
    };
    store.save_chat_async(record.clone()).await.unwrap();

    for i in 0..200 {
        if i % 2 == 0 {
            let mut r = record.clone();
            r.last_activity = at(i);
            store.save_chat_async(r).await.unwrap();
        } else {
            let t = turn(
                &format!("t-{i}"),
                "msg",
                TurnKind::FollowUp,
                SendState::Sent,
            );
            store
                .save_turn_async("c-async".into(), t, at(i))
                .await
                .unwrap();
        }
    }

    stop.store(true, Ordering::Relaxed);
    let max_gap = ticker.await.unwrap();
    assert!(
        max_gap < StdDuration::from_millis(50),
        "async runtime stalled for {max_gap:?}"
    );
}
