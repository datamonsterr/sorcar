//! `sorcar` chat, orchestration, account and status commands against a real runtime
//! (`sorcar serve`) and an in-process fake SO supervisor.
#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

#[path = "it/so_support/mod.rs"]
mod so_support;

use crate::so_support::{Fx, reply_script, stderr, stdout, write_resumable};
use serde_json::json;
use sorcar_so::testing::{PROMPT, SoTestEnv, finishing_script, idle_script, wait_until_async};
use sorcar_terminal::client::PtydClient;
use sorcar_terminal_rpc::ptyd_endpoint;

const CLAUDE: &str = "claude-a";

async fn one_account(script: &str) -> Fx {
    let env = SoTestEnv::new();
    env.write_account(CLAUDE, "claude", 4, script);
    Fx::start(env).await
}

async fn start_chat(fx: &Fx) -> String {
    let ws = fx.workspace();
    let r = fx
        .json(&[
            "chat",
            "start",
            "--workspace",
            &ws,
            "--harness",
            "claude",
            "--prompt",
            PROMPT,
        ])
        .await;
    r["chatId"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_013_chat_start_prints_chat_and_run_id() {
    let fx = one_account(&finishing_script()).await;
    let ws = fx.workspace();
    let out = fx
        .cli(&[
            "chat",
            "start",
            "--workspace",
            &ws,
            "--harness",
            "claude",
            "--prompt",
            PROMPT,
        ])
        .await;
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    let mut lines = text.lines();
    let chat = lines.next().unwrap().strip_prefix("chat ").unwrap();
    let run = lines.next().unwrap().strip_prefix("run ").unwrap();
    assert!(!chat.is_empty() && !run.is_empty() && run != "-", "{text}");
    let shown = fx.json(&["chat", "show", "--chat", chat]).await;
    assert_eq!(shown["runId"], json!(run));
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_013_chat_list_rows_cut_reply_at_200_units_without_splitting_emoji() {
    let long = format!("{}😀tail", "a".repeat(199));
    let fx = one_account(&reply_script(PROMPT, &long)).await;
    let chat = start_chat(&fx).await;
    let waited = fx
        .cli(&["chat", "wait", "--chat", &chat, "--timeout-ms", "60000"])
        .await;
    assert_eq!(waited.status.code(), Some(0), "{}", stderr(&waited));

    let out = fx.cli(&["chat", "list"]).await;
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    let row: Vec<&str> = text.lines().next().unwrap().split('\t').collect();
    assert_eq!(row.len(), 4, "{text}");
    assert_eq!(row[0], chat);
    assert!(!row[1].is_empty());
    assert_eq!(row[2], "done");
    assert_eq!(
        row[3],
        "a".repeat(199),
        "emoji straddling the cut is dropped"
    );

    let rows = fx.json(&["chat", "list"]).await;
    assert_eq!(rows["chats"][0]["lastReply"], json!("a".repeat(199)));
    assert_eq!(rows["chats"][0]["state"], json!("done"));
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_013_chat_send_then_wait_prints_final_reply_exit_0() {
    let env = SoTestEnv::new();
    write_resumable(
        &env,
        CLAUDE,
        &finishing_script(),
        &reply_script("and now add tests", "all tests added"),
    );
    let fx = Fx::start(env).await;
    let chat = start_chat(&fx).await;
    let first = fx
        .cli(&["chat", "wait", "--chat", &chat, "--timeout-ms", "60000"])
        .await;
    assert_eq!(stdout(&first), "done\n", "{}", stderr(&first));

    let sent = fx
        .cli(&[
            "chat",
            "send",
            "--chat",
            &chat,
            "--text",
            "and now add tests",
        ])
        .await;
    assert_eq!(sent.status.code(), Some(0), "{}", stderr(&sent));

    // The turn may not have flipped to busy yet; wait until the second reply shows.
    wait_until_async(
        "second chat reply",
        std::time::Duration::from_secs(5),
        || async {
            let w = fx
                .cli(&["chat", "wait", "--chat", &chat, "--timeout-ms", "60000"])
                .await;
            assert_eq!(w.status.code(), Some(0), "{}", stderr(&w));
            stdout(&w) != "done\n"
        },
    )
    .await;
    let final_reply = fx
        .cli(&["chat", "wait", "--chat", &chat, "--timeout-ms", "60000"])
        .await;
    assert_eq!(
        final_reply.status.code(),
        Some(0),
        "{}",
        stderr(&final_reply)
    );
    let reply = stdout(&final_reply);
    assert_eq!(reply, "all tests added\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_013_chat_wait_timeout_exits_2() {
    let fx = one_account(&idle_script()).await;
    let chat = start_chat(&fx).await;
    let out = fx
        .cli(&["chat", "wait", "--chat", &chat, "--timeout-ms", "300"])
        .await;
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_014_each_orchestration_subcommand_help_exits_0() {
    let home = tempfile::tempdir().unwrap();
    for sub in [
        "run-create",
        "task-create",
        "task-list",
        "task-update",
        "worker-start",
        "worker-list",
        "send",
        "ask",
        "reply",
        "check",
        "inbox",
        "review",
        "accept",
        "reject",
    ] {
        let mut cmd = assert_cmd::cargo::cargo_bin_cmd!("sorcar");
        let out = cmd
            .env("SORCAR_HOME", home.path())
            .args(["orchestration", sub, "--help"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{sub}: {}", stderr(&out));
        let text = stdout(&out);
        assert!(
            text.contains(&format!("sorcar orchestration {sub}")),
            "{sub}: {text}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_014_worker_done_reaches_coordinator_check() {
    let fx = one_account(&idle_script()).await;
    let run = fx
        .json(&["orchestration", "run-create", "--objective", "ship it"])
        .await;
    eprintln!("run-create: {run}");
    let run_id = run["id"]
        .as_str()
        .or(run["runId"].as_str())
        .unwrap()
        .to_string();
    let started = fx
        .json(&[
            "orchestration",
            "worker-start",
            "--run",
            &run_id,
            "--spec",
            PROMPT,
            "--harness",
            "claude",
        ])
        .await;
    eprintln!("worker-start: {started}");
    let dispatch = started["dispatchId"].as_str().unwrap().to_string();
    let task = started["taskId"].as_str().unwrap().to_string();

    let from = format!("dispatch:{dispatch}");
    let sent = fx
        .json(&[
            "orchestration",
            "send",
            "--run",
            &run_id,
            "--from",
            &from,
            "--type",
            "worker_done",
            "--outcome",
            "succeeded",
            "--subject",
            "all done",
            "--body",
            "details",
            "--task-id",
            &task,
            "--dispatch-id",
            &dispatch,
        ])
        .await;
    eprintln!("send: {sent}");

    let checked = fx
        .json(&[
            "orchestration",
            "check",
            "--run",
            &run_id,
            "--types",
            "worker_done",
        ])
        .await;
    eprintln!("check: {checked}");
    assert!(checked.to_string().contains("all done"), "{checked}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_016_account_list_json_matches_so_rows() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 4, &finishing_script());
    env.write_account("codex-a", "codex", 2, &finishing_script());
    let fx = Fx::start(env).await;
    let listed = fx.json(&["account", "list"]).await;
    eprintln!("account list: {listed}");
    let rows = listed["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for name in ["claude-a", "codex-a"] {
        let row = rows.iter().find(|r| r["name"] == name).unwrap();
        for key in [
            "name",
            "harness",
            "signed_in",
            "enabled",
            "load",
            "headroom",
        ] {
            assert!(row.get(key).is_some(), "{name} lacks {key}: {row}");
        }
        assert_eq!(row["enabled"], json!(true));
    }
    let codex = rows.iter().find(|r| r["name"] == "codex-a").unwrap();
    assert_eq!(codex["harness"], json!("codex"));
    assert_eq!(codex["load"], json!("0/2"));

    let filtered = fx.json(&["account", "list", "--harness", "codex"]).await;
    assert_eq!(filtered["rows"].as_array().unwrap().len(), 1);

    fx.json(&["account", "disable", "--account", "codex-a"])
        .await;
    let after = fx.json(&["account", "list"]).await;
    let codex = after["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "codex-a")
        .unwrap();
    assert_eq!(codex["enabled"], json!(false));
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_016_status_prints_versions_ids_and_counts() {
    let fx = one_account(&finishing_script()).await;
    let doc = fx.json(&["status"]).await;
    let out = fx.cli(&["status"]).await;
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    let runtime = doc["runtimeId"].as_str().unwrap();
    assert!(
        text.contains(&format!("sorcar {}", env!("CARGO_PKG_VERSION"))),
        "{text}"
    );
    assert!(text.contains(&format!("runtime {runtime}")), "{text}");
    assert!(text.contains("SO daemon "), "{text}");
    assert!(text.contains("(connected)"), "{text}");
    assert!(text.contains("workspaces 0"), "{text}");
    assert!(text.contains("terminals 0"), "{text}");
    assert!(text.contains("active runs 0"), "{text}");
    assert_eq!(doc["so"]["state"], json!("connected"));
    assert!(doc["so"]["version"].is_string(), "{doc}");
}

#[tokio::test(flavor = "multi_thread")]
async fn qual_041_so_e2e_fixture_stops_its_ptyd() {
    let fx = one_account(&finishing_script()).await;
    let out = fx.cli(&["status"]).await;
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let client = PtydClient::connect(&ptyd_endpoint(fx.home.path()))
        .await
        .expect("status started ptyd");
    let daemon_pid = client.daemon_pid();
    drop(client);
    drop(fx);

    wait_until_async(
        "ptyd fixture shutdown",
        std::time::Duration::from_secs(5),
        || async { !daemon_alive(daemon_pid) },
    )
    .await;
}

fn daemon_alive(pid: u32) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .map(|out| {
            let stat = String::from_utf8_lossy(&out.stdout);
            !stat.trim().is_empty() && !stat.trim().starts_with('Z')
        })
        .unwrap_or(false)
}
