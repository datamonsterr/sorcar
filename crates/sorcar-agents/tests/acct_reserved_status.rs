//! ACCT-010, ACCT-013 against a real in-process SO supervisor.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod acct_support;

use std::time::{Duration, Instant};

use acct_support::{Fx, auto, pinned, run_account, wait_accounts};
use so_core::proto::ListRunsParams;
use sorcar_agents::accounts::{AccountService, explain_unavailable};
use sorcar_so::SoConnection;
use sorcar_so::testing::{SoTestEnv, finishing_script, idle_script};

#[tokio::test]
async fn acct_010_reserved_only_unavailable_message() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 2, &finishing_script());
    let fx = Fx::over(env, &["claude-a"]).await;

    let err = fx.conn.spawn(auto(&fx.env)).await.unwrap_err();
    assert!(err.is_unavailable(), "{err:?}");
    let view = fx.svc.accounts().await.unwrap();
    assert!(view.rows[0].reserved);
    assert_eq!(
        explain_unavailable(&err, &view),
        "only reserved accounts available"
    );
    // The same for the route preview; no run started.
    let err = fx.svc.route_preview("do the task").await.unwrap_err();
    assert!(err.user_message().len() > 1);
    let runs = fx.conn.list_runs(ListRunsParams::default()).await.unwrap();
    assert!(runs.runs.is_empty());
    fx.stop().await;
}

#[tokio::test]
async fn acct_010_unavailable_with_a_usable_account_keeps_so_text() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 2, &finishing_script());
    env.write_account("claude-b", "claude", 2, &finishing_script());
    let fx = Fx::over(env, &["claude-a"]).await;
    fx.svc.disable("claude-b").await.unwrap();
    let err = fx.conn.spawn(auto(&fx.env)).await.unwrap_err();
    assert!(err.is_unavailable());
    let view = fx.svc.accounts().await.unwrap();
    // claude-b is disabled, claude-a reserved: the enabled accounts are all reserved.
    assert_eq!(
        explain_unavailable(&err, &view),
        "only reserved accounts available"
    );
    // With no reserved account the message is SO's own.
    let mut view = view;
    for r in &mut view.rows {
        r.reserved = false;
    }
    let text = explain_unavailable(&err, &view);
    assert_ne!(text, "only reserved accounts available");
    assert!(!text.is_empty());
    fx.stop().await;
}

#[tokio::test]
async fn acct_010_pinned_reserved_runs() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 2, &finishing_script());
    let fx = Fx::over(env, &["claude-a"]).await;
    let r = fx.conn.spawn(pinned(&fx.env, "claude-a")).await.unwrap();
    let account = run_account(&fx.conn, &r.run_id).await;
    assert_eq!(account.as_deref(), Some("claude-a"));
    fx.stop().await;
}

#[tokio::test]
async fn acct_013_status_bar_connected_with_active_runs() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 2, &idle_script());
    let fx = Fx::over(env, &[]).await;

    let bar = fx.svc.status_bar().await;
    assert!(bar.daemon.connected);
    assert_eq!(bar.daemon.label, "SO connected · 0 active runs");
    assert!(bar.daemon.version.is_some());

    let run = fx
        .conn
        .spawn(pinned(&fx.env, "claude-a"))
        .await
        .unwrap()
        .run_id;
    wait_accounts(&fx.svc, |v| v.rows[0].active_runs == 1).await;
    let bar = fx.svc.status_bar().await;
    assert!(bar.daemon.connected);
    assert_eq!(bar.daemon.active_runs, 1);
    assert_eq!(bar.daemon.label, "SO connected · 1 active run");
    assert!(bar.warnings.is_empty());

    fx.conn.cancel(&run).await.unwrap();
    fx.stop().await;
}

#[tokio::test]
async fn acct_013_unreachable_within_5s() {
    let env = SoTestEnv::new();
    // Nothing listens and the daemon cannot be started.
    let svc = AccountService::new(SoConnection::new(env.so_config_failing_spawn()));
    let started = Instant::now();
    let bar = svc.status_bar().await;
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(!bar.daemon.connected);
    assert_eq!(bar.daemon.label, "SO unavailable");
    assert!(bar.warnings.is_empty() && bar.exhausted_harnesses.is_empty());
    // The accounts list reports the failure instead of an empty list.
    let err = svc.accounts().await.unwrap_err();
    assert!(
        err.to_string()
            .contains(&env.socket().display().to_string()),
        "{err}"
    );
}
