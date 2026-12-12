//! RPC-013: the SO daemon connection is managed by the runtime.
//!
//! Every test talks to a real in-process SO supervisor over a temp config dir; runs are
//! replayed by SO's scripted `fake-harness`.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::time::{Duration, Instant};

use so_core::proto::{GetRunParams, ListRunsParams, SpawnParams};
use so_core::{EventType, Isolation};
use sorcar_so::session::SupervisorBackend;
use sorcar_so::testing::{PROMPT, SoTestEnv, WAIT_TIMEOUT, finishing_script};
use sorcar_so::{SoConnection, SoError, SoEvent};
use tokio::sync::broadcast::Receiver;

fn claude_params(env: &SoTestEnv, account: &str) -> SpawnParams {
    SpawnParams {
        prompt: Some(PROMPT.into()),
        harness: Some("claude".into()),
        account: Some(account.into()),
        cwd: Some(env.repo().display().to_string()),
        isolation: Some(Isolation::None),
        prose_result: true,
        ..SpawnParams::default()
    }
}

/// Waits for the first event satisfying `want`; panics after `WAIT_TIMEOUT`.
async fn wait_event(rx: &mut Receiver<SoEvent>, mut want: impl FnMut(&SoEvent) -> bool) -> SoEvent {
    let deadline = tokio::time::Instant::now() + WAIT_TIMEOUT;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Err(_) => panic!("timed out waiting for an SO event"),
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
            Ok(Err(e)) => panic!("event channel closed: {e}"),
            Ok(Ok(ev)) if want(&ev) => return ev,
            Ok(Ok(_)) => {}
        }
    }
}

fn is_finish_of(run_id: &str) -> impl FnMut(&SoEvent) -> bool + '_ {
    move |ev| {
        matches!(ev, SoEvent::Run(e)
            if e.event_type == EventType::RunFinished && e.run_id.as_deref() == Some(run_id))
    }
}

#[tokio::test]
async fn qual_001_config_opens_scoped_and_operator_sessions() {
    let env = SoTestEnv::new();
    env.start_supervisor().await.unwrap();
    let backend = SupervisorBackend::from_config(&env.so_config_failing_spawn());

    let session = backend.open_session(env.repo()).await.unwrap();
    assert!(!session.session_id().is_empty());
    assert!(session.take_events().is_some());

    let operator = backend.operator().await.unwrap();
    let error = operator.get_run("missing-run", false).await.unwrap_err();
    assert!(error.is_not_found(), "{error}");
    env.stop_supervisor().await;
}

#[tokio::test]
async fn rpc_013_first_use_connects_and_hellos_within_5s() {
    // The daemon is already running.
    let env = SoTestEnv::new();
    env.start_supervisor().await.unwrap();
    let conn = SoConnection::new(env.so_config_failing_spawn());
    let started = Instant::now();
    conn.connect().await.unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(conn.status().await.unwrap().pid > 0);

    // Nothing listens: connect_or_spawn runs the spawn callback, which starts the daemon.
    let env = SoTestEnv::new();
    assert!(!env.supervisor_running().await);
    let conn = SoConnection::new(env.so_config());
    let started = Instant::now();
    conn.connect().await.unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(env.supervisor_running().await);
    assert!(conn.status().await.unwrap().pid > 0);
    drop(conn);
    env.stop_supervisor().await;
}

#[tokio::test]
async fn rpc_013_unreachable_error_names_socket() {
    let env = SoTestEnv::new();
    let conn = SoConnection::new(env.so_config_failing_spawn());
    let started = Instant::now();
    let err = conn.status().await.unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    let socket = env.socket().display().to_string();
    match &err {
        SoError::Unreachable { socket: s, .. } => assert_eq!(s, &socket),
        other => panic!("expected Unreachable, got {other:?}"),
    }
    assert!(err.to_string().contains(&socket), "{err}");
    // Spawning goes through the other connection and fails the same way.
    let err = conn.spawn(SpawnParams::default()).await.unwrap_err();
    assert!(err.to_string().contains(&socket), "{err}");
}

#[tokio::test]
async fn rpc_013_reconnects_after_daemon_restart_and_resumes_events() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 4, &finishing_script());
    env.start_supervisor().await.unwrap();
    // Autostart is disabled: the test restarts the daemon itself.
    let conn = SoConnection::new(env.so_config_failing_spawn());
    let mut rx = conn.subscribe_events().await.unwrap();
    conn.status().await.unwrap();

    // A run before the restart arrives on the live subscription.
    let first = conn.spawn(claude_params(&env, "claude-a")).await.unwrap();
    wait_event(&mut rx, is_finish_of(&first.run_id)).await;

    env.stop_supervisor().await;
    env.start_supervisor().await.unwrap();

    // The next call reconnects (hello again) and succeeds.
    conn.status().await.unwrap();
    wait_event(&mut rx, |e| *e == SoEvent::Reconnected).await;

    // Runs started after the restart still arrive: the subscription was re-created.
    let second = conn.spawn(claude_params(&env, "claude-a")).await.unwrap();
    assert_ne!(first.run_id, second.run_id);
    wait_event(&mut rx, is_finish_of(&second.run_id)).await;
    let runs = conn
        .list_runs(ListRunsParams::default())
        .await
        .unwrap()
        .runs;
    assert!(runs.iter().any(|r| r.id == second.run_id));
}

#[tokio::test]
async fn rpc_013_background_watcher_reconnects_without_a_call() {
    let env = SoTestEnv::new();
    env.start_supervisor().await.unwrap();
    let conn = SoConnection::new(env.so_config_failing_spawn());
    let mut rx = conn.subscribe_events().await.unwrap();

    env.stop_supervisor().await;
    env.start_supervisor().await.unwrap();

    // No call is made: the watcher notices the closed channel and reconnects by itself.
    wait_event(&mut rx, |e| *e == SoEvent::Reconnected).await;
    assert_eq!(env.connected_clients().await, Some(1));
}

#[tokio::test]
async fn rpc_013_held_connection_prevents_idle_exit() {
    let idle = Duration::from_secs(1);
    let env = SoTestEnv::new().with_idle_exit(idle);
    env.start_supervisor().await.unwrap();
    let conn = SoConnection::new(env.so_config_failing_spawn());
    conn.connect().await.unwrap();

    // Several multiples of the idle timeout with no traffic at all: SO counts open
    // connections as activity, so no keepalive is needed.
    tokio::time::sleep(idle * 5).await;
    assert!(
        env.supervisor_running().await,
        "daemon idle-exited under a held connection"
    );
    assert_eq!(env.connected_clients().await, Some(1));
    conn.status().await.unwrap();

    drop(conn);
    assert!(
        env.wait_supervisor_exit(Duration::from_secs(15)).await,
        "daemon did not idle-exit after the connection was dropped"
    );
    env.stop_supervisor().await;
}

#[tokio::test]
async fn rpc_013_spawn_and_subscribe_roundtrip() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 4, &finishing_script());
    env.start_supervisor().await.unwrap();
    let conn = SoConnection::new(env.so_config());
    let mut rx = conn.subscribe_events().await.unwrap();

    let spawned = conn.spawn(claude_params(&env, "claude-a")).await.unwrap();
    let queued = wait_event(
        &mut rx,
        |e| matches!(e, SoEvent::Run(e) if e.run_id.as_deref() == Some(spawned.run_id.as_str())),
    )
    .await;
    assert!(matches!(queued, SoEvent::Run(_)));
    wait_event(&mut rx, is_finish_of(&spawned.run_id)).await;

    let runs = conn.list_runs(ListRunsParams::default()).await.unwrap();
    let summary = runs.runs.iter().find(|r| r.id == spawned.run_id).unwrap();
    assert_eq!(summary.account.as_deref(), Some("claude-a"));

    let view = conn
        .get_run(GetRunParams {
            run: spawned.run_id.clone(),
            diff: false,
            diff_stat: false,
            verbose: false,
        })
        .await
        .unwrap();
    assert_eq!(view.run_id, spawned.run_id);
    assert!(view.state.is_terminal(), "{:?}", view.state);

    let missing = conn
        .get_run(GetRunParams {
            run: "no-such-run".into(),
            diff: false,
            diff_stat: false,
            verbose: false,
        })
        .await
        .unwrap_err();
    assert!(missing.is_not_found(), "{missing:?}");
    let accounts = conn.account_list().await.unwrap();
    assert!(accounts.accounts.iter().any(|a| a.name == "claude-a"));
}
