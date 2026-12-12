//! End-to-end `sorcar` CLI tests for terminal commands against a real runtime and `sorcar-ptyd`.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Output};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use assert_cmd::Command;
use serde_json::{Value, json};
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
        let status = StdCommand::new(env!("CARGO"))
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

fn sorcar(home: &Path) -> Command {
    let mut cmd = assert_cmd::cargo::cargo_bin_cmd!("sorcar");
    cmd.env("SORCAR_HOME", home);
    cmd.timeout(Duration::from_secs(60));
    cmd
}

async fn run_cli(home: &Path, args: &[&str]) -> Result<Output, Box<dyn Error>> {
    run_cli_with_env(home, args, &[]).await
}

async fn run_cli_with_env(
    home: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Result<Output, Box<dyn Error>> {
    let mut cmd = sorcar(home);
    cmd.args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    Ok(tokio::task::spawn_blocking(move || cmd.output()).await??)
}

fn json_line(out: &Output) -> Result<Value, Box<dyn Error>> {
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.lines().count(), 1, "one JSON document: {stdout}");
    Ok(serde_json::from_str(stdout.trim())?)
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
    fs::write(repo.join("a.txt"), "hello\n")?;
    run_git(&repo, &["add", "a.txt"])?;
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

struct TestRuntime {
    _temp: tempfile::TempDir,
    home: PathBuf,
    repo: PathBuf,
    handle: Option<RuntimeHandle>,
    daemon_pid: Option<u32>,
}

impl TestRuntime {
    async fn start_with_project() -> Result<Self, Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("home");
        fs::create_dir_all(&home)?;
        let repo = init_test_repo(temp.path())?;
        let handle = start_runtime(&home).await?;
        let added = handle
            .call_local("project.add", json!({ "path": repo.to_string_lossy() }))
            .await?;
        let ws_id = added["workspaces"][0]["id"]
            .as_str()
            .ok_or("missing workspace id from project.add")?
            .to_string();
        handle
            .call_local(
                "workspace.switch",
                json!({ "workspace": format!("id:{ws_id}") }),
            )
            .await?;
        Ok(Self {
            _temp: temp,
            home,
            repo,
            handle: Some(handle),
            daemon_pid: None,
        })
    }

    async fn record_ptyd_pid(&mut self) {
        if let Ok(client) = PtydClient::connect(&ptyd_endpoint(&self.home)).await {
            self.daemon_pid = Some(client.daemon_pid());
        }
    }

    async fn shutdown(mut self) -> TestResult {
        if let Some(handle) = self.handle.take() {
            handle.shutdown().await?;
        }
        if let Ok(client) = PtydClient::connect(&ptyd_endpoint(&self.home)).await {
            self.daemon_pid = Some(client.daemon_pid());
            let _ = client.shutdown(true).await;
        }
        self.daemon_pid = None;
        Ok(())
    }
}

impl Drop for TestRuntime {
    fn drop(&mut self) {
        if let Some(pid) = self.daemon_pid {
            let endpoint = ptyd_endpoint(&self.home);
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
                #[cfg(unix)]
                let _ = StdCommand::new("kill")
                    .args(["-9", &pid.to_string()])
                    .status();
                #[cfg(windows)]
                let _ = StdCommand::new("taskkill")
                    .args(["/T", "/F", "/PID", &pid.to_string()])
                    .status();
            }
        }
    }
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        StdCommand::new("ps")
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
        StdCommand::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    }
}

async fn poll_cli_read(
    home: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    needle: &str,
) -> Result<String, Box<dyn Error>> {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let out = run_cli_with_env(home, args, envs).await?;
        assert_eq!(
            out.status.code(),
            Some(0),
            "terminal read failed: stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if stdout.contains(needle) {
            return Ok(stdout);
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {needle:?} in terminal read; got: {stdout:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_011_terminal_create_prints_handle_and_runs_command() -> TestResult {
    let mut rt = TestRuntime::start_with_project().await?;

    #[cfg(unix)]
    let cmd = "sh -c 'echo READY-$((1+1))'";
    #[cfg(not(unix))]
    let cmd = "echo READY-2";

    let out = run_cli(
        &rt.home,
        &[
            "terminal",
            "create",
            "--workspace",
            "active",
            "--command",
            cmd,
            "--json",
        ],
    )
    .await?;
    rt.record_ptyd_pid().await;
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let doc = json_line(&out)?;
    assert_eq!(doc["ok"], true);
    let handle = doc["result"]["handle"]
        .as_str()
        .expect("handle")
        .to_string();
    assert!(handle.starts_with("term_"), "expected term_*, got {handle}");

    let read_out = poll_cli_read(
        &rt.home,
        &["terminal", "read", "--terminal", &handle, "--json"],
        &[],
        "READY-2",
    )
    .await?;
    assert!(read_out.contains("READY-2"));

    rt.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_011_terminal_list_shows_handle_workspace_title_state() -> TestResult {
    let mut rt = TestRuntime::start_with_project().await?;

    let created = run_cli(
        &rt.home,
        &[
            "terminal",
            "create",
            "--workspace",
            "active",
            "--title",
            "build-pane",
            "--json",
        ],
    )
    .await?;
    rt.record_ptyd_pid().await;
    assert_eq!(created.status.code(), Some(0));
    let doc = json_line(&created)?;
    let handle = doc["result"]["handle"].as_str().expect("handle");
    let workspace = doc["result"]["workspace"].as_str().expect("workspace");

    let listed = run_cli(&rt.home, &["terminal", "list", "--json"]).await?;
    assert_eq!(listed.status.code(), Some(0));
    let list_doc = json_line(&listed)?;
    let items = list_doc["result"].as_array().expect("array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["handle"], handle);
    assert_eq!(items[0]["workspace"], workspace);
    assert_eq!(items[0]["title"], "build-pane");
    assert_eq!(items[0]["state"], "alive");

    rt.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_011_send_ls_then_read_contains_listing() -> TestResult {
    let mut rt = TestRuntime::start_with_project().await?;
    fs::write(rt.repo.join("marker.txt"), "marker\n")?;

    let created = run_cli(
        &rt.home,
        &["terminal", "create", "--workspace", "active", "--json"],
    )
    .await?;
    rt.record_ptyd_pid().await;
    assert_eq!(created.status.code(), Some(0));
    let handle = json_line(&created)?["result"]["handle"]
        .as_str()
        .expect("handle")
        .to_string();

    #[cfg(unix)]
    let ls_cmd = "ls";
    #[cfg(not(unix))]
    let ls_cmd = "dir /b";

    let sent = run_cli(
        &rt.home,
        &[
            "terminal",
            "send",
            "--terminal",
            &handle,
            "--text",
            ls_cmd,
            "--enter",
            "--json",
        ],
    )
    .await?;
    assert_eq!(sent.status.code(), Some(0), "{sent:?}");

    let output = poll_cli_read(
        &rt.home,
        &["terminal", "read", "--terminal", &handle, "--json"],
        &[],
        "marker.txt",
    )
    .await?;
    assert!(output.contains("marker.txt"));

    rt.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_011_read_uses_sorcar_terminal_handle_env() -> TestResult {
    let mut rt = TestRuntime::start_with_project().await?;

    let created = run_cli(
        &rt.home,
        &[
            "terminal",
            "create",
            "--workspace",
            "active",
            "--command",
            "echo ENV_HANDLE_OK",
            "--json",
        ],
    )
    .await?;
    rt.record_ptyd_pid().await;
    assert_eq!(created.status.code(), Some(0));
    let handle = json_line(&created)?["result"]["handle"]
        .as_str()
        .expect("handle")
        .to_string();

    let output = poll_cli_read(
        &rt.home,
        &["terminal", "read", "--json"],
        &[("SORCAR_TERMINAL_HANDLE", &handle)],
        "ENV_HANDLE_OK",
    )
    .await?;
    assert!(output.contains("ENV_HANDLE_OK"));

    rt.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_012_terminal_wait_for_text_succeeds() -> TestResult {
    let mut rt = TestRuntime::start_with_project().await?;

    #[cfg(unix)]
    let cmd = "sleep 1 && echo READY";
    #[cfg(not(unix))]
    let cmd = "ping -n 2 127.0.0.1 >nul && echo READY";

    let created = run_cli(
        &rt.home,
        &[
            "terminal",
            "create",
            "--workspace",
            "active",
            "--command",
            cmd,
            "--json",
        ],
    )
    .await?;
    rt.record_ptyd_pid().await;
    assert_eq!(created.status.code(), Some(0));
    let handle = json_line(&created)?["result"]["handle"]
        .as_str()
        .expect("handle")
        .to_string();

    let waited = run_cli(
        &rt.home,
        &[
            "terminal",
            "wait",
            "--terminal",
            &handle,
            "--for-text",
            "READY",
            "--timeout-ms",
            "5000",
        ],
    )
    .await?;
    assert_eq!(waited.status.code(), Some(0), "{waited:?}");

    rt.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_012_terminal_wait_for_text_times_out() -> TestResult {
    let mut rt = TestRuntime::start_with_project().await?;

    let created = run_cli(
        &rt.home,
        &["terminal", "create", "--workspace", "active", "--json"],
    )
    .await?;
    rt.record_ptyd_pid().await;
    assert_eq!(created.status.code(), Some(0));
    let handle = json_line(&created)?["result"]["handle"]
        .as_str()
        .expect("handle")
        .to_string();

    let waited = run_cli(
        &rt.home,
        &[
            "terminal",
            "wait",
            "--terminal",
            &handle,
            "--for-text",
            "NEVER_APPEARS",
            "--timeout-ms",
            "300",
            "--json",
        ],
    )
    .await?;
    assert_eq!(waited.status.code(), Some(1), "{waited:?}");
    let doc = json_line(&waited)?;
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"]["code"], "timeout");

    rt.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_012_terminal_wait_for_exit_prints_exit_code() -> TestResult {
    let mut rt = TestRuntime::start_with_project().await?;

    let created = run_cli(
        &rt.home,
        &[
            "terminal",
            "create",
            "--workspace",
            "active",
            "--command",
            "exit 3",
            "--json",
        ],
    )
    .await?;
    rt.record_ptyd_pid().await;
    assert_eq!(created.status.code(), Some(0));
    let handle = json_line(&created)?["result"]["handle"]
        .as_str()
        .expect("handle")
        .to_string();

    let waited = run_cli(
        &rt.home,
        &[
            "terminal",
            "wait",
            "--terminal",
            &handle,
            "--for-exit",
            // cmd.exe prints no ready marker, so the command is typed only after the 5 s
            // ready timeout (launch.rs DEFAULT_READY_TIMEOUT, as Orca); allow for it.
            "--timeout-ms",
            "15000",
            "--json",
        ],
    )
    .await?;
    assert_eq!(waited.status.code(), Some(0), "{waited:?}");
    let doc = json_line(&waited)?;
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["result"]["exitCode"], 3);

    rt.shutdown().await?;
    Ok(())
}
