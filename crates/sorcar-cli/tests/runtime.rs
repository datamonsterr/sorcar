//! End-to-end tests: the `sorcar` binary against a real runtime on a temporary profile.

use std::error::Error;
use std::path::PathBuf;
use std::process::{Child, Command as StdCommand, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use assert_cmd::Command;
use serde_json::{Value, json};
use sorcar_rpc::{ErrorCode, Profile, Registry, RpcError, RpcModule, discovery};
use sorcar_runtime::{RuntimeBuilder, RuntimeHandle};
use sorcar_terminal::client::PtydClient;
use sorcar_terminal_rpc::ptyd_endpoint;

#[path = "../../sorcar-terminal/tests/support/home.rs"]
mod terminal_home;

/// Stands in for modules other crates will register (workspaces, chats).
struct FakeModule;

impl RpcModule for FakeModule {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn register(&self, registry: &mut Registry) -> Result<(), RpcError> {
        registry.register("workspace.list", |_ctx, params: Value| async move {
            Ok(json!([{ "id": "ws-1", "project": params.get("project") }]))
        })?;
        registry.register("chat.wait", |_ctx, _params| async move {
            Err::<Value, _>(RpcError::new(ErrorCode::Timeout, "chat wait timed out"))
        })
    }
}

fn sorcar(home: &std::path::Path) -> Command {
    let mut cmd = assert_cmd::cargo::cargo_bin_cmd!("sorcar");
    cmd.env("SORCAR_HOME", home);
    cmd.timeout(Duration::from_secs(60));
    cmd
}

type TestResult = Result<(), Box<dyn Error>>;

async fn start(home: &std::path::Path) -> Result<RuntimeHandle, RpcError> {
    RuntimeBuilder::new(Profile::at(home))
        .module(Arc::new(FakeModule))
        .start()
        .await
}

/// Runs the blocking CLI off the async runtime that serves it.
async fn run_cli(
    home: &std::path::Path,
    args: &[&str],
) -> Result<std::process::Output, Box<dyn Error>> {
    let mut cmd = sorcar(home);
    cmd.args(args);
    Ok(tokio::task::spawn_blocking(move || cmd.output()).await??)
}

fn json_line(out: &std::process::Output) -> Result<Value, Box<dyn Error>> {
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.lines().count(), 1, "one JSON document: {stdout}");
    Ok(serde_json::from_str(stdout.trim())?)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_006_json_output_against_a_live_runtime() -> TestResult {
    let home = tempfile::tempdir().expect("tempdir");
    let handle = start(home.path()).await?;

    let out = run_cli(home.path(), &["status", "--json"]).await?;
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let doc = json_line(&out)?;
    assert_eq!(doc["ok"], true);
    assert_eq!(
        doc["result"]["runtimeId"],
        handle.info().runtime_id.as_str()
    );
    assert_eq!(doc["result"]["version"], env!("CARGO_PKG_VERSION"));

    let out = run_cli(
        home.path(),
        &["workspace", "list", "--project", "P", "--json"],
    )
    .await?;
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        json_line(&out)?,
        json!({ "ok": true, "result": [{ "id": "ws-1", "project": "P" }] })
    );

    let out = run_cli(home.path(), &["terminal", "list", "--json"]).await?;
    assert_eq!(out.status.code(), Some(1));
    let doc = json_line(&out)?;
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"]["code"], "method_not_found");
    assert_eq!(doc["error"]["message"], "Unknown method: terminal.list");

    handle.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_008_chat_wait_timeout_exits_2() -> TestResult {
    let home = tempfile::tempdir().expect("tempdir");
    let handle = start(home.path()).await?;

    let out = run_cli(home.path(), &["chat", "wait", "--chat", "c1"]).await?;
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("chat wait timed out"));

    handle.shutdown().await?;
    let out = run_cli(home.path(), &["status"]).await?;
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("sorcar is not running"));
    Ok(())
}

struct KillOnDrop {
    child: Child,
    home: PathBuf,
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let endpoint = ptyd_endpoint(&self.home);
        let pid = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()?;
            runtime.block_on(async move {
                let client = PtydClient::connect(&endpoint).await.ok()?;
                let pid = client.daemon_pid();
                let _ = client.shutdown(true).await;
                Some(pid)
            })
        })
        .join()
        .ok()
        .flatten();
        if let Some(pid) = pid {
            let deadline = Instant::now() + Duration::from_secs(2);
            while process_alive(pid) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            if process_alive(pid) {
                kill_process(pid);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn process_alive(pid: u32) -> bool {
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

fn kill_process(pid: u32) {
    #[cfg(unix)]
    let _ = StdCommand::new("kill")
        .args(["-9", &pid.to_string()])
        .status();
    #[cfg(windows)]
    let _ = StdCommand::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .status();
}

#[test]
fn serve_runs_a_headless_runtime_that_status_reaches() -> TestResult {
    let home = tempfile::tempdir().expect("tempdir");
    let profile = Profile::at(home.path());
    let child = isolated_serve(home.path())
        .spawn()
        .expect("spawn sorcar serve");
    let _guard = KillOnDrop {
        child,
        home: home.path().to_path_buf(),
    };

    let deadline = Instant::now() + Duration::from_secs(30);
    let info = loop {
        match discovery::read_live(&profile) {
            Ok(info) => break info,
            Err(err) if Instant::now() < deadline => {
                let _ = err;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(err) => return Err(format!("runtime never came up: {err:?}").into()),
        }
    };

    let out = sorcar(home.path())
        .args(["status", "--json"])
        .output()
        .expect("status");
    assert_eq!(out.status.code(), Some(0));
    let status = json_line(&out)?;
    assert_eq!(status["result"]["runtimeId"], info.runtime_id.as_str());
    assert_eq!(status["result"]["so"]["state"], "unavailable");
    assert!(
        !home.path().join("so/state.db").exists(),
        "status started SO"
    );

    // A second runtime on the same profile is refused (single runtime per profile).
    let out = sorcar(home.path())
        .args(["serve", "--json"])
        .output()
        .expect("second serve");
    assert_eq!(out.status.code(), Some(1));
    let doc = json_line(&out)?;
    assert_eq!(doc["error"]["code"], "conflict");
    assert_eq!(doc["error"]["data"]["runtimeId"], info.runtime_id.as_str());
    Ok(())
}

#[test]
fn chat_018_cli_chat_list_reaches_the_agents_module_of_sorcar_serve() -> TestResult {
    let home = tempfile::tempdir().expect("tempdir");
    let profile = Profile::at(home.path());
    let child = isolated_serve(home.path())
        .spawn()
        .expect("spawn sorcar serve");
    let _guard = KillOnDrop {
        child,
        home: home.path().to_path_buf(),
    };

    let deadline = Instant::now() + Duration::from_secs(30);
    while discovery::read_live(&profile).is_err() {
        if Instant::now() >= deadline {
            return Err("runtime never came up".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    // `chat list` maps to `chat.list`, served by the agents module; an empty chat store
    // answers without contacting SO.
    let out = sorcar(home.path())
        .args(["chat", "list", "--json"])
        .output()
        .expect("chat list");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(json_line(&out)?["result"]["chats"], json!([]));
    Ok(())
}

fn isolated_serve(home: &std::path::Path) -> StdCommand {
    let so_dir = home.join("so");
    #[cfg(unix)]
    let missing_socket = so_dir.join("s.sock");
    #[cfg(windows)]
    let missing_socket = PathBuf::from(format!(
        r"\\.\pipe\sorcar-runtime-test-{}",
        home.file_name().expect("tempdir name").to_string_lossy()
    ));
    let mut cmd = StdCommand::new(assert_cmd::cargo::cargo_bin!("sorcar"));
    cmd.arg("serve")
        .current_dir(home)
        .envs(terminal_home::home_env(home))
        .env("SORCAR_HOME", home)
        .env("SO_CONFIG_DIR", so_dir)
        .env("SO_SOCKET", missing_socket)
        // Status probes SO, including autostart. The empty PATH directory has no SO executable.
        .env("PATH", home)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
