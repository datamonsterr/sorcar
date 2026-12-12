//! Integration tests for `sorcar-terminal-rpc` against a real `sorcar-ptyd` and `RuntimeHandle`.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;
use sorcar_rpc::{Profile, RpcError};
use sorcar_runtime::{RuntimeBuilder, RuntimeHandle};
use sorcar_terminal::client::PtydClient;
use sorcar_terminal_rpc::{TerminalModule, ptyd_endpoint};

type TestResult = Result<(), Box<dyn Error>>;

const DEADLINE: Duration = Duration::from_secs(10);

fn ensure_ptyd_exe() -> PathBuf {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| {
        let current = std::env::current_exe().expect("current_exe");
        let bin_name = format!("sorcar-ptyd{}", std::env::consts::EXE_SUFFIX);
        let target_profile = current
            .ancestors()
            .find(|p| {
                matches!(
                    p.file_name().and_then(|n| n.to_str()),
                    Some("debug" | "release")
                )
            })
            .unwrap_or_else(|| {
                current
                    .parent()
                    .and_then(Path::parent)
                    .expect("target/<profile> dir")
            });
        let candidate = target_profile.join(&bin_name);
        if candidate.is_file() {
            return candidate;
        }
        let status = Command::new(env!("CARGO"))
            .args(["build", "-p", "sorcar-ptyd"])
            .status()
            .expect("cargo build -p sorcar-ptyd");
        assert!(status.success(), "failed to build sorcar-ptyd");
        assert!(
            candidate.is_file(),
            "sorcar-ptyd binary missing at {}",
            candidate.display()
        );
        candidate
    })
    .clone()
}

struct PtydShutdownGuard {
    data_dir: PathBuf,
    daemon_pid: Option<u32>,
}

impl PtydShutdownGuard {
    fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            daemon_pid: None,
        }
    }

    async fn record_pid(&mut self) {
        if let Ok(client) = PtydClient::connect(&ptyd_endpoint(&self.data_dir)).await {
            self.daemon_pid = Some(client.daemon_pid());
        }
    }

    async fn shutdown(mut self) {
        if let Ok(client) = PtydClient::connect(&ptyd_endpoint(&self.data_dir)).await {
            self.daemon_pid = Some(client.daemon_pid());
            let _ = client.shutdown(true).await;
        }
        self.daemon_pid = None;
    }
}

impl Drop for PtydShutdownGuard {
    fn drop(&mut self) {
        if let Some(pid) = self.daemon_pid {
            let endpoint = ptyd_endpoint(&self.data_dir);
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
            while pid_alive(pid) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            if pid_alive(pid) {
                kill_pid(pid);
            }
        }
    }
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .map(|out| {
                let stat = String::from_utf8_lossy(&out.stdout);
                !stat.trim().is_empty() && !stat.trim().starts_with('Z')
            })
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    }
}

#[cfg(unix)]
fn kill_pid(pid: u32) {
    let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
}

#[cfg(windows)]
fn kill_pid(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .status();
}

fn run_git(dir: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
    let out = sorcar_git::runner::git_command()
        .args(args)
        .current_dir(dir)
        .output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git {:?} failed: {stderr}", args).into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn init_test_repo(dir: &Path) -> Result<PathBuf, Box<dyn Error>> {
    let repo = dir.join("repo");
    fs::create_dir_all(&repo)?;
    run_git(&repo, &["init", "-b", "main"])?;
    run_git(&repo, &["config", "user.name", "Sorcar Test"])?;
    run_git(&repo, &["config", "user.email", "test@sorcar.invalid"])?;
    fs::write(repo.join("README.md"), "hello\n")?;
    run_git(&repo, &["add", "README.md"])?;
    run_git(&repo, &["commit", "-m", "initial commit"])?;
    Ok(repo)
}

async fn start_runtime(home: &Path) -> Result<RuntimeHandle, RpcError> {
    let module = TerminalModule::open(home, Some(ensure_ptyd_exe()))?;
    RuntimeBuilder::new(Profile::at(home))
        .with_workspaces()?
        .module(Arc::new(module))
        .start()
        .await
}

async fn wait_read_contains(
    runtime: &RuntimeHandle,
    terminal: &str,
    needle: &str,
) -> Result<String, Box<dyn Error>> {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let res = runtime
            .call_local(
                "terminal.read",
                json!({ "terminal": terminal, "cursor": 0 }),
            )
            .await?;
        let text = res["text"].as_str().unwrap_or_default().to_string();
        if text.contains(needle) {
            return Ok(text);
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {needle:?} in terminal {terminal}; got: {text:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn terminal_create_list_send_read_resize_close_and_not_found() -> TestResult {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    fs::create_dir_all(&home)?;
    let repo = init_test_repo(temp.path())?;
    let mut ptyd_guard = PtydShutdownGuard::new(&home);

    let runtime = start_runtime(&home).await?;
    let status = runtime.call_local("status.get", json!({})).await?;
    let caps = status["capabilities"].as_array().expect("capabilities");
    assert!(caps.iter().any(|c| c == "terminal.v1"));

    let added = runtime
        .call_local("project.add", json!({ "path": repo.to_string_lossy() }))
        .await?;
    let ws_id = added["workspaces"][0]["id"]
        .as_str()
        .expect("workspace id")
        .to_string();
    runtime
        .call_local(
            "workspace.switch",
            json!({ "workspace": format!("id:{ws_id}") }),
        )
        .await?;

    let created = runtime
        .call_local(
            "terminal.create",
            json!({ "workspace": "active", "title": "main-shell" }),
        )
        .await?;
    ptyd_guard.record_pid().await;

    let handle = created["handle"].as_str().expect("handle").to_string();
    assert!(handle.starts_with("term_"), "unexpected handle: {handle}");
    assert_eq!(created["state"], "alive");
    assert_eq!(created["title"], "main-shell");

    let listed = runtime.call_local("terminal.list", json!({})).await?;
    let arr = listed.as_array().expect("list array");
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["handle"], handle);
    assert_eq!(arr[0]["state"], "alive");

    runtime
        .call_local(
            "terminal.send",
            json!({ "terminal": handle, "text": "echo RPC_MARKER_123", "enter": true }),
        )
        .await?;
    let output = wait_read_contains(&runtime, &handle, "RPC_MARKER_123").await?;
    assert!(output.contains("RPC_MARKER_123"));

    let tailed = runtime
        .call_local("terminal.read", json!({ "terminal": handle, "lines": 1 }))
        .await?;
    let tailed_text = tailed["text"].as_str().expect("text");
    assert!(tailed_text.lines().count() <= 1);

    runtime
        .call_local(
            "terminal.resize",
            json!({ "terminal": handle, "cols": 80, "rows": 24 }),
        )
        .await?;

    runtime
        .call_local("terminal.close", json!({ "terminal": handle }))
        .await?;

    let listed_after = runtime.call_local("terminal.list", json!({})).await?;
    assert_eq!(listed_after.as_array().expect("list").len(), 0);

    let err = runtime
        .call_local("terminal.read", json!({ "terminal": handle }))
        .await
        .expect_err("closed terminal should be not_found");
    assert_eq!(err.domain_code(), Some("not_found"));

    runtime.shutdown().await?;
    ptyd_guard.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_012_switching_workspaces_preserves_terminals() -> TestResult {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    fs::create_dir_all(&home)?;
    let repo = init_test_repo(temp.path())?;
    let mut ptyd_guard = PtydShutdownGuard::new(&home);

    let runtime = start_runtime(&home).await?;
    let added = runtime
        .call_local("project.add", json!({ "path": repo.to_string_lossy() }))
        .await?;
    let proj_id = added["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let ws_a_id = added["workspaces"][0]["id"]
        .as_str()
        .expect("ws_a id")
        .to_string();
    runtime
        .call_local(
            "workspace.switch",
            json!({ "workspace": format!("id:{ws_a_id}") }),
        )
        .await?;

    // Open terminal P0 in workspace A and print a scrollback marker.
    let term_a = runtime
        .call_local(
            "terminal.create",
            json!({ "workspace": "active", "command": "echo WS012_A_MARKER" }),
        )
        .await?;
    ptyd_guard.record_pid().await;
    let handle_a = term_a["handle"].as_str().expect("handle_a").to_string();
    let pid_a = term_a["pid"].as_u64().expect("pid_a");
    wait_read_contains(&runtime, &handle_a, "WS012_A_MARKER").await?;

    // Create workspace B and switch to it.
    let ws_b = runtime
        .call_local(
            "workspace.create",
            json!({ "project": proj_id, "name": "ws-b", "base": "main" }),
        )
        .await?;
    let ws_b_id = ws_b["id"].as_str().expect("ws_b id").to_string();
    let ws_b_path = ws_b["path"].as_str().expect("ws_b path").to_string();

    runtime
        .call_local(
            "workspace.switch",
            json!({ "workspace": format!("id:{ws_b_id}") }),
        )
        .await?;

    // Open a terminal in the newly active workspace B.
    let term_b = runtime
        .call_local("terminal.create", json!({ "workspace": "active" }))
        .await?;
    let handle_b = term_b["handle"].as_str().expect("handle_b").to_string();
    let pid_b = term_b["pid"].as_u64().expect("pid_b");
    let cwd_b = term_b["cwd"].as_str().expect("cwd_b");

    assert_ne!(handle_b, handle_a);
    assert_ne!(pid_b, pid_a);
    assert_eq!(Path::new(cwd_b), Path::new(&ws_b_path));

    // Switch back to workspace A and verify P0 is still alive with its scrollback.
    runtime
        .call_local(
            "workspace.switch",
            json!({ "workspace": format!("id:{ws_a_id}") }),
        )
        .await?;

    let list_a = runtime
        .call_local("terminal.list", json!({ "workspace": "active" }))
        .await?;
    let arr_a = list_a.as_array().expect("list_a");
    assert_eq!(arr_a.len(), 1);
    assert_eq!(arr_a[0]["handle"], handle_a);
    assert_eq!(arr_a[0]["pid"], pid_a);
    assert_eq!(arr_a[0]["state"], "alive");

    let read_a = runtime
        .call_local(
            "terminal.read",
            json!({ "terminal": handle_a, "cursor": 0 }),
        )
        .await?;
    let text_a = read_a["text"].as_str().expect("text_a");
    assert!(
        text_a.contains("WS012_A_MARKER"),
        "expected WS012_A_MARKER in A's scrollback, got: {text_a:?}"
    );

    runtime.shutdown().await?;
    ptyd_guard.shutdown().await;
    Ok(())
}
