//! Integration coverage for the in-process PTY session module.
#![allow(clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use sorcar_terminal::session::{
    ExitInfo, PtySession, SessionError, SessionState, ShellReadyBarrier, SpawnSpec,
};

fn spec(program: &str, args: &[&str], cwd: PathBuf) -> SpawnSpec {
    SpawnSpec {
        program: program.to_owned(),
        args: args.iter().map(|value| (*value).to_owned()).collect(),
        cwd,
        env: std::env::vars().collect::<BTreeMap<_, _>>(),
        cols: 88,
        rows: 26,
        startup_command: None,
        ready_timeout: Duration::from_millis(300),
    }
}

fn output_session(spec: SpawnSpec) -> (PtySession, Arc<Mutex<Vec<u8>>>, mpsc::Receiver<ExitInfo>) {
    let output = Arc::new(Mutex::new(Vec::new()));
    let saved_output = Arc::clone(&output);
    let (exit_tx, exit_rx) = mpsc::channel();
    let session = PtySession::spawn(
        spec,
        move |bytes| {
            if let Ok(mut output) = saved_output.lock() {
                output.extend_from_slice(bytes);
            }
        },
        move |exit| {
            let _ = exit_tx.send(exit);
        },
    )
    .expect("PTY should spawn");
    (session, output, exit_rx)
}

fn wait_for(output: &Mutex<Vec<u8>>, needle: &str, timeout: Duration) -> String {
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
    assert!(wait_for(&output, &path, Duration::from_secs(5)).contains(&path));
    write_line(&session, "echo marker-123").expect("write marker");
    assert!(wait_for(&output, "marker-123", Duration::from_secs(5)).contains("marker-123"));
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
    assert!(wait_for(&output, "35 120", Duration::from_secs(5)).contains("35 120"));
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
    let marker = b"\x1b]777;orca-shell-ready\x07";
    let mut barrier = ShellReadyBarrier::new("claude".to_owned());
    let before = barrier.ingest(b"prompt ");
    assert_eq!(before.output, b"prompt ");
    assert!(before.startup_input.is_none());
    let partial = barrier.ingest(&marker[..10]);
    assert!(partial.output.is_empty());
    assert!(!partial.ready);
    let ready = barrier.ingest(&marker[10..]);
    assert!(ready.ready);
    assert_eq!(ready.startup_input, Some(b"claude\n".to_vec()));
    assert_eq!(ready.output, b"");
    assert_eq!(barrier.ingest(b"tail").output, b"tail");
    assert_eq!(barrier.timeout(), None);
}

#[test]
fn term_008_timeout_releases_once_without_control_bytes() {
    let mut barrier = ShellReadyBarrier::new("claude".to_owned());
    let prefix = barrier.ingest(b"\x1b]777;orca");
    assert!(prefix.output.is_empty());
    let timeout = barrier.timeout_decision();
    assert_eq!(timeout.output, b"\x1b]777;orca");
    assert_eq!(timeout.startup_input, Some(b"claude\n".to_vec()));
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
        "\\[\\e]777;orca-shell-ready\\a\\]READY$ ".to_owned(),
    );
    spawn.startup_command = Some("echo TERM_008_AFTER_PROMPT".to_owned());
    spawn.ready_timeout = Duration::from_secs(3);
    let (session, output, _) = output_session(spawn);
    assert!(
        wait_for(&output, "TERM_008_AFTER_PROMPT", Duration::from_secs(5))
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
    let deadline = Instant::now() + Duration::from_secs(5);
    while !session_has_children(pid) {
        assert!(
            Instant::now() < deadline,
            "shell did not start sleep children"
        );
        thread::sleep(Duration::from_millis(10));
    }
    session.close(Duration::from_millis(200)).expect("close");
    let deadline = Instant::now() + Duration::from_secs(2);
    while session_exists(pid) {
        assert!(
            Instant::now() < deadline,
            "PTY session processes remain after close"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn session_has_children(session_id: i32) -> bool {
    process_rows()
        .iter()
        .any(|(pid, sid)| *sid == session_id && *pid != session_id)
}

#[cfg(unix)]
fn session_exists(session_id: i32) -> bool {
    process_rows().iter().any(|(_, sid)| *sid == session_id)
}

#[cfg(unix)]
fn process_rows() -> Vec<(i32, i32)> {
    let Ok(output) = std::process::Command::new("ps")
        .args(["-eo", "pid=,sid="])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
        })
        .collect()
}

#[test]
#[cfg(windows)]
fn term_001_windows_shell_accepts_commands_in_workspace() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().to_string_lossy().into_owned();
    let (session, output, _) =
        output_session(spec("cmd.exe", &["/Q"], directory.path().to_path_buf()));
    write_line(&session, "cd").expect("write cd");
    assert!(wait_for(&output, &path, Duration::from_secs(5)).contains(&path));
    write_line(&session, "echo marker-123").expect("write marker");
    assert!(wait_for(&output, "marker-123", Duration::from_secs(5)).contains("marker-123"));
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
    let deadline = Instant::now() + Duration::from_secs(2);
    while windows_process_exists(pid) {
        assert!(Instant::now() < deadline, "cmd process remains after close");
        thread::sleep(Duration::from_millis(10));
    }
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
