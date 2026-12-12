//! Shared fixture: a real detached `sorcar-ptyd` per test, killed on drop.

#![allow(dead_code, clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use sorcar_terminal::client::{PtydClient, TerminalEvent};
use sorcar_terminal::protocol::{Endpoint, Event, SpawnRequest};
use tokio::sync::mpsc::UnboundedReceiver;

/// Upper bound for any wait in these tests.
pub const DEADLINE: Duration = Duration::from_secs(10);

#[cfg(windows)]
static NEXT: AtomicU32 = AtomicU32::new(0);

/// A daemon started for one test. Dropping it kills the daemon if the test did not shut it down.
pub struct Fixture {
    pub dir: tempfile::TempDir,
    pub endpoint: Endpoint,
    pub daemon_pid: u32,
}

impl Fixture {
    pub async fn start() -> (Self, PtydClient) {
        let dir = tempfile::tempdir().expect("tempdir");
        let endpoint = endpoint(dir.path());
        let client = PtydClient::connect_or_spawn(&endpoint, &daemon_exe(), DEADLINE)
            .await
            .expect("daemon starts");
        let fixture = Self {
            dir,
            endpoint,
            daemon_pid: client.daemon_pid(),
        };
        (fixture, client)
    }

    pub async fn connect(&self) -> PtydClient {
        PtydClient::connect(&self.endpoint).await.expect("connect")
    }

    /// The workspace directory terminals start in (canonical, so `pwd` output matches).
    pub fn workspace(&self) -> PathBuf {
        let path = self.dir.path().join("ws");
        std::fs::create_dir_all(&path).expect("workspace dir");
        dunce(path.canonicalize().expect("canonical"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let endpoint = self.endpoint.clone();
        let _ = std::thread::spawn(move || {
            if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                runtime.block_on(async move {
                    if let Ok(client) = PtydClient::connect(&endpoint).await {
                        let _ = client.shutdown(true).await;
                    }
                });
            }
        })
        .join();
        let deadline = Instant::now() + Duration::from_secs(2);
        while alive(self.daemon_pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if alive(self.daemon_pid) {
            kill(self.daemon_pid);
        }
    }
}

fn daemon_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_sorcar-ptyd"))
}

#[cfg(unix)]
fn endpoint(dir: &Path) -> Endpoint {
    Endpoint::from_path(dir.join("ptyd.sock"))
}

#[cfg(windows)]
fn endpoint(_dir: &Path) -> Endpoint {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    Endpoint::from_name(format!("sorcar-ptyd-test-{}-{n}", std::process::id()))
}

/// Strips the `\\?\` prefix Windows canonicalisation adds.
fn dunce(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

/// A spawn request for `program args` in `cwd`.
pub fn request(handle: &str, program: Option<&str>, args: &[&str], cwd: &Path) -> SpawnRequest {
    SpawnRequest {
        handle: handle.to_owned(),
        program: program.map(str::to_owned),
        args: program.map(|_| args.iter().map(|a| (*a).to_owned()).collect()),
        cwd: cwd.to_path_buf(),
        env: BTreeMap::new(),
        cols: 100,
        rows: 30,
        startup_command: None,
    }
}

/// An interactive shell request for this platform.
pub fn shell(handle: &str, cwd: &Path) -> SpawnRequest {
    if cfg!(windows) {
        request(handle, Some("cmd.exe"), &[], cwd)
    } else {
        request(handle, Some("/bin/sh"), &[], cwd)
    }
}

/// A one-shot shell command request (`sh -c` / `cmd /c`).
pub fn command(handle: &str, script: &str, cwd: &Path) -> SpawnRequest {
    if cfg!(windows) {
        request(handle, Some("cmd.exe"), &["/c", script], cwd)
    } else {
        request(handle, Some("/bin/sh"), &["-c", script], cwd)
    }
}

/// Polls `read` until the terminal's output contains `needle`.
pub async fn wait_output(client: &PtydClient, handle: &str, needle: &str) -> String {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let read = client.read(handle, None).await.expect("read");
        let text = String::from_utf8_lossy(&read.data).into_owned();
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "no {needle:?} in output: {text:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Waits for the next exit event of `handle`.
pub async fn wait_exit(events: &mut UnboundedReceiver<TerminalEvent>, handle: &str) -> Option<i32> {
    let wait = async {
        while let Some(event) = events.recv().await {
            if let (true, Event::Exit { code }) = (event.handle == handle, event.event) {
                return code;
            }
        }
        None
    };
    tokio::time::timeout(DEADLINE, wait)
        .await
        .expect("exit event")
}

/// Polls `check` until it holds.
pub async fn eventually(what: &str, mut check: impl AsyncFnMut() -> bool) {
    let deadline = Instant::now() + DEADLINE;
    while !check().await {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Whether `pid` is a live (non-zombie) process.
#[cfg(unix)]
pub fn alive(pid: u32) -> bool {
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

#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\"")))
        .unwrap_or(false)
}

#[cfg(unix)]
fn kill(pid: u32) {
    let _ = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status();
}

#[cfg(windows)]
fn kill(pid: u32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .status();
}
