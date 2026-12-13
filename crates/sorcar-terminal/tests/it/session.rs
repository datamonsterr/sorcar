//! Integration coverage for the in-process PTY session module.
#![allow(
    clippy::expect_used,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use sorcar_terminal::emulator::Emulator;
use sorcar_terminal::session::{
    ExitInfo, PtySession, SessionError, SessionState, ShellReadyBarrier, SpawnSpec,
};

use crate::support::home;

fn spec(program: &str, args: &[&str], cwd: PathBuf) -> SpawnSpec {
    let home = cwd.join("home");
    std::fs::create_dir_all(&home).expect("create test home");
    let mut env = std::env::vars().collect::<BTreeMap<_, _>>();
    env.extend(
        home::home_env(&home)
            .map(|(key, path)| (key.to_owned(), path.to_string_lossy().into_owned())),
    );
    env.remove("ENV");
    env.remove("BASH_ENV");
    SpawnSpec {
        program: program.to_owned(),
        args: args.iter().map(|value| (*value).to_owned()).collect(),
        cwd,
        env,
        cols: 88,
        rows: 26,
        startup_command: None,
        ready_timeout: Duration::from_millis(300),
    }
}

// Windows ConPTY (portable-pty opens it with PSEUDOCONSOLE_INHERIT_CURSOR) asks for the cursor
// position with ESC[6n at startup and holds the program's output until the terminal answers.
// The daemon answers through its emulator (daemon/registry.rs); these tests do the same.
fn answer_terminal_queries(session: &Arc<PtySession>, replies: mpsc::Receiver<Vec<u8>>) {
    let session = Arc::downgrade(session);
    thread::spawn(move || {
        for reply in replies {
            let Some(session) = session.upgrade() else {
                break;
            };
            if session.write(&reply).is_err() {
                break;
            }
        }
    });
}

fn output_session(
    spec: SpawnSpec,
) -> (
    Arc<PtySession>,
    Arc<Mutex<Vec<u8>>>,
    mpsc::Receiver<ExitInfo>,
) {
    let output = Arc::new(Mutex::new(Vec::new()));
    let saved_output = Arc::clone(&output);
    let (exit_tx, exit_rx) = mpsc::channel();
    let (reply_tx, reply_rx) = mpsc::channel();
    let emulator = Mutex::new(Emulator::new(
        usize::from(spec.cols),
        usize::from(spec.rows),
        0,
    ));
    let session = PtySession::spawn(
        spec,
        move |bytes| {
            if let Ok(mut output) = saved_output.lock() {
                output.extend_from_slice(bytes);
            }
            if let Ok(mut emulator) = emulator.lock() {
                emulator.feed(bytes);
                for reply in emulator.take_replies() {
                    let _ = reply_tx.send(reply);
                }
            }
        },
        move |exit| {
            let _ = exit_tx.send(exit);
        },
    )
    .expect("PTY should spawn");
    let session = Arc::new(session);
    answer_terminal_queries(&session, reply_rx);
    (session, output, exit_rx)
}

fn eventually(output: &Mutex<Vec<u8>>, needle: &str, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        let bytes = output.lock().expect("output lock").clone();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {needle:?}; got {text:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_until(what: &str, timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while !condition() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(condition(), "timed out waiting for {what}");
    true
}

fn write_line(session: &PtySession, command: &str) -> Result<usize, SessionError> {
    session.write(format!("{command}\n").as_bytes())
}

#[test]
#[cfg(unix)]
fn term_001_spawn_shell_in_workspace_and_run_command() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().to_string_lossy().into_owned();
    let (session, output, _) =
        output_session(spec("/bin/sh", &["-i"], directory.path().to_path_buf()));
    write_line(&session, "pwd").expect("write pwd");
    assert!(eventually(&output, &path, Duration::from_secs(5)).contains(&path));
    write_line(&session, "echo marker-123").expect("write marker");
    assert!(eventually(&output, "marker-123", Duration::from_secs(5)).contains("marker-123"));
    session.close(Duration::from_millis(100)).expect("close");
}

#[test]
#[cfg(unix)]
fn term_005_resize_updates_stty_dimensions() {
    let directory = tempfile::tempdir().expect("tempdir");
    let (session, output, _) =
        output_session(spec("/bin/sh", &["-i"], directory.path().to_path_buf()));
    session.resize(120, 35).expect("resize");
    write_line(&session, "stty size").expect("write stty");
    assert!(eventually(&output, "35 120", Duration::from_secs(5)).contains("35 120"));
    session.close(Duration::from_millis(100)).expect("close");
}

#[test]
#[cfg(unix)]
fn term_006_fast_utf8_exit_drains_output_and_rejects_input() {
    let directory = tempfile::tempdir().expect("tempdir");
    let (session, output, exit_rx) = output_session(spec(
        "/bin/sh",
        &["-c", "printf 'FAST_UTF8_🐳'; exit 3"],
        directory.path().to_path_buf(),
    ));
    let exit = exit_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("exit callback");
    assert_eq!(exit.code, Some(3));
    assert!(
        String::from_utf8(output.lock().expect("output lock").clone())
            .expect("valid UTF-8 output")
            .contains("FAST_UTF8_🐳")
    );
    assert_eq!(session.state(), SessionState::Exited(exit));
    assert!(matches!(
        session.write(b"ignored"),
        Err(SessionError::Exited)
    ));
}

#[test]
fn term_008_barrier_scans_split_marker_and_releases_command_once() {
    let marker = b"\x1b]777;sorcar-shell-ready\x07";
    let mut barrier = ShellReadyBarrier::new("claude".to_owned());
    let before = barrier.ingest(b"prompt ");
    assert_eq!(before.output, b"prompt ");
    assert!(before.startup_input.is_none());
    let partial = barrier.ingest(&marker[..10]);
    assert!(partial.output.is_empty());
    assert!(!partial.ready);
    let ready = barrier.ingest(&marker[10..]);
    assert!(ready.ready);
    assert_eq!(ready.startup_input, Some(b"claude\r".to_vec()));
    assert_eq!(ready.output, b"");
    assert_eq!(barrier.ingest(b"tail").output, b"tail");
    assert_eq!(barrier.timeout(), None);
}

#[test]
fn term_008_timeout_releases_once_without_control_bytes() {
    let mut barrier = ShellReadyBarrier::new("claude".to_owned());
    let prefix = barrier.ingest(b"\x1b]777;sorcar");
    assert!(prefix.output.is_empty());
    let timeout = barrier.timeout_decision();
    assert_eq!(timeout.output, b"\x1b]777;sorcar");
    assert_eq!(timeout.startup_input, Some(b"claude\r".to_vec()));
    assert_eq!(barrier.timeout(), None);
}

#[test]
#[cfg(unix)]
fn term_008_startup_command_runs_after_shell_ready_marker() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut spawn = spec(
        "/bin/bash",
        &["--noprofile", "--norc", "-i"],
        directory.path().to_path_buf(),
    );
    spawn.env.insert(
        "PS1".to_owned(),
        "\\[\\e]777;sorcar-shell-ready\\a\\]READY$ ".to_owned(),
    );
    spawn.startup_command = Some("echo TERM_008_AFTER_PROMPT".to_owned());
    spawn.ready_timeout = Duration::from_secs(3);
    let (session, output, _) = output_session(spawn);
    assert!(
        eventually(&output, "TERM_008_AFTER_PROMPT", Duration::from_secs(5))
            .contains("TERM_008_AFTER_PROMPT")
    );
    session.close(Duration::from_millis(100)).expect("close");
}

#[test]
#[cfg(unix)]
fn term_018_close_kills_background_and_foreground_session_processes() {
    let directory = tempfile::tempdir().expect("tempdir");
    let (session, _, _) = output_session(spec("/bin/sh", &["-i"], directory.path().to_path_buf()));
    write_line(&session, "sleep 600 & sleep 600").expect("start jobs");
    let pid = session.pid().expect("process id") as i32;
    let mut tree = descendants(pid);
    wait_until("shell sleep children", Duration::from_secs(5), || {
        tree = descendants(pid);
        tree.len() >= 3
    });
    let grace = Duration::from_millis(200);
    session.close(grace).expect("close");
    wait_until(
        "PTY session process exit",
        grace + Duration::from_secs(2),
        || tree.iter().all(|pid| !alive(*pid)),
    );
}

/// The session leader and every process below it, via the portable `pid`/`ppid` ps keywords.
#[cfg(unix)]
fn descendants(root: i32) -> Vec<i32> {
    let Ok(output) = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid="])
        .output()
    else {
        return Vec::new();
    };
    let rows: Vec<(i32, i32)> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
        })
        .collect();
    let mut tree = vec![root];
    let mut index = 0;
    while index < tree.len() {
        let parent = tree[index];
        tree.extend(
            rows.iter()
                .filter(|(_, ppid)| *ppid == parent)
                .map(|(pid, _)| *pid),
        );
        index += 1;
    }
    tree
}

/// Alive and not a zombie (reaped zombies are gone; unreaped ones show state Z).
#[cfg(unix)]
fn alive(pid: i32) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .map(|out| {
            let stat = String::from_utf8_lossy(&out.stdout);
            let stat = stat.trim();
            !stat.is_empty() && !stat.starts_with('Z')
        })
        .unwrap_or(false)
}

#[test]
#[cfg(windows)]
fn term_001_windows_shell_accepts_commands_in_workspace() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().to_string_lossy().into_owned();
    let (session, output, _) =
        output_session(spec("cmd.exe", &["/Q"], directory.path().to_path_buf()));
    write_line(&session, "cd").expect("write cd");
    assert!(eventually(&output, &path, Duration::from_secs(5)).contains(&path));
    write_line(&session, "echo marker-123").expect("write marker");
    assert!(eventually(&output, "marker-123", Duration::from_secs(5)).contains("marker-123"));
    session.close(Duration::from_millis(100)).expect("close");
}

#[test]
#[cfg(windows)]
fn term_005_resize_succeeds_on_windows() {
    let directory = tempfile::tempdir().expect("tempdir");
    let (session, _, _) = output_session(spec("cmd.exe", &["/Q"], directory.path().to_path_buf()));
    session.resize(120, 35).expect("resize");
    session.close(Duration::from_millis(100)).expect("close");
}

#[test]
#[cfg(windows)]
fn term_006_windows_command_exit_is_captured() {
    let directory = tempfile::tempdir().expect("tempdir");
    let (session, output, exit_rx) = output_session(spec(
        "powershell.exe",
        &[
            "-NoProfile",
            "-Command",
            "[Console]::OutputEncoding = [Text.UTF8Encoding]::new(); [Console]::Write('FAST_UTF8_🐳'); exit 3",
        ],
        directory.path().to_path_buf(),
    ));
    let exit = exit_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("exit callback");
    assert_eq!(exit.code, Some(3));
    assert!(String::from_utf8_lossy(&output.lock().expect("output lock")).contains("FAST_UTF8_🐳"));
    assert_eq!(session.state(), SessionState::Exited(exit));
}

#[test]
#[cfg(windows)]
fn term_018_close_kills_cmd_and_its_ping_process_tree() {
    let directory = tempfile::tempdir().expect("tempdir");
    let (session, _, _) = output_session(spec(
        "cmd.exe",
        &["/Q", "/C", "ping -n 600 127.0.0.1"],
        directory.path().to_path_buf(),
    ));
    let pid = session.pid().expect("process id");
    session.close(Duration::from_millis(200)).expect("close");
    wait_until("cmd process exit", Duration::from_secs(2), || {
        !windows_process_exists(pid)
    });
}

#[cfg(windows)]
fn windows_process_exists(pid: u32) -> bool {
    let Ok(output) = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
}

#[test]
fn term_008_startup_command_is_submitted_with_cr() {
    // LF is Ctrl+J, which cmd.exe under ConPTY does not take as Enter; CR submits on every OS.
    for (command, expected) in [
        ("exit 3", b"exit 3\r".to_vec()),
        ("exit 3\n", b"exit 3\r".to_vec()),
        ("exit 3\r\n", b"exit 3\r".to_vec()),
        ("echo a\necho b", b"echo a\recho b\r".to_vec()),
    ] {
        let mut barrier = ShellReadyBarrier::new(command.to_owned());
        assert_eq!(
            barrier.timeout_decision().startup_input,
            Some(expected),
            "{command:?}"
        );
    }
}
