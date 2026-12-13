//! Windows PowerShell launch and shell-integration tests.
#![cfg(windows)]
#![allow(
    clippy::expect_used,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use sorcar_terminal::emulator::Emulator;
use sorcar_terminal::launch::{LaunchContext, LaunchRequest, build_spawn_spec};
use sorcar_terminal::session::{PtySession, SHELL_READY_MARKER_PREFIX, SpawnSpec};

use crate::support::home;

struct LiveSession {
    session: Arc<PtySession>,
    raw: Arc<Mutex<Vec<u8>>>,
    emulator: Arc<Mutex<Emulator>>,
}

impl LiveSession {
    fn spawn(spec: SpawnSpec) -> Self {
        let raw = Arc::new(Mutex::new(Vec::new()));
        let emulator = Arc::new(Mutex::new(Emulator::new(
            usize::from(spec.cols),
            usize::from(spec.rows),
            200,
        )));
        let raw_cb = Arc::clone(&raw);
        let emu_cb = Arc::clone(&emulator);
        let (reply_tx, reply_rx) = mpsc::channel::<Vec<u8>>();
        let session = PtySession::spawn(
            spec,
            move |bytes| {
                if let Ok(mut guard) = raw_cb.lock() {
                    guard.extend_from_slice(bytes);
                }
                if let Ok(mut guard) = emu_cb.lock() {
                    guard.feed(bytes);
                    for reply in guard.take_replies() {
                        let _ = reply_tx.send(reply);
                    }
                }
            },
            |_| {},
        )
        .expect("PowerShell PTY should spawn");
        let session = Arc::new(session);
        // Windows ConPTY (portable-pty opens it with PSEUDOCONSOLE_INHERIT_CURSOR) asks for the cursor
        // position with ESC[6n at startup and holds the program's output until the terminal answers.
        // The daemon answers through its emulator (daemon/registry.rs); these tests do the same.
        let weak = Arc::downgrade(&session);
        thread::spawn(move || {
            for reply in reply_rx {
                let Some(session) = weak.upgrade() else { break };
                if session.write(&reply).is_err() {
                    break;
                }
            }
        });
        Self {
            session,
            raw,
            emulator,
        }
    }

    fn write_line(&self, line: &str) {
        let mut bytes = line.as_bytes().to_vec();
        bytes.extend_from_slice(b"\r\n");
        self.session.write(&bytes).expect("write to PowerShell PTY");
    }

    fn raw_bytes(&self) -> Vec<u8> {
        self.raw.lock().expect("raw output lock").clone()
    }

    fn raw_text(&self) -> String {
        String::from_utf8_lossy(&self.raw_bytes()).into_owned()
    }

    fn cwd(&self) -> Option<String> {
        self.emulator
            .lock()
            .expect("emulator lock")
            .cwd()
            .map(str::to_owned)
    }

    fn eventually(&self, needle: &str, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            let text = self.raw_text();
            if text.contains(needle) {
                return text;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {needle:?}; output was:\n{text:?}"
            );
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn wait_until<F>(&self, timeout: Duration, pred: F) -> String
    where
        F: Fn(&str) -> bool,
    {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(cwd) = self.cwd()
                && pred(&cwd)
            {
                return cwd;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for OSC 7 cwd; last cwd={:?}",
                self.cwd()
            );
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn close(self) {
        let _ = self.session.close(Duration::from_millis(200));
    }
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn powershell_context(integration_dir: &Path) -> LaunchContext {
    let mut ctx = LaunchContext::for_current_host(integration_dir.to_path_buf());
    let home = integration_dir.with_file_name("home");
    std::fs::create_dir_all(&home).expect("create test home");
    ctx.parent_env.extend(
        home::home_env(&home)
            .map(|(key, path)| (key.to_owned(), path.to_string_lossy().into_owned())),
    );
    ctx.settings_shell_path = Some("powershell.exe".to_owned());
    ctx.settings_shell_args = Some(vec!["-NoProfile".to_owned()]);
    ctx.ready_timeout = Duration::from_secs(8);
    ctx
}

fn powershell_request(handle: &str, cwd: &Path, startup_command: &str) -> LaunchRequest {
    LaunchRequest {
        handle: handle.to_owned(),
        cwd: cwd.to_path_buf(),
        cols: 120,
        rows: 30,
        program: None,
        args: None,
        env: BTreeMap::new(),
        startup_command: Some(startup_command.to_owned()),
    }
}

#[test]
fn term_008_launch_powershell_prints_ready_marker_once_and_runs_startup_command() {
    let temp = tempfile::tempdir().expect("tempdir");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&work).expect("create work");

    let ctx = powershell_context(&temp.path().join("integration"));
    let req = powershell_request("term-008-ps", &work, "Write-Output \"started-$(40+2)\"");
    let spec = build_spawn_spec(&req, &ctx).expect("build powershell spec");
    let live = LiveSession::spawn(spec);

    live.eventually("started-42", Duration::from_secs(10));
    live.write_line("Write-Output \"second-$(1+1)\"");
    let output = live.eventually("second-2", Duration::from_secs(10));
    let raw = live.raw_bytes();
    live.close();

    assert_eq!(output.matches("started-42").count(), 1);
    assert!(!contains_bytes(&raw, SHELL_READY_MARKER_PREFIX));
}

#[test]
fn term_011_launch_powershell_osc7_reports_cwd_after_cd() {
    let temp = tempfile::tempdir().expect("tempdir");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&work).expect("create work");

    let ctx = powershell_context(&temp.path().join("integration"));
    let req = powershell_request(
        "term-011-ps",
        &work,
        "New-Item -ItemType Directory sub | Out-Null; Set-Location sub",
    );
    let spec = build_spawn_spec(&req, &ctx).expect("build powershell spec");
    let live = LiveSession::spawn(spec);

    let reported = live.wait_until(Duration::from_secs(10), |cwd| {
        cwd.to_ascii_lowercase().ends_with("/sub")
    });
    live.close();

    assert!(reported.to_ascii_lowercase().ends_with("/sub"));
}

#[test]
fn term_004_launch_powershell_sorcar_cli_on_path() {
    let temp = tempfile::tempdir().expect("tempdir");
    let work = temp.path().join("work");
    let cli_dir = temp.path().join("cli-bin");
    std::fs::create_dir_all(&work).expect("create work");
    std::fs::create_dir_all(&cli_dir).expect("create cli dir");
    let stub = cli_dir.join("sorcar.cmd");
    std::fs::write(&stub, "@echo sorcar-stub\r\n").expect("write stub");

    let mut ctx = powershell_context(&temp.path().join("integration"));
    ctx.sorcar_cli_dir = Some(cli_dir);
    let req = powershell_request("term-004-ps", &work, "(Get-Command sorcar).Source");
    let spec = build_spawn_spec(&req, &ctx).expect("build powershell spec");
    let live = LiveSession::spawn(spec);

    let expected = stub.to_string_lossy().into_owned();
    let output = live.eventually(&expected, Duration::from_secs(10));
    live.close();

    assert!(output.contains(&expected));
}

#[test]
fn term_003_launch_powershell_env_in_live_shell() {
    let temp = tempfile::tempdir().expect("tempdir");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&work).expect("create work");

    let ctx = powershell_context(&temp.path().join("integration"));
    let req = powershell_request(
        "handle-win-42",
        &work,
        "Write-Output \"T=$env:TERM P=$env:TERM_PROGRAM H=$env:SORCAR_TERMINAL_HANDLE\"",
    );
    let spec = build_spawn_spec(&req, &ctx).expect("build powershell spec");
    let live = LiveSession::spawn(spec);

    let output = live.eventually(
        "T=xterm-256color P=sorcar H=handle-win-42",
        Duration::from_secs(10),
    );
    live.close();

    assert!(output.contains("T=xterm-256color P=sorcar H=handle-win-42"));
}
