//! End-to-end tests against a real detached `sorcar-ptyd`.

#![allow(
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::time::Duration;

use crate::common::{Fixture, alive, command, eventually, shell, wait_exit, wait_until_async};
use sorcar_terminal::client::{ClientError, PtydClient};
use sorcar_terminal::protocol::{ErrorCode, SpawnRequest, TerminalState};

/// A command that keeps a foreground child busy for minutes.
const LONG_SLEEP: &str = if cfg!(windows) {
    "ping -n 600 127.0.0.1"
} else {
    "sleep 600"
};

/// Prints a marker after the first client is gone, then stays alive.
const LATE_OUTPUT: &str = if cfg!(windows) {
    "ping -n 3 127.0.0.1 >nul & echo while-away-42 & ping -n 600 127.0.0.1 >nul"
} else {
    "sleep 1; echo while-away-$((40+2)); sleep 600"
};

fn daemon_error(result: Result<impl std::fmt::Debug, ClientError>) -> ErrorCode {
    match result {
        Err(ClientError::Daemon(body)) => body.code,
        other => panic!("expected a daemon error, got {other:?}"),
    }
}

#[tokio::test]
async fn term_001_daemon_spawns_shell_in_workspace() {
    let (fixture, client) = Fixture::start().await;
    let ws = fixture.workspace();
    // The user's default shell (SHELL as a login shell, or %COMSPEC%).
    let req = SpawnRequest {
        program: None,
        args: None,
        ..shell("t1", &ws)
    };
    let info = client.spawn(req).await.expect("spawn");
    assert!(info.pid.is_some_and(alive), "PTY process is alive");
    let pwd = if cfg!(windows) { "cd" } else { "pwd" };
    client.send("t1", Some(pwd), true).await.expect("pwd");
    eventually(&client, "t1", &ws.to_string_lossy()).await;
    client
        .send("t1", Some("echo marker-123"), true)
        .await
        .expect("echo");
    eventually(&client, "t1", "marker-123").await;
    client.shutdown(true).await.expect("shutdown");
}

#[tokio::test]
async fn term_009_reattach_after_client_restart_keeps_process_and_output() {
    let (fixture, first) = Fixture::start().await;
    let ws = fixture.workspace();
    let busy = first.spawn(shell("busy", &ws)).await.expect("spawn busy");
    let shell_pid = busy.pid.expect("shell pid");
    first
        .send("busy", Some(LONG_SLEEP), true)
        .await
        .expect("start sleep");
    first
        .spawn(command("late", LATE_OUTPUT, &ws))
        .await
        .expect("spawn late");

    // On unix the foreground process is the running sleep; Windows has no job control, so the
    // shell pid stands in.
    let mut foreground = shell_pid;
    if cfg!(unix) {
        wait_until_async("sleep in the foreground", async || {
            let list = first.list().await.expect("list");
            let info = list
                .iter()
                .find(|t| t.handle == "busy")
                .expect("busy listed");
            match info.foreground_pid {
                Some(pid) if pid != shell_pid => {
                    foreground = pid;
                    true
                }
                _ => false,
            }
        })
        .await;
    }

    // The UI goes away without "quit completely".
    drop(first);

    let second = fixture.connect().await;
    assert_eq!(second.daemon_pid(), fixture.daemon_pid, "same daemon");
    wait_until_async("output produced while detached", async || {
        let attached = second.attach("late", None).await.expect("attach late");
        String::from_utf8_lossy(&attached.scrollback).contains("while-away-42")
    })
    .await;
    let attached = second.attach("busy", None).await.expect("attach busy");
    assert_eq!(attached.info.state, TerminalState::Running);
    assert_eq!(attached.info.pid, Some(shell_pid));
    if cfg!(unix) {
        assert_eq!(attached.info.foreground_pid, Some(foreground));
    }
    assert!(alive(foreground), "foreground process survived the restart");

    // "Quit completely": the daemon and every PTY process are gone; a new daemon is empty.
    second.shutdown(true).await.expect("quit completely");
    let daemon_pid = fixture.daemon_pid;
    wait_until_async("daemon and PTYs exit", async || {
        !alive(daemon_pid) && !alive(foreground) && !alive(shell_pid)
    })
    .await;
    let fresh = PtydClient::connect_or_spawn(
        &fixture.endpoint,
        std::path::Path::new(env!("CARGO_BIN_EXE_sorcar-ptyd")),
        crate::common::DEADLINE,
    )
    .await
    .expect("new daemon");
    assert_ne!(fresh.daemon_pid(), daemon_pid);
    assert!(fresh.list().await.expect("list").is_empty());
    fresh.shutdown(true).await.expect("shutdown fresh");
}

#[tokio::test]
async fn term_009_plain_shutdown_refuses_while_terminals_run() {
    let (fixture, client) = Fixture::start().await;
    client
        .spawn(shell("t1", &fixture.workspace()))
        .await
        .expect("spawn");
    assert_eq!(
        daemon_error(client.shutdown(false).await),
        ErrorCode::InvalidRequest
    );
    assert_eq!(client.list().await.expect("list").len(), 1);
    client.shutdown(true).await.expect("shutdown");
}

#[tokio::test]
async fn term_018_closed_terminal_refuses_respawn() {
    let (fixture, client) = Fixture::start().await;
    let ws = fixture.workspace();
    let info = client.spawn(shell("pane", &ws)).await.expect("spawn");
    let pid = info.pid.expect("pid");
    client
        .close("pane", Duration::from_millis(200))
        .await
        .expect("close");
    wait_until_async("closed process exits", async || !alive(pid)).await;
    assert_eq!(
        daemon_error(client.spawn(shell("pane", &ws)).await),
        ErrorCode::Closed
    );
    assert!(
        client.list().await.expect("list").is_empty(),
        "no PTY created"
    );
    client.shutdown(true).await.expect("shutdown");
}

#[tokio::test]
async fn term_006_daemon_reports_exit_and_refuses_input() {
    let (fixture, mut client) = Fixture::start().await;
    let mut events = client.take_events().expect("events");
    let ws = fixture.workspace();
    let script = if cfg!(windows) {
        "ping -n 2 127.0.0.1 >nul & exit 3"
    } else {
        "sleep 0.5; exit 3"
    };
    client
        .spawn(command("t", script, &ws))
        .await
        .expect("spawn");
    client.attach("t", None).await.expect("attach");
    assert_eq!(wait_exit(&mut events, "t").await, Some(3));
    let info = client.attach("t", None).await.expect("attach").info;
    assert_eq!(info.state, TerminalState::Exited { code: Some(3) });
    assert_eq!(
        daemon_error(client.write("t", b"x").await),
        ErrorCode::Exited
    );
    client.shutdown(true).await.expect("shutdown");
}

#[tokio::test]
async fn term_020_daemon_send_writes_text_and_single_enter() {
    let (fixture, client) = Fixture::start().await;
    client
        .spawn(shell("t", &fixture.workspace()))
        .await
        .expect("spawn");
    assert_eq!(client.send("t", Some("ls"), true).await.expect("ls"), 3);
    assert_eq!(client.send("t", None, true).await.expect("enter"), 1);
    client.shutdown(true).await.expect("shutdown");
}

#[cfg(unix)]
#[tokio::test]
async fn term_019_daemon_read_returns_only_output_after_cursor() {
    let (fixture, client) = Fixture::start().await;
    let script = "stty -echo; printf a; printf b; read x; printf c; sleep 600";
    client
        .spawn(command("t", script, &fixture.workspace()))
        .await
        .expect("spawn");
    let first = eventually(&client, "t", "ab").await;
    assert!(first.contains("ab"));
    let cursor = client.read("t", None).await.expect("read").next_cursor;
    client.send("t", None, true).await.expect("enter");
    wait_until_async("c after the cursor", async || {
        client.read("t", Some(cursor)).await.expect("read").data == b"c"
    })
    .await;
    client.shutdown(true).await.expect("shutdown");
}

#[tokio::test]
async fn term_005_daemon_resize_reaches_emulator() {
    let (fixture, client) = Fixture::start().await;
    client
        .spawn(shell("t", &fixture.workspace()))
        .await
        .expect("spawn");
    client.resize("t", 120, 35).await.expect("resize");
    let snapshot = client.snapshot("t").await.expect("snapshot");
    assert_eq!((snapshot.cols, snapshot.rows), (120, 35));
    if cfg!(unix) {
        client
            .send("t", Some("stty size"), true)
            .await
            .expect("stty");
        eventually(&client, "t", "35 120").await;
    }
    client.shutdown(true).await.expect("shutdown");
}

#[tokio::test]
async fn term_008_daemon_startup_command_runs_once_after_shell_ready() {
    let (fixture, client) = Fixture::start().await;
    let ws = fixture.workspace();
    let (program, command, expected) = if cfg!(windows) {
        ("powershell.exe", "echo started-42", "started-42")
    } else {
        ("bash", "echo started-$((40+2))", "started-42")
    };
    let mut req = crate::common::request("agent", Some(program), &[], &ws);
    req.env
        .insert("HOME".to_owned(), ws.to_string_lossy().into_owned());
    req.startup_command = Some(command.to_owned());
    client.spawn(req).await.expect("spawn");
    let output = eventually(&client, "agent", expected).await;
    assert!(
        !output.contains("sorcar-shell-ready"),
        "ready marker is stripped from the stream"
    );
    if cfg!(unix) {
        // Exactly one run: the typed line echoes `$((40+2))`, only the result prints 42.
        assert_eq!(output.matches("started-42").count(), 1, "{output:?}");
    }
    client.shutdown(true).await.expect("shutdown");
}

#[cfg(unix)]
#[tokio::test]
async fn qual_041_ptyd_exits_when_its_endpoint_dir_is_removed() {
    let (fixture, client) = Fixture::start().await;
    let daemon_pid = client.daemon_pid();
    drop(client);
    std::fs::remove_dir_all(fixture.dir.path()).expect("remove endpoint directory");

    wait_until_async("ptyd shutdown", async || !alive(daemon_pid)).await;
    assert!(
        !alive(daemon_pid),
        "ptyd pid {daemon_pid} outlived its endpoint"
    );
}
