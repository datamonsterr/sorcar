//! v1 end-to-end smoke test through the runtime (Unix only: it drives a real SO supervisor).
#![cfg(unix)]
#![allow(missing_docs, reason = "test crate")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use crate::smoke_support::{eventually, git, ptyd_executable, string};
use serde_json::{Value, json};
use sorcar_git::test_repo::hermetic_git_shell;
use sorcar_rpc::Profile;
use sorcar_runtime::{RuntimeBuilder, RuntimeHandle};
use sorcar_so::testing::{SoTestEnv, expect_stdin, first_turn, script, stdout_steps};
use sorcar_terminal::client::PtydClient;
use sorcar_terminal_rpc::{TerminalModule, ptyd_endpoint};

const SCRIPT_PROMPT: &str = "complete the smoke test task";
const CHAT_REPLY: &str = "smoke chat reply";

fn replace_done(value: &mut Value) {
    match value {
        Value::String(text) if text == "done" => *text = CHAT_REPLY.to_string(),
        Value::Array(items) => items.iter_mut().for_each(replace_done),
        Value::Object(fields) => fields.values_mut().for_each(replace_done),
        _ => {}
    }
}

fn chat_script() -> String {
    let mut turn = first_turn();
    turn.iter_mut().for_each(replace_done);
    let mut steps = vec![expect_stdin(SCRIPT_PROMPT)];
    steps.extend(stdout_steps(&turn));
    script(&steps)
}

fn orchestration_script() -> String {
    let mut turn = first_turn();
    let mut steps = vec![
        json!({"stdout": turn.remove(0)}),
        json!({
            "shell": hermetic_git_shell("printf 'orchestration-smoke\\n' > smoke-worker.txt && git add smoke-worker.txt && git commit -q -m worker")
        }),
    ];
    steps.extend(stdout_steps(&turn));
    script(&steps)
}

async fn call(handle: &RuntimeHandle, step: &str, method: &str, params: Value) -> Value {
    handle
        .call_local(method, params)
        .await
        .unwrap_or_else(|e| panic!("step {step} ({method}) failed: {e}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn smoke_v1_end_to_end() {
    if std::env::var_os("SORCAR_SMOKE_CHILD").is_some() {
        let repo = PathBuf::from(std::env::var_os("SORCAR_SMOKE_REPO").expect("child repo"));
        let profile =
            PathBuf::from(std::env::var_os("SORCAR_SMOKE_PROFILE").expect("child profile"));
        run_smoke(&repo, &profile).await;
        return;
    }

    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 4, &chat_script());
    env.write_account("claude-orch", "claude", 4, &orchestration_script());
    env.start_supervisor()
        .await
        .expect("step fake SO supervisor start");

    let temp = tempfile::tempdir().expect("step temp dir");
    let profile_dir = temp.path().join("profile");
    fs::create_dir_all(&profile_dir).expect("step profile dir");
    let repo = env.repo();
    let output = Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", "smoke_v1_end_to_end", "--nocapture"])
        .env("SORCAR_SMOKE_CHILD", "1")
        .env("SORCAR_SMOKE_REPO", repo)
        .env("SORCAR_SMOKE_PROFILE", &profile_dir)
        .env("SO_SOCKET", env.socket())
        .env("SO_CONFIG_DIR", &env.paths().config_dir)
        .envs(crate::terminal_home::home_env(env.home()))
        .env("SHELL", "/bin/sh")
        .env_remove("ENV")
        .env_remove("BASH_ENV")
        .output()
        .expect("step launch isolated runtime process");
    assert!(
        output.status.success(),
        "step child end-to-end runtime failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    env.stop_supervisor().await;
}

#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
async fn run_smoke(repo: &Path, profile_dir: &Path) {
    let terminal =
        TerminalModule::open(profile_dir, Some(ptyd_executable())).expect("step terminal module");
    let handle = RuntimeBuilder::new(Profile::at(profile_dir))
        .with_workspaces()
        .expect("step workspace module")
        .module(Arc::new(terminal))
        .with_agents()
        .start()
        .await
        .expect("step runtime start");

    let added = call(&handle, "project add", "project.add", json!({"path": repo})).await;
    let project_id = string(&added["project"], "id", "project add").to_string();
    let workspace = call(
        &handle,
        "workspace create",
        "workspace.create",
        json!({"project": project_id, "name": "smoke"}),
    )
    .await;
    let workspace_path = string(&workspace, "path", "workspace create").to_string();
    let workspace_id = string(&workspace, "id", "workspace create").to_string();
    let workspace_selector = format!("id:{workspace_id}");

    let term = call(
        &handle,
        "terminal create",
        "terminal.create",
        json!({
            "workspace": format!("id:{workspace_id}"), "command": "echo smoke-ok", "title": "smoke"
        }),
    )
    .await;
    let terminal_id = string(&term, "handle", "terminal create").to_string();
    eventually("terminal output", || async {
        match handle
            .call_local("terminal.read", json!({"terminal": terminal_id}))
            .await
        {
            Ok(output)
                if output["text"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("smoke-ok") =>
            {
                Some(output)
            }
            _ => None,
        }
    })
    .await;

    fs::write(
        std::path::Path::new(&workspace_path).join("smoke.txt"),
        "smoke file\n",
    )
    .expect("step edit file");
    call(
        &handle,
        "git stage",
        "git.stage",
        json!({"workspace": workspace_selector, "path": "smoke.txt"}),
    )
    .await;
    call(
        &handle,
        "git commit",
        "git.commit",
        json!({"workspace": workspace_selector, "message": "smoke commit"}),
    )
    .await;
    let log = git(
        std::path::Path::new(&workspace_path),
        &["log", "-1", "--format=%s"],
        "git log assertion",
    );
    assert_eq!(log, "smoke commit", "step git log assertion");

    let chat = call(&handle, "chat start", "chat.start", json!({
        "workspace": workspace_path, "harness": "claude", "account": "claude-a", "prompt": SCRIPT_PROMPT
    })).await;
    let chat_id = string(&chat, "chatId", "chat start").to_string();
    let waited = call(
        &handle,
        "chat wait",
        "chat.wait",
        json!({"chat": chat_id, "timeoutMs": 60_000}),
    )
    .await;
    assert!(
        waited.to_string().contains(CHAT_REPLY),
        "step chat reply assertion: {waited}"
    );

    let run = call(
        &handle,
        "orchestration run create",
        "orchestration.run-create",
        json!({"objective": "smoke orchestration", "cwd": workspace_path}),
    )
    .await;
    let run_id = string(&run, "id", "orchestration run create").to_string();
    let task = call(
        &handle,
        "orchestration task create",
        "orchestration.task-create",
        json!({"run": run_id, "title": "smoke task", "spec": SCRIPT_PROMPT}),
    )
    .await;
    let task_id = string(&task, "id", "orchestration task create").to_string();
    let worker = call(&handle, "orchestration worker start", "orchestration.worker-start", json!({
        "run": run_id, "task": task_id, "harness": "claude", "account": "claude-orch", "review": true, "worktree": "new"
    })).await;
    let dispatch_id = string(&worker, "dispatchId", "orchestration worker start").to_string();
    eventually("worker pending review", || async {
        match handle
            .call_local("orchestration.board", json!({"run": run_id}))
            .await
        {
            Ok(board) if board.to_string().contains("pending_review") => Some(board),
            _ => None,
        }
    })
    .await;
    call(
        &handle,
        "orchestration accept",
        "orchestration.accept",
        json!({"dispatch": dispatch_id, "merge": true}),
    )
    .await;
    let tasks = call(
        &handle,
        "orchestration task list",
        "orchestration.task-list",
        json!({"run": run_id}),
    )
    .await;
    let task_row = tasks
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == task_id));
    assert!(
        task_row.is_some_and(|row| row["status"] == "completed"),
        "step task completion assertion: {tasks}"
    );

    let _ = handle
        .call_local("terminal.close", json!({"terminal": terminal_id}))
        .await;
    if let Ok(client) = PtydClient::connect(&ptyd_endpoint(profile_dir)).await {
        let _ = client.shutdown(true).await;
    }
    handle.shutdown().await.expect("step runtime shutdown");
}
