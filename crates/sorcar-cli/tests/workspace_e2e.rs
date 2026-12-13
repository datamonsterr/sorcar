//! End-to-end `sorcar` CLI tests for workspace and git commands against a real runtime.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as StdCommand, Output, Stdio};
use std::time::{Duration, Instant};

use assert_cmd::Command;
use serde_json::{Value, json};
use sorcar_rpc::{Profile, RpcError, discovery};
use sorcar_runtime::{RuntimeBuilder, RuntimeHandle};

type TestResult = Result<(), Box<dyn Error>>;

fn opt<T>(val: Option<T>, msg: &str) -> Result<T, Box<dyn Error>> {
    val.ok_or_else(|| msg.into())
}

fn sorcar(home: &Path) -> Command {
    let mut cmd = assert_cmd::cargo::cargo_bin_cmd!("sorcar");
    cmd.env("SORCAR_HOME", home);
    cmd.timeout(Duration::from_secs(60));
    cmd
}

fn eventually(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while !condition() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    condition()
}

async fn start(home: &Path) -> Result<RuntimeHandle, RpcError> {
    RuntimeBuilder::new(Profile::at(home))
        .with_workspaces()?
        .start()
        .await
}

/// Runs the blocking CLI off the async runtime that serves it.
async fn run_cli(home: &Path, args: &[&str]) -> Result<Output, Box<dyn Error>> {
    let mut cmd = sorcar(home);
    cmd.args(args);
    Ok(tokio::task::spawn_blocking(move || cmd.output()).await??)
}

/// Runs the blocking CLI in `cwd` off the async runtime that serves it.
async fn run_cli_in(home: &Path, cwd: &Path, args: &[&str]) -> Result<Output, Box<dyn Error>> {
    let mut cmd = sorcar(home);
    cmd.current_dir(cwd);
    cmd.args(args);
    Ok(tokio::task::spawn_blocking(move || cmd.output()).await??)
}

fn json_line(out: &Output) -> Result<Value, Box<dyn Error>> {
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.lines().count(), 1, "one JSON document: {stdout}");
    Ok(serde_json::from_str(stdout.trim())?)
}

fn run_git(dir: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
    let out = sorcar_git::test_repo::hermetic_git()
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
    fs::write(repo.join("a.txt"), "old\n")?;
    run_git(&repo, &["add", "a.txt"])?;
    run_git(&repo, &["commit", "-m", "initial commit"])?;
    Ok(repo)
}

struct TestRuntime {
    _temp: tempfile::TempDir,
    home: PathBuf,
    handle: Option<RuntimeHandle>,
    proj_id: String,
}

impl TestRuntime {
    async fn start_with_project() -> Result<Self, Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("home");
        fs::create_dir_all(&home)?;
        let repo = init_test_repo(temp.path())?;
        let handle = start(&home).await?;
        let added = handle
            .call_local("project.add", json!({ "path": repo.to_string_lossy() }))
            .await?;
        let proj_id = opt(
            added.pointer("/project/id").and_then(Value::as_str),
            "missing project.id",
        )?
        .to_string();
        Ok(Self {
            _temp: temp,
            home,
            handle: Some(handle),
            proj_id,
        })
    }

    fn handle(&self) -> Result<&RuntimeHandle, Box<dyn Error>> {
        opt(self.handle.as_ref(), "runtime already shut down")
    }

    async fn shutdown(mut self) -> TestResult {
        if let Some(handle) = self.handle.take() {
            handle.shutdown().await?;
        }
        Ok(())
    }
}

async fn create_workspace_cli(
    home: &Path,
    project: &str,
    name: &str,
    branch: Option<&str>,
) -> Result<(String, String, String), Box<dyn Error>> {
    let mut args = vec![
        "workspace",
        "create",
        "--project",
        project,
        "--name",
        name,
        "--base",
        "main",
        "--json",
    ];
    if let Some(b) = branch {
        args.push("--branch");
        args.push(b);
    }
    let out = run_cli(home, &args).await?;
    assert_eq!(
        out.status.code(),
        Some(0),
        "workspace create failed: {:?}",
        out
    );
    let doc = json_line(&out)?;
    assert_eq!(doc["ok"], true);
    let id = opt(doc["result"]["id"].as_str(), "missing id")?.to_string();
    let ws_name = opt(doc["result"]["name"].as_str(), "missing name")?.to_string();
    let path = opt(doc["result"]["path"].as_str(), "missing path")?.to_string();
    Ok((id, ws_name, path))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_009_unknown_selector_suggests_name_and_branch() -> TestResult {
    let home = tempfile::tempdir()?;
    let handle = start(home.path()).await?;

    let out = run_cli(
        home.path(),
        &["workspace", "show", "--workspace", "foo", "--json"],
    )
    .await?;
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.is_empty());
    let doc = json_line(&out)?;
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"]["code"], "selector_not_found");
    assert_eq!(
        doc["error"]["data"]["suggestions"],
        json!(["name:foo", "branch:foo"])
    );

    let text_out = run_cli(home.path(), &["workspace", "show", "--workspace", "foo"]).await?;
    assert_eq!(text_out.status.code(), Some(1));
    assert!(text_out.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&text_out.stderr);
    assert!(
        stderr.contains("Next step:"),
        "expected 'Next step:' in stderr, got: {stderr}"
    );

    handle.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_009_path_selector_suggestion() -> TestResult {
    let home = tempfile::tempdir()?;
    let handle = start(home.path()).await?;

    #[cfg(windows)]
    let abs_path = r"C:\x\y";
    #[cfg(not(windows))]
    let abs_path = "/x/y";

    let out = run_cli(
        home.path(),
        &["workspace", "show", "--workspace", abs_path, "--json"],
    )
    .await?;
    assert_eq!(out.status.code(), Some(1));
    let doc = json_line(&out)?;
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"]["code"], "selector_not_found");
    assert_eq!(
        doc["error"]["data"]["suggestions"],
        json!([format!("path:{abs_path}")])
    );

    handle.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_009_each_selector_form_resolves() -> TestResult {
    let rt = TestRuntime::start_with_project().await?;
    let (ws_id, ws_name, ws_path) =
        create_workspace_cli(&rt.home, &rt.proj_id, "sel-ws", Some("feat/sel")).await?;

    rt.handle()?
        .call_local(
            "workspace.switch",
            json!({ "workspace": format!("id:{ws_id}") }),
        )
        .await?;

    let nested = Path::new(&ws_path).join("nested");
    fs::create_dir_all(&nested)?;

    let selectors = [
        format!("id:{ws_id}"),
        format!("path:{ws_path}"),
        format!("name:{ws_name}"),
        "branch:feat/sel".to_string(),
        "active".to_string(),
    ];

    for sel in &selectors {
        let out = run_cli(
            &rt.home,
            &["workspace", "show", "--workspace", sel, "--json"],
        )
        .await?;
        assert_eq!(
            out.status.code(),
            Some(0),
            "selector {sel} failed: {:?}",
            out
        );
        let doc = json_line(&out)?;
        assert_eq!(doc["ok"], true);
        assert_eq!(
            doc["result"]["id"].as_str(),
            Some(ws_id.as_str()),
            "selector '{sel}' resolved to wrong workspace"
        );
    }

    let current_out = run_cli_in(
        &rt.home,
        &nested,
        &["workspace", "show", "--workspace", "current", "--json"],
    )
    .await?;
    assert_eq!(current_out.status.code(), Some(0));
    let current_doc = json_line(&current_out)?;
    assert_eq!(current_doc["ok"], true);
    assert_eq!(current_doc["result"]["id"].as_str(), Some(ws_id.as_str()));

    rt.shutdown().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_010_workspace_create_prints_id_and_path() -> TestResult {
    let rt = TestRuntime::start_with_project().await?;

    let text_out = run_cli(
        &rt.home,
        &[
            "workspace",
            "create",
            "--project",
            &rt.proj_id,
            "--name",
            "task-a",
        ],
    )
    .await?;
    assert_eq!(text_out.status.code(), Some(0));
    assert!(text_out.stderr.is_empty());
    let stdout = String::from_utf8_lossy(&text_out.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim())?;
    let id_a = opt(parsed["id"].as_str(), "missing id in text output")?;
    let path_a = opt(parsed["path"].as_str(), "missing path in text output")?;
    assert!(!id_a.is_empty());
    assert!(Path::new(path_a).exists());
    assert!(stdout.contains(id_a));
    // The output is JSON: a Windows path appears with its backslashes escaped.
    assert!(stdout.contains(&serde_json::to_string(path_a)?));

    let json_out = run_cli(
        &rt.home,
        &[
            "workspace",
            "create",
            "--project",
            &rt.proj_id,
            "--name",
            "task-b",
            "--json",
        ],
    )
    .await?;
    assert_eq!(json_out.status.code(), Some(0));
    let doc = json_line(&json_out)?;
    assert_eq!(doc["ok"], true);
    let id_b = opt(doc["result"]["id"].as_str(), "missing json result.id")?;
    let path_b = opt(doc["result"]["path"].as_str(), "missing json result.path")?;
    assert!(!id_b.is_empty());
    assert!(Path::new(path_b).exists());

    rt.shutdown().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_010_workspace_list_json_shape() -> TestResult {
    let rt = TestRuntime::start_with_project().await?;
    let _ = create_workspace_cli(&rt.home, &rt.proj_id, "list-ws", None).await?;

    let out = run_cli(&rt.home, &["workspace", "list", "--json"]).await?;
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let doc = json_line(&out)?;
    assert_eq!(doc["ok"], true);
    let items = opt(doc["result"].as_array(), "result must be an array")?;
    assert!(items.len() >= 2);
    for item in items {
        let obj = opt(item.as_object(), "workspace item must be an object")?;
        for key in ["id", "name", "branch", "path", "project"] {
            assert!(obj.contains_key(key), "missing key '{key}' in {item}");
        }
    }

    rt.shutdown().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_010_workspace_rm_dirty_is_kept() -> TestResult {
    let rt = TestRuntime::start_with_project().await?;
    let (ws_id, _ws_name, ws_path) =
        create_workspace_cli(&rt.home, &rt.proj_id, "dirty-ws", None).await?;
    fs::write(Path::new(&ws_path).join("dirty.txt"), "uncommitted\n")?;

    let selector = format!("id:{ws_id}");
    let rm_out = run_cli(&rt.home, &["workspace", "rm", "--workspace", &selector]).await?;
    assert_eq!(rm_out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&rm_out.stderr);
    assert!(!stderr.trim().is_empty(), "expected explanation on stderr");
    assert!(
        stderr.contains("uncommitted") || stderr.contains("dirty.txt"),
        "stderr did not explain dirty change: {stderr}"
    );

    let list_out = run_cli(&rt.home, &["workspace", "list", "--json"]).await?;
    let list_doc = json_line(&list_out)?;
    let items = opt(list_doc["result"].as_array(), "result must be an array")?;
    assert!(
        items
            .iter()
            .any(|w| w["id"].as_str() == Some(ws_id.as_str())),
        "dirty workspace should still be listed"
    );

    let force_out = run_cli(
        &rt.home,
        &["workspace", "rm", "--workspace", &selector, "--force"],
    )
    .await?;
    assert_eq!(force_out.status.code(), Some(0));

    let after_out = run_cli(&rt.home, &["workspace", "list", "--json"]).await?;
    let after_doc = json_line(&after_out)?;
    let after_items = opt(after_doc["result"].as_array(), "result must be an array")?;
    assert!(
        !after_items
            .iter()
            .any(|w| w["id"].as_str() == Some(ws_id.as_str())),
        "removed workspace should not remain listed"
    );

    rt.shutdown().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_017_git_status_json_lists_entries() -> TestResult {
    let rt = TestRuntime::start_with_project().await?;
    let (ws_id, _ws_name, ws_path) =
        create_workspace_cli(&rt.home, &rt.proj_id, "git-st-ws", None).await?;
    rt.handle()?
        .call_local(
            "workspace.switch",
            json!({ "workspace": format!("id:{ws_id}") }),
        )
        .await?;

    fs::write(Path::new(&ws_path).join("a.txt"), "new\n")?;

    let out = run_cli(
        &rt.home,
        &["git", "status", "--workspace", "active", "--json"],
    )
    .await?;
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let doc = json_line(&out)?;
    assert_eq!(doc["ok"], true);
    let entries = opt(
        doc["result"]["entries"].as_array(),
        "missing result.entries array",
    )?;
    assert!(
        entries.iter().any(|e| {
            e["path"] == json!("a.txt")
                && e["status"] == json!("modified")
                && e["area"] == json!("unstaged")
        }),
        "expected modified unstaged entry for a.txt in {entries:?}"
    );

    rt.shutdown().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_017_git_diff_prints_unified_diff() -> TestResult {
    let rt = TestRuntime::start_with_project().await?;
    let (ws_id, _ws_name, ws_path) =
        create_workspace_cli(&rt.home, &rt.proj_id, "git-diff-ws", None).await?;
    fs::write(Path::new(&ws_path).join("a.txt"), "new\n")?;

    let selector = format!("id:{ws_id}");
    let out = run_cli(
        &rt.home,
        &["git", "diff", "--workspace", &selector, "--path", "a.txt"],
    )
    .await?;
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.lines().any(|line| line == "-old"),
        "expected '-old' line in diff stdout:\n{stdout}"
    );
    assert!(
        stdout.lines().any(|line| line == "+new"),
        "expected '+new' line in diff stdout:\n{stdout}"
    );

    rt.shutdown().await
}

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn cli_018_serve_headless_then_workspace_list() -> TestResult {
    let home = tempfile::tempdir()?;
    let profile = Profile::at(home.path());
    let child = StdCommand::new(assert_cmd::cargo::cargo_bin!("sorcar"))
        .arg("serve")
        .env("SORCAR_HOME", home.path())
        .env("SO_CONFIG_DIR", home.path().join("so"))
        .env("SO_SOCKET", home.path().join("unused-so.sock"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut guard = KillOnDrop(child);

    assert!(
        eventually(Duration::from_secs(10), || discovery::read_live(&profile)
            .is_ok()),
        "runtime never came up"
    );

    let out = sorcar(home.path())
        .args(["workspace", "list", "--json"])
        .output()?;
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let doc = json_line(&out)?;
    assert_eq!(doc["ok"], true);
    assert!(doc["result"].is_array());

    let _ = guard.0.kill();
    let _ = guard.0.wait();
    Ok(())
}
