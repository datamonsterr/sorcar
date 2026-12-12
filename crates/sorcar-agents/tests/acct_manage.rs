//! ACCT-005, ACCT-006, ACCT-011 against a real in-process SO supervisor.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod acct_support;

use acct_support::{Fx, auto, names};
use chrono::{Duration, Utc};
use so_core::Harness;
use so_core::proto::ListRunsParams;
use sorcar_agents::accounts::AccountError;
use sorcar_so::testing::{SoTestEnv, finishing_script};

async fn two_accounts() -> Fx {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 2, &finishing_script());
    env.write_account("claude-b", "claude", 2, &finishing_script());
    Fx::over(env, &[]).await
}

async fn run_account(fx: &Fx, run: &str) -> Option<String> {
    acct_support::run_account(&fx.conn, run).await
}

#[tokio::test]
async fn acct_005_disable_stops_auto_routing() {
    let fx = two_accounts().await;
    let row = fx.svc.disable("claude-a").await.unwrap();
    assert!(row.disabled);
    let v = fx.svc.accounts().await.unwrap();
    assert!(
        v.rows
            .iter()
            .find(|r| r.name == "claude-a")
            .unwrap()
            .disabled
    );

    // The route preview and real auto spawns only ever see claude-b.
    for _ in 0..3 {
        assert_eq!(
            fx.svc.route_preview("do the task").await.unwrap().account,
            "claude-b"
        );
    }
    let run = fx.conn.spawn(auto(&fx.env)).await.unwrap().run_id;
    assert_eq!(run_account(&fx, &run).await.as_deref(), Some("claude-b"));

    // Nothing left to route to once both are disabled; enabling brings one back.
    fx.svc.disable("claude-b").await.unwrap();
    let err = fx.svc.route_preview("do the task").await.unwrap_err();
    assert!(
        matches!(&err, AccountError::So(e) if e.is_unavailable()),
        "{err:?}"
    );
    let row = fx.svc.enable("claude-a").await.unwrap();
    assert!(!row.disabled);
    assert_eq!(
        fx.svc.route_preview("do the task").await.unwrap().account,
        "claude-a"
    );
    fx.stop().await;
}

#[tokio::test]
async fn acct_005_remove_keeps_home_without_purge() {
    let fx = Fx::new(&[]).await;
    let row = fx.svc.add(Harness::Claude, None, None).await.unwrap();
    assert_eq!(row.name, "claude-1");
    let home = fx.env.home().join(".claude-1");
    assert!(home.is_dir());
    std::fs::write(home.join("keep.txt"), "mine").unwrap();

    assert!(fx.svc.remove("claude-1", "claude-1", false).await.unwrap());
    assert!(fx.svc.accounts().await.unwrap().rows.is_empty());
    assert_eq!(
        std::fs::read_to_string(home.join("keep.txt")).unwrap(),
        "mine"
    );
    fx.stop().await;
}

#[tokio::test]
async fn acct_005_remove_mismatched_name_refused() {
    let fx = Fx::new(&[]).await;
    fx.svc.add(Harness::Claude, None, None).await.unwrap();
    for typed in ["claude-2", "Claude-1", "claude-1 ", "", "claude"] {
        let err = fx.svc.remove("claude-1", typed, true).await.unwrap_err();
        assert!(
            matches!(&err, AccountError::ConfirmationMismatch { expected } if expected == "claude-1"),
            "{err:?}"
        );
    }
    assert_eq!(names(&fx.svc.accounts().await.unwrap()), ["claude-1"]);
    assert!(fx.env.home().join(".claude-1").is_dir());
    fx.stop().await;
}

#[tokio::test]
async fn acct_006_flag_two_hours_then_clear() {
    let fx = two_accounts().await;
    let before = Utc::now();
    let row = fx.svc.flag("claude-a", 2).await.unwrap();
    let cooldown = row.cooldown.expect("a cooldown label");
    assert!(cooldown.starts_with("cooldown until "), "{cooldown}");

    // The cooldown ends about two hours from now (SO's own flag list).
    let list = fx.conn.account_list().await.unwrap();
    let flags = list
        .accounts
        .iter()
        .find(|a| a.name == "claude-a")
        .and_then(|a| a.flags.clone())
        .unwrap();
    let until = flags[0].until;
    let want = before + Duration::hours(2);
    assert!(
        (until - want).num_seconds().abs() < 120,
        "{until} vs {want}"
    );
    assert!(cooldown.contains(&until.format("%Y-%m-%d %H:%M UTC").to_string()));

    // Routing skips the flagged account, in a preview and in a real spawn.
    assert_eq!(
        fx.svc.route_preview("do the task").await.unwrap().account,
        "claude-b"
    );
    let run = fx.conn.spawn(auto(&fx.env)).await.unwrap().run_id;
    assert_eq!(run_account(&fx, &run).await.as_deref(), Some("claude-b"));
    let v = fx.svc.accounts().await.unwrap();
    assert!(
        v.rows
            .iter()
            .find(|r| r.name == "claude-a")
            .unwrap()
            .cooldown
            .is_some()
    );
    assert!(
        v.rows
            .iter()
            .find(|r| r.name == "claude-b")
            .unwrap()
            .cooldown
            .is_none()
    );

    let row = fx.svc.clear_flag("claude-a").await.unwrap();
    assert_eq!(row.cooldown, None);
    let v = fx.svc.accounts().await.unwrap();
    assert!(v.rows.iter().all(|r| r.cooldown.is_none()));
    assert!(matches!(
        fx.svc.flag("claude-a", 0).await,
        Err(AccountError::InvalidDuration)
    ));
    fx.stop().await;
}

#[tokio::test]
async fn acct_011_route_preview_creates_no_run() {
    let fx = two_accounts().await;
    let runs = |fx: &Fx| {
        let conn = fx.conn.clone();
        async move {
            conn.list_runs(ListRunsParams::default())
                .await
                .unwrap()
                .runs
                .len()
        }
    };
    assert_eq!(runs(&fx).await, 0);
    let r = fx.svc.route_preview("refactor the parser").await.unwrap();
    assert_eq!(r.harness, Harness::Claude);
    assert!(r.account.starts_with("claude-"));
    assert!(!r.model.is_empty());
    assert!(!r.rationale.is_empty());
    fx.svc.route_preview("another task").await.unwrap();
    assert_eq!(runs(&fx).await, 0);
    assert_eq!(fx.conn.status().await.unwrap().active_runs, 0);
    fx.stop().await;
}
