//! CHAT-010/012/014/015/019 and ACCT-009 against a real in-process SO supervisor.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::time::Duration;

use chrono::Utc;
use serde_json::{Value, json};
use so_core::proto::ListRunsParams;
use so_core::{Harness, RunState};
use sorcar_agents::accounts::earliest_reset_for_harness;
use sorcar_agents::service::{ChangeKind, ChatChange, ChatError, SendOutcome, start_failure_view};
use sorcar_agents::status::ChatStatus;
use sorcar_agents::store::{ChatStore, StoreError};
use sorcar_agents::view::ItemView;
use sorcar_so::testing::{PROMPT, SoTestEnv, expect_stdin, init_msg, script};
use tokio::sync::broadcast;
use tokio::time::{Instant, timeout_at};

use crate::service_support::*;

#[tokio::test(flavor = "current_thread")]
async fn qual_008_busy_store_does_not_stall_send_or_reorder_queued_cards() {
    let fx = Fx::new(&[("claude-a", idle_script())]).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Working).await;

    let path = fx.db.path().join("chats.db");
    let lock_path = path.clone();
    let (locked, ready) = tokio::sync::oneshot::channel();
    let (release, unlock) = std::sync::mpsc::channel();
    let locker = std::thread::spawn(move || {
        let db = rusqlite::Connection::open(lock_path).unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        locked.send(()).unwrap();
        // Release after a bounded wait even if a synchronous send blocks the runtime.
        let released_on_tick = unlock.recv_timeout(Duration::from_secs(2)).is_ok();
        db.execute_batch("ROLLBACK").unwrap();
        released_on_tick
    });
    ready.await.unwrap();

    let mut sends = std::pin::pin!(async {
        tokio::join!(biased; fx.svc.send(&chat, "first"), fx.svc.send(&chat, "second"))
    });
    let mut ticks = tokio::time::interval(Duration::from_millis(10));
    let mut previous_tick = ticks.tick().await;
    tokio::select! {
        biased;
        result = &mut sends => panic!("send completed while SQLite was locked: {result:?}"),
        () = async {
            for _ in 0..5 {
                ticks.tick().await;
                let now = tokio::time::Instant::now();
                assert!(now - previous_tick < Duration::from_millis(50));
                previous_tick = now;
                fx.svc.view(&chat).unwrap();
            }
        } => {}
    }
    release.send(()).unwrap();
    let (first, second) = sends.await;
    assert!(locker.join().unwrap());
    assert!(matches!(first.unwrap(), SendOutcome::Queued { .. }));
    assert!(matches!(second.unwrap(), SendOutcome::Queued { .. }));
    let store = ChatStore::open(path).unwrap();
    let cards = store.queue_async(chat.clone()).await.unwrap();
    assert_eq!(
        cards.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
        ["first", "second"]
    );
}

#[tokio::test]
async fn qual_009_resync_warns_and_preserves_local_turns_on_a_store_read_error() {
    let fx = Fx::new(&[("claude-a", idle_script())]).await;
    let db = rusqlite::Connection::open(fx.db.path().join("chats.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER corrupt_turn_kind AFTER INSERT ON turns BEGIN
           UPDATE turns SET kind = 'invalid kind' WHERE chat_id = NEW.chat_id AND id = NEW.id;
         END;",
    )
    .unwrap();
    let mut changes = fx.svc.changes();
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();

    assert_eq!(user_texts(&fx.svc.view(&chat).unwrap()), [PROMPT]);
    assert!(std::iter::from_fn(|| changes.try_recv().ok()).any(|change| {
        change.chat_id == chat
            && matches!(change.kind, ChangeKind::Warning(message) if message.contains("corrupt value: invalid kind"))
    }));
    let (restarted, _) = fx.restarted();
    assert!(matches!(
        restarted.restore().await,
        Err(ChatError::Store(StoreError::Corrupt(_)))
    ));
}

#[tokio::test]
async fn chat_010_restores_turns_after_restart() {
    let env = SoTestEnv::new();
    write_resumable(&env, "claude-a", &finishing(), &any_then_turn());
    let fx = Fx::with_env(env).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Done).await;
    fx.svc.send(&chat, "second question").await.unwrap();
    let before = wait_view(&fx.svc, &chat, "second reply", |v| {
        v.status == ChatStatus::Done && assistant_texts(v).len() == 2
    })
    .await;
    let run = fx.svc.run_id(&chat).unwrap().unwrap();
    // Four turns: prompt, reply, follow-up, reply.
    assert_eq!(user_texts(&before), vec![PROMPT, "second question"]);

    // The app restarts: a new service over the same store file and the same SO.
    let (svc2, _conn2) = fx.restarted();
    let report = svc2.restore().await.unwrap();
    assert_eq!(report.restored, 1);
    assert_eq!(report.resynced, 1);
    assert!(!report.unreachable);
    let after = svc2.view(&chat).unwrap();
    assert_eq!(after.items, before.items, "same turns in the same order");
    assert_eq!(after.status, ChatStatus::Done);
    assert_eq!(after.header, before.header);
    assert_eq!(svc2.run_id(&chat).unwrap().unwrap(), run);
    assert_eq!(svc2.list(None, None).unwrap().len(), 1);

    // A new message to the restored, finished chat resumes the same SO run.
    let out = svc2.send(&chat, "third question").await.unwrap();
    assert!(matches!(out, SendOutcome::Sent { .. }), "{out:?}");
    let v = wait_view(&svc2, &chat, "third reply", |v| {
        v.status == ChatStatus::Done && assistant_texts(v).len() == 3
    })
    .await;
    assert_eq!(
        user_texts(&v).last().map(String::as_str),
        Some("third question")
    );
    assert_eq!(svc2.run_id(&chat).unwrap().unwrap(), run);
    let runs = fx
        .conn
        .list_runs(ListRunsParams::default())
        .await
        .unwrap()
        .runs;
    assert_eq!(runs.len(), 1);
    let launches = fx.launches("claude-a");
    assert_eq!(launches.len(), 3);
    assert!(launches[2].iter().any(|a| a == "--resume"));
}

#[tokio::test]
async fn chat_010_restores_unsent_message_and_queue_from_local_record() {
    let env = SoTestEnv::new();
    write_resumable(&env, "claude-a", &finishing(), &any_then_turn());
    let fx = Fx::with_env(env).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Done).await;
    // SO is down: the message never reaches SO and exists only in the local record.
    fx.env.stop_supervisor().await;
    let out = fx.svc.send(&chat, "never delivered").await.unwrap();
    assert!(matches!(out, SendOutcome::NotSent { .. }), "{out:?}");
    fx.env.start_supervisor().await.unwrap();

    let (svc2, _conn2) = fx.restarted();
    svc2.restore().await.unwrap();
    let v = svc2.view(&chat).unwrap();
    assert_eq!(user_texts(&v), vec![PROMPT, "never delivered"]);
    assert!(v.items.iter().any(|i| matches!(i,
        ItemView::User { text, retry: true, send_state, .. }
            if text == "never delivered" && send_state == "not_sent")));
}

#[tokio::test]
async fn chat_012_delete_working_chat_cancels_and_hides() {
    let fx = Fx::new(&[("claude-a", idle_script())]).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Working).await;
    let out = fx.svc.send(&chat, "queued one").await.unwrap();
    assert!(matches!(out, SendOutcome::Queued { .. }));
    let run = fx.svc.run_id(&chat).unwrap().unwrap();
    let mut changes = fx.svc.changes();

    fx.svc.delete(&chat).await.unwrap();

    // Gone from the list and the view; nothing left in the local record.
    assert!(fx.svc.list(None, None).unwrap().is_empty());
    assert!(fx.svc.view(&chat).is_err());
    let (svc2, _c) = fx.restarted();
    assert_eq!(svc2.restore().await.unwrap().restored, 0);
    // The run was cancelled in SO and the queued card was never sent.
    let v = eventually("run cancelled", || async {
        let v = fx
            .conn
            .get_run(so_core::proto::GetRunParams {
                run: run.clone(),
                diff: false,
                diff_stat: false,
                verbose: false,
            })
            .await
            .unwrap();
        (v.state == RunState::Cancelled).then_some(v)
    })
    .await;
    assert!(v.messages.is_empty(), "{:?}", v.messages);
    assert!(
        !fx.stdin_lines("claude-a")
            .iter()
            .any(|l| l.contains("queued one"))
    );
    let mut saw_deleted = false;
    while let Ok(c) = changes.try_recv() {
        saw_deleted |= c.chat_id == chat && c.kind == ChangeKind::Deleted;
    }
    assert!(saw_deleted);
}

#[tokio::test]
async fn qual_009_delete_store_failure_keeps_the_chat_available_for_retry() {
    let fx = Fx::new(&[("claude-a", idle_script())]).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    let db = rusqlite::Connection::open(fx.db.path().join("chats.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_chat_delete BEFORE DELETE ON chats BEGIN
           SELECT RAISE(ABORT, 'cannot delete chat');
         END;",
    )
    .unwrap();

    assert!(matches!(
        fx.svc.delete(&chat).await,
        Err(ChatError::Store(StoreError::Sqlite(_)))
    ));
    assert_eq!(user_texts(&fx.svc.view(&chat).unwrap()), [PROMPT]);
    assert_eq!(fx.svc.list_async(None, None).await.unwrap()[0].id, chat);
    db.execute_batch("DROP TRIGGER reject_chat_delete").unwrap();
    fx.svc.delete(&chat).await.unwrap();
    assert!(fx.svc.list_async(None, None).await.unwrap().is_empty());
}

#[tokio::test]
async fn chat_014_success_unfocused_marks_unread() {
    let fx = Fx::new(&[("claude-a", finishing())]).await;
    let mut changes = fx.svc.changes();
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    // Not focused: the run succeeds in the background.
    wait_status(&fx.svc, &chat, ChatStatus::Done).await;
    let rec = eventually("unread", || async {
        let r = fx.svc.list(None, None).unwrap().remove(0);
        r.unread.then_some(r)
    })
    .await;
    assert!(rec.unread);
    assert_eq!(fx.svc.unread_workspaces(), vec![fx.workspace()]);
    let mut finished = None;
    while let Ok(c) = changes.try_recv() {
        if let ChangeKind::Finished { status, notify } = c.kind {
            finished = Some((status, notify));
        }
    }
    assert_eq!(finished, Some((ChatStatus::Done, true)));

    // Looking at the chat clears the mark.
    fx.svc.focus(&chat).unwrap();
    assert!(!fx.svc.list(None, None).unwrap()[0].unread);
    assert!(fx.svc.unread_workspaces().is_empty());
}

#[tokio::test]
async fn chat_014_success_focused_is_not_marked_unread() {
    let fx = Fx::new(&[("claude-a", controlled_turn(turn()))]).await;
    let changes = fx.svc.changes();
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    fx.svc.focus(&chat).unwrap();

    assert_eq!(
        finish_turn(&fx, &chat, changes).await.unwrap(),
        (ChatStatus::Done, false)
    );
    assert!(!fx.svc.list(None, None).unwrap()[0].unread);
}

#[tokio::test]
async fn chat_014_failed_not_marked_done_unread() {
    let fx = Fx::new(&[("claude-a", controlled_turn([json!({"exit": 1})]))]).await;
    let changes = fx.svc.changes();
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    assert_eq!(
        finish_turn(&fx, &chat, changes).await.unwrap(),
        (ChatStatus::Failed, false)
    );
    // The state change to failed and the run-finished event (which carries the reason) are
    // separate SO events, so wait until the failed chat shows why.
    wait_view(&fx.svc, &chat, "failed with a banner", |v| {
        v.status == ChatStatus::Failed && v.banner.is_some()
    })
    .await;
    assert!(!fx.svc.list(None, None).unwrap()[0].unread);
    assert!(fx.svc.unread_workspaces().is_empty());
}

const FINISH_TURN: &str = "finish the task";

/// Waits for a live message before the harness can finish.
fn controlled_turn(ending: impl IntoIterator<Item = Value>) -> String {
    let mut steps = vec![
        expect_stdin(PROMPT),
        json!({"stdout": init_msg()}),
        expect_stdin(FINISH_TURN),
    ];
    steps.extend(ending);
    script(&steps)
}

async fn finish_turn(
    fx: &Fx,
    chat: &str,
    mut changes: broadcast::Receiver<ChatChange>,
) -> Result<(ChatStatus, bool), String> {
    let deadline = Instant::now() + LIVE_STEERING_TIMEOUT;
    fx.wait_running(chat, deadline).await?;
    let out = timeout_at(deadline, fx.svc.steer(chat, FINISH_TURN))
        .await
        .map_err(|_| format!("timed out steering chat {chat}"))?
        .map_err(|err| format!("steer chat {chat}: {err}"))?;
    if !matches!(out, SendOutcome::Sent { .. }) {
        return Err(format!("steering chat {chat} returned {out:?}"));
    }

    timeout_at(deadline, async {
        loop {
            let change = changes
                .recv()
                .await
                .map_err(|err| format!("receive changes for chat {chat}: {err}"))?;
            if change.chat_id == chat
                && let ChangeKind::Finished { status, notify } = change.kind
            {
                return Ok((status, notify));
            }
        }
    })
    .await
    .map_err(|_| format!("timed out waiting for Finished for chat {chat}"))?
}

#[tokio::test]
async fn chat_015_failover_divider_and_same_run() {
    let fx = Fx::new(&[("claude-a", quota_script()), ("claude-b", finishing())]).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    let run = fx.svc.run_id(&chat).unwrap().unwrap();
    let v = wait_view(&fx.svc, &chat, "finished after failover", |v| {
        v.status == ChatStatus::Done
    })
    .await;
    let divider = v
        .items
        .iter()
        .find_map(|i| match i {
            ItemView::Divider { text } => Some(text.clone()),
            _ => None,
        })
        .expect("a failover divider");
    assert!(
        divider.contains("claude-a") && divider.contains("claude-b"),
        "{divider}"
    );
    // The chat continues in the same run, now on the second account.
    assert_eq!(fx.svc.run_id(&chat).unwrap().unwrap(), run);
    let runs = fx
        .conn
        .list_runs(ListRunsParams::default())
        .await
        .unwrap()
        .runs;
    assert_eq!(runs.len(), 1);
    let v = eventually("header follows the failover", || async {
        let v = fx.svc.view(&chat).unwrap();
        (v.header.account.as_deref() == Some("claude-b")).then_some(v)
    })
    .await;
    assert_eq!(assistant_texts(&v), vec!["done".to_string()]);
}

#[tokio::test]
async fn chat_015_quota_without_other_account_shows_usage_limit() {
    let fx = Fx::new(&[("claude-a", quota_script())]).await;
    let chat = fx.svc.start(fx.req(PROMPT)).await.unwrap();
    wait_status(&fx.svc, &chat, ChatStatus::Failed).await;
    // The reset time is the earliest one in SO's headroom for the harness, shown once SO
    // was asked (list_harnesses).
    let v = eventually("usage limit notice with its reset", || async {
        let v = fx.svc.view(&chat).unwrap();
        let headroom = fx.conn.list_harnesses(false).await.unwrap();
        let reset = earliest_reset_for_harness(&headroom, Harness::Claude, Utc::now());
        let text = v.items.iter().find_map(|i| match i {
            ItemView::Notice { text } if text.starts_with("Usage limit reached") => {
                Some(text.clone())
            }
            _ => None,
        })?;
        (reset.is_some() == text.contains("resets in")).then_some(v)
    })
    .await;
    let banner = v.banner.expect("banner");
    assert!(
        banner.message.starts_with("Usage limit reached"),
        "{banner:?}"
    );
    assert!(banner.open_accounts);
}

#[test]
fn chat_018_history_scoped_and_searched() {
    use chrono::Duration as D;
    use sorcar_agents::history::ChatRecord;
    use sorcar_agents::store::ChatStore;
    let store = ChatStore::open_in_memory().unwrap();
    let t0 = Utc::now();
    let rec = |id: &str, ws: &str, title: &str, first: &str, mins: i64| ChatRecord {
        id: id.into(),
        workspace: ws.into(),
        title: title.into(),
        harness: Some(Harness::Claude),
        account: Some("claude-a".into()),
        model: None,
        run_id: Some(format!("run-{id}")),
        first_message: first.into(),
        created_at: t0,
        last_activity: t0 + D::minutes(mins),
        unread: false,
        status: ChatStatus::Done,
    };
    for r in [
        rec("a", "/w1", "Fix the Login redirect", "fix it", 1),
        rec("b", "/w1", "Refactor", "split auth; login flow", 3),
        rec("c", "/w2", "Login page", "pixel pushing", 2),
        rec("d", "/w1/", "Docs", "write docs", 2),
    ] {
        store.save_chat(&r).unwrap();
    }
    let ids = |v: Vec<ChatRecord>| v.into_iter().map(|r| r.id).collect::<Vec<_>>();
    // Scope W1, newest first; a trailing slash is the same workspace.
    assert_eq!(ids(store.list(Some("/w1"), None).unwrap()), ["b", "d", "a"]);
    // Search in title or first message, case-insensitive.
    assert_eq!(
        ids(store.list(Some("/w1"), Some("LOGIN")).unwrap()),
        ["b", "a"]
    );
    assert_eq!(
        ids(store.list(None, Some("login")).unwrap()),
        ["b", "c", "a"]
    );
    assert!(
        store
            .list(Some("/w2"), Some("redirect"))
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn chat_019_unavailable_shows_message_and_accounts_link() {
    // No account at all: nothing is eligible, SO answers UNAVAILABLE.
    let fx = Fx::new(&[]).await;
    let req = fx.req(PROMPT);
    let failure = fx.svc.start(req.clone()).await.unwrap_err();
    assert_eq!(
        failure.code,
        Some(so_core::proto::UNAVAILABLE),
        "{failure:?}"
    );
    assert!(!failure.message.is_empty());
    assert!(failure.open_accounts);
    // The view shows SO's own message with the accounts link; no run id exists anywhere.
    let view = start_failure_view(&req, failure.clone());
    let banner = view.banner.expect("banner");
    assert_eq!(banner.message, failure.message);
    assert!(banner.open_accounts);
    assert!(fx.svc.list(None, None).unwrap().is_empty());
    let runs = fx
        .conn
        .list_runs(ListRunsParams::default())
        .await
        .unwrap()
        .runs;
    assert!(runs.is_empty());
}

#[tokio::test]
async fn chat_019_unreachable_names_socket() {
    let env = SoTestEnv::new();
    // The daemon is not running and cannot be started.
    let conn = sorcar_so::SoConnection::new(env.so_config_failing_spawn());
    let store = sorcar_agents::store::ChatStore::open_in_memory().unwrap();
    let svc = sorcar_agents::service::ChatService::new(conn, store);
    let req = sorcar_agents::spawn::ChatStartRequest {
        workspace_path: env.repo().display().to_string(),
        harness: Some("claude".into()),
        prompt: PROMPT.into(),
        ..Default::default()
    };
    let failure = svc.start(req).await.unwrap_err();
    let socket = env.socket().display().to_string();
    assert!(failure.message.contains("unreachable"), "{failure:?}");
    assert!(failure.message.contains(&socket), "{failure:?}");
    assert_eq!(failure.code, None);
    assert!(svc.list(None, None).unwrap().is_empty());
}

#[tokio::test]
async fn acct_009_pinned_account_used_and_no_failover_on_quota() {
    let fx = Fx::new(&[("claude-a", quota_script()), ("claude-b", finishing())]).await;
    // Pinned to claude-a: its quota error fails the run, SO does not move it to claude-b.
    let mut req = fx.req(PROMPT);
    req.account = Some("claude-a".into());
    let chat = fx.svc.start(req).await.unwrap();
    let v = wait_status(&fx.svc, &chat, ChatStatus::Failed).await;
    assert_eq!(v.header.account.as_deref(), Some("claude-a"));
    assert!(
        !v.items
            .iter()
            .any(|i| matches!(i, ItemView::Divider { .. })),
        "{v:#?}"
    );
    assert!(fx.launches("claude-b").is_empty());
    assert_eq!(fx.launches("claude-a").len(), 1);

    // Pinned to claude-b: that account runs it, even though claude-a sorts first.
    let mut req = fx.req(PROMPT);
    req.account = Some("claude-b".into());
    let chat2 = fx.svc.start(req).await.unwrap();
    let v = wait_status(&fx.svc, &chat2, ChatStatus::Done).await;
    assert_eq!(v.header.account.as_deref(), Some("claude-b"));
    assert_eq!(fx.launches("claude-b").len(), 1);
}
