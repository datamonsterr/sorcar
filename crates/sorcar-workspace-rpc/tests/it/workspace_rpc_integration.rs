//! Integration tests for `sorcar-workspace-rpc` against a real `sorcar-runtime`.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use sorcar_rpc::client::{CallOptions, Client};
use sorcar_rpc::profile::Profile;
use sorcar_rpc::proto::RpcError;
use sorcar_runtime::{RuntimeBuilder, RuntimeHandle};
use sorcar_workspace_rpc::WorkspaceModule;

type TestResult = Result<(), Box<dyn Error>>;

fn opt<T>(val: Option<T>, msg: &str) -> Result<T, Box<dyn Error>> {
    val.ok_or_else(|| msg.into())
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
    fs::write(repo.join("README.md"), "old line\n")?;
    run_git(&repo, &["add", "README.md"])?;
    run_git(&repo, &["commit", "-m", "initial commit"])?;
    Ok(repo)
}

struct TestHarness {
    _temp: tempfile::TempDir,
    runtime: Option<RuntimeHandle>,
    client: Client,
    repo: PathBuf,
}

impl TestHarness {
    async fn start() -> Result<Self, Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let data_dir = temp.path().join("data");
        let profile_dir = temp.path().join("profile");
        let repo = init_test_repo(temp.path())?;

        let module = Arc::new(WorkspaceModule::open(&data_dir)?);
        let runtime = RuntimeBuilder::new(Profile::at(&profile_dir))
            .module(module)
            .start()
            .await?;

        let client = Client::connect(runtime.info()).await?;
        Ok(Self {
            _temp: temp,
            runtime: Some(runtime),
            client,
            repo,
        })
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.client
            .call(method, params, CallOptions::default())
            .await
    }

    async fn add_project(&self) -> Result<Value, Box<dyn Error>> {
        let res = self
            .call(
                "project.add",
                json!({ "path": self.repo.to_string_lossy() }),
            )
            .await?;
        Ok(res)
    }

    async fn shutdown(mut self) -> Result<(), Box<dyn Error>> {
        drop(self.client);
        if let Some(rt) = self.runtime.take() {
            rt.shutdown().await?;
        }
        Ok(())
    }
}

#[tokio::test]
async fn project_add_list_and_status_capabilities() -> TestResult {
    let h = TestHarness::start().await?;

    let status = h.client.status().await?;
    let caps = opt(
        status.get("capabilities").and_then(Value::as_array),
        "missing capabilities",
    )?;
    assert!(caps.contains(&json!("workspace.v1")));
    assert!(caps.contains(&json!("git.v1")));

    let added = h.add_project().await?;
    let proj_id = opt(
        added.pointer("/project/id").and_then(Value::as_str),
        "missing project.id",
    )?;
    assert!(proj_id.starts_with("repo:"));

    let list = h.call("project.list", json!({})).await?;
    let arr = opt(list.as_array(), "project.list did not return array")?;
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0].get("id").and_then(Value::as_str), Some(proj_id));

    let status_after = h.client.status().await?;
    assert_eq!(
        status_after.pointer("/modules/workspaces/projects"),
        Some(&json!(1))
    );

    h.shutdown().await
}

#[tokio::test]
async fn workspace_lifecycle_create_list_show_switch_rename_rm() -> TestResult {
    let h = TestHarness::start().await?;
    let added = h.add_project().await?;
    let proj_id = opt(
        added.pointer("/project/id").and_then(Value::as_str),
        "missing project.id",
    )?
    .to_string();

    let created = h
        .call(
            "workspace.create",
            json!({
                "project": proj_id,
                "name": "feat-one",
                "branch": "feat/one",
                "base": "main",
            }),
        )
        .await?;

    let ws_id = opt(
        created.get("id").and_then(Value::as_str),
        "missing created workspace id",
    )?
    .to_string();
    let ws_path = opt(
        created.get("path").and_then(Value::as_str),
        "missing created workspace path",
    )?
    .to_string();
    assert_eq!(
        created.get("branch").and_then(Value::as_str),
        Some("feat/one")
    );
    assert_eq!(
        created.get("project").and_then(Value::as_str),
        Some(proj_id.as_str())
    );
    assert_eq!(created.get("isMain"), Some(&json!(false)));
    assert_eq!(created.get("active"), Some(&json!(false)));
    assert!(Path::new(&ws_path).exists());

    // list
    let listed = h
        .call("workspace.list", json!({ "project": proj_id }))
        .await?;
    let items = opt(listed.as_array(), "workspace.list must return array")?;
    assert_eq!(items.len(), 2);

    // switch
    let switched = h
        .call(
            "workspace.switch",
            json!({ "workspace": format!("id:{ws_id}") }),
        )
        .await?;
    assert_eq!(switched.get("active"), Some(&json!(true)));

    // show (defaults to active)
    let shown = h.call("workspace.show", json!({})).await?;
    assert_eq!(
        shown.get("id").and_then(Value::as_str),
        Some(ws_id.as_str())
    );
    assert_eq!(shown.get("active"), Some(&json!(true)));

    // rename
    let renamed = h
        .call(
            "workspace.rename",
            json!({ "workspace": format!("id:{ws_id}"), "name": "Renamed Task" }),
        )
        .await?;
    assert_eq!(
        renamed.get("name").and_then(Value::as_str),
        Some("Renamed Task")
    );

    // rm
    let removed = h
        .call(
            "workspace.rm",
            json!({ "workspace": format!("id:{ws_id}"), "delete-branch": true }),
        )
        .await?;
    assert_eq!(removed.get("removed"), Some(&json!(true)));
    assert_eq!(
        removed.get("id").and_then(Value::as_str),
        Some(ws_id.as_str())
    );

    let after = h.call("workspace.list", json!({})).await?;
    let after_items = opt(after.as_array(), "workspace.list must return array")?;
    assert_eq!(after_items.len(), 1);

    h.shutdown().await
}

#[tokio::test]
async fn workspace_rm_dirty_fails_with_conflict_and_force_succeeds() -> TestResult {
    let h = TestHarness::start().await?;
    let added = h.add_project().await?;
    let proj_id = opt(
        added.pointer("/project/id").and_then(Value::as_str),
        "missing project.id",
    )?;

    let created = h
        .call(
            "workspace.create",
            json!({
                "project": proj_id,
                "name": "dirty-ws",
                "base": "main",
            }),
        )
        .await?;
    let ws_id = opt(created.get("id").and_then(Value::as_str), "missing ws id")?;
    let ws_path = opt(
        created.get("path").and_then(Value::as_str),
        "missing ws path",
    )?;

    // Make workspace dirty with an untracked file.
    fs::write(Path::new(ws_path).join("dirty.txt"), "uncommitted\n")?;

    let err = match h
        .call(
            "workspace.rm",
            json!({ "workspace": format!("id:{ws_id}") }),
        )
        .await
    {
        Ok(v) => return Err(format!("expected conflict on dirty rm, got {v}").into()),
        Err(e) => e,
    };
    assert_eq!(err.domain_code(), Some("conflict"));
    assert!(
        err.message.contains("dirty.txt"),
        "expected dirty path in message, got: {}",
        err.message
    );

    // Workspace must still be listed in the store.
    let listed = h.call("workspace.list", json!({})).await?;
    let items = opt(listed.as_array(), "workspace.list must return array")?;
    assert!(
        items
            .iter()
            .any(|w| w.get("id").and_then(Value::as_str) == Some(ws_id)),
        "workspace should still be listed after failed rm"
    );

    // Force rm succeeds.
    let forced = h
        .call(
            "workspace.rm",
            json!({ "workspace": format!("id:{ws_id}"), "force": true }),
        )
        .await?;
    assert_eq!(forced.get("removed"), Some(&json!(true)));

    h.shutdown().await
}

#[tokio::test]
async fn cli_009_bare_selector_suggests_name_and_branch() -> TestResult {
    let h = TestHarness::start().await?;

    // Bare name "foo" -> ["name:foo", "branch:foo"]
    let err = match h
        .call("workspace.show", json!({ "workspace": "foo" }))
        .await
    {
        Ok(v) => return Err(format!("expected selector_not_found, got {v}").into()),
        Err(e) => e,
    };
    assert_eq!(err.domain_code(), Some("selector_not_found"));
    let data = opt(err.data.as_ref(), "missing error.data")?;
    assert_eq!(data.get("selector").and_then(Value::as_str), Some("foo"));
    assert_eq!(
        data.get("suggestions"),
        Some(&json!(["name:foo", "branch:foo"]))
    );
    assert_eq!(
        data.get("nextSteps"),
        Some(&json!([
            "Run `sorcar workspace list` to see workspaces.",
            "Try --workspace name:foo",
            "Try --workspace branch:foo",
        ]))
    );

    // A bare absolute path of the host OS -> ["path:<it>"] (`/x/y` is relative on Windows).
    let absolute = std::env::temp_dir().join("x").display().to_string();
    let err_abs = match h
        .call("workspace.show", json!({ "workspace": absolute }))
        .await
    {
        Ok(v) => return Err(format!("expected selector_not_found, got {v}").into()),
        Err(e) => e,
    };
    assert_eq!(err_abs.domain_code(), Some("selector_not_found"));
    assert_eq!(
        err_abs.data.as_ref().and_then(|d| d.get("suggestions")),
        Some(&json!([format!("path:{absolute}")]))
    );

    // Prefixed selector "name:nope" -> no suggestions
    let err_prefixed = match h
        .call("workspace.show", json!({ "workspace": "name:nope" }))
        .await
    {
        Ok(v) => return Err(format!("expected selector_not_found, got {v}").into()),
        Err(e) => e,
    };
    assert_eq!(err_prefixed.domain_code(), Some("selector_not_found"));
    assert_eq!(
        err_prefixed
            .data
            .as_ref()
            .and_then(|d| d.get("suggestions")),
        Some(&json!([]))
    );

    h.shutdown().await
}

#[tokio::test]
async fn cli_009_each_selector_form_resolves() -> TestResult {
    let h = TestHarness::start().await?;
    let added = h.add_project().await?;
    let proj_id = opt(
        added.pointer("/project/id").and_then(Value::as_str),
        "missing project.id",
    )?;

    let created = h
        .call(
            "workspace.create",
            json!({
                "project": proj_id,
                "name": "sel-ws",
                "branch": "feat/sel",
                "base": "main",
            }),
        )
        .await?;
    let ws_id = opt(created.get("id").and_then(Value::as_str), "missing ws id")?.to_string();
    let ws_name = opt(
        created.get("name").and_then(Value::as_str),
        "missing ws name",
    )?
    .to_string();
    let ws_path = opt(
        created.get("path").and_then(Value::as_str),
        "missing ws path",
    )?
    .to_string();

    // Set active
    h.call(
        "workspace.switch",
        json!({ "workspace": format!("id:{ws_id}") }),
    )
    .await?;

    // Create a subdir inside ws_path for `current` with cwd
    let sub_dir = Path::new(&ws_path).join("nested");
    fs::create_dir_all(&sub_dir)?;

    let selectors = [
        (format!("id:{ws_id}"), None),
        (format!("path:{ws_path}"), None),
        (format!("name:{ws_name}"), None),
        ("branch:feat/sel".to_string(), None),
        (
            "current".to_string(),
            Some(sub_dir.to_string_lossy().to_string()),
        ),
        ("active".to_string(), None),
    ];

    for (sel, cwd) in selectors {
        let mut params = json!({ "workspace": sel });
        if let Some(c) = cwd {
            params["cwd"] = json!(c);
        }
        let shown = h.call("workspace.show", params).await?;
        assert_eq!(
            shown.get("id").and_then(Value::as_str),
            Some(ws_id.as_str()),
            "selector '{sel}' did not resolve to {ws_id}"
        );
    }

    h.shutdown().await
}

#[tokio::test]
async fn git_status_stage_unstage_commit_discard_and_diff_round_trip() -> TestResult {
    let h = TestHarness::start().await?;
    let added = h.add_project().await?;
    let main_ws_id = opt(
        added.pointer("/workspaces/0/id").and_then(Value::as_str),
        "missing main ws id",
    )?
    .to_string();
    h.call(
        "workspace.switch",
        json!({ "workspace": format!("id:{main_ws_id}") }),
    )
    .await?;

    // Modify README.md
    fs::write(h.repo.join("README.md"), "new line\n")?;
    fs::write(h.repo.join("scratch.txt"), "temp\n")?;

    // git.status
    let st = h.call("git.status", json!({})).await?;
    let entries = opt(
        st.get("entries").and_then(Value::as_array),
        "missing entries",
    )?;
    assert!(entries.iter().any(|e| {
        e.get("path") == Some(&json!("README.md"))
            && e.get("status") == Some(&json!("modified"))
            && e.get("area") == Some(&json!("unstaged"))
    }));
    assert!(entries.iter().any(|e| {
        e.get("path") == Some(&json!("scratch.txt"))
            && e.get("status") == Some(&json!("untracked"))
            && e.get("area") == Some(&json!("untracked"))
    }));

    // git.diff (unstaged)
    let diff = h.call("git.diff", json!({ "path": "README.md" })).await?;
    let diff_text = opt(diff.get("diff").and_then(Value::as_str), "missing diff")?;
    assert!(diff_text.contains("-old line"), "diff: {diff_text}");
    assert!(diff_text.contains("+new line"), "diff: {diff_text}");

    // git.stage -> git.unstage -> git.stage
    h.call("git.stage", json!({ "paths": ["README.md"] }))
        .await?;
    let diff_staged = h
        .call("git.diff", json!({ "path": "README.md", "staged": true }))
        .await?;
    assert!(
        opt(
            diff_staged.get("diff").and_then(Value::as_str),
            "missing staged diff"
        )?
        .contains("+new line")
    );

    h.call("git.unstage", json!({ "path": "README.md" }))
        .await?;
    let st_after_unstage = h.call("git.status", json!({})).await?;
    assert!(
        opt(
            st_after_unstage.get("entries").and_then(Value::as_array),
            "missing entries"
        )?
        .iter()
        .any(|e| e.get("path") == Some(&json!("README.md"))
            && e.get("area") == Some(&json!("unstaged")))
    );

    // Stage and commit README.md
    h.call("git.stage", json!({ "paths": ["README.md"] }))
        .await?;
    let commit = h
        .call("git.commit", json!({ "message": "update readme" }))
        .await?;
    assert_eq!(
        commit.get("subject").and_then(Value::as_str),
        Some("update readme")
    );
    assert!(
        commit
            .get("sha")
            .and_then(Value::as_str)
            .is_some_and(|s| s.len() >= 7)
    );

    // Discard untracked scratch.txt
    h.call("git.discard", json!({ "path": "scratch.txt" }))
        .await?;
    assert!(!h.repo.join("scratch.txt").exists());

    // git.branch
    let branch = h.call("git.branch", json!({})).await?;
    assert_eq!(
        branch.get("branch").and_then(Value::as_str),
        Some("refs/heads/main")
    );

    h.shutdown().await
}

#[tokio::test]
async fn workspace_changed_event_received_on_create() -> TestResult {
    let h = TestHarness::start().await?;
    let added = h.add_project().await?;
    let proj_id = opt(
        added.pointer("/project/id").and_then(Value::as_str),
        "missing project.id",
    )?;

    let mut sub = h.client.subscribe("workspace.changed", None).await?;

    let created = h
        .call(
            "workspace.create",
            json!({
                "project": proj_id,
                "name": "event-ws",
                "base": "main",
            }),
        )
        .await?;
    let ws_id = opt(created.get("id").and_then(Value::as_str), "missing ws id")?;

    let notif = opt(
        tokio::time::timeout(Duration::from_secs(2), sub.recv()).await?,
        "did not receive workspace.changed event",
    )?;
    assert_eq!(notif.params.get("topic"), Some(&json!("workspace.changed")));
    assert_eq!(notif.params.pointer("/data/id"), Some(&json!(ws_id)));
    assert_eq!(
        notif.params.pointer("/data/change"),
        Some(&json!("created"))
    );

    h.shutdown().await
}
