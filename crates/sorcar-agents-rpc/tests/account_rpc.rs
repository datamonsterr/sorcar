//! account.* and so.status over the sorcar runtime against a real in-process SO supervisor.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod support;

use serde_json::{Value, json};
use sorcar_so::testing::{SoTestEnv, finishing_script};
use support::Fx;

fn names(list: &Value) -> Vec<String> {
    list["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn acct_001_rpc_account_list() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 2, &finishing_script());
    env.write_account("codex-a", "codex", 1, &finishing_script());
    let fx = Fx::with_env(env).await;

    let all = fx.call("account.list", json!({})).await.unwrap();
    assert_eq!(names(&all), ["claude-a", "codex-a"], "{all:#}");
    assert_eq!(all["rows"][0]["load"], json!("0/2"));
    let claude = fx
        .call_ipc("account.list", json!({ "harness": "claude" }))
        .await
        .unwrap();
    assert_eq!(names(&claude), ["claude-a"]);
}

#[tokio::test]
async fn acct_002_rpc_account_add_generates_name() {
    let env = SoTestEnv::new();
    env.write_account("claude-1", "claude", 1, &finishing_script());
    let fx = Fx::with_env(env).await;
    let (_, mut events) = fx.rt.events().subscribe_local("account", None).unwrap();

    let row = fx
        .call("account.add", json!({ "harness": "claude" }))
        .await
        .unwrap();
    assert_eq!(row["name"], json!("claude-2"), "{row:#}");
    let row = fx
        .call(
            "account.add",
            json!({ "harness": "codex", "account": "codex-9" }),
        )
        .await
        .unwrap();
    assert_eq!(row["name"], json!("codex-9"));

    let list = fx.call("account.list", json!({})).await.unwrap();
    assert_eq!(names(&list), ["claude-1", "claude-2", "codex-9"]);

    // A mutation is announced on the `account` topic.
    let n = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n.params["data"]["kind"], json!("added"));
    assert_eq!(n.params["data"]["account"], json!("claude-2"));

    let err = fx
        .call("account.add", json!({ "harness": "nope" }))
        .await
        .unwrap_err();
    assert_eq!(err.domain_code(), Some("invalid_argument"));
    let err = fx
        .call(
            "account.add",
            json!({ "harness": "codex", "account": "Bad_Name" }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.domain_code(), Some("invalid_argument"));
}

#[tokio::test]
async fn acct_005_rpc_remove_requires_typed_confirmation() {
    let fx = Fx::new(&[]).await;
    for _ in 0..2 {
        fx.call("account.add", json!({ "harness": "claude" }))
            .await
            .unwrap();
    }

    // Without a confirmation, or with a different name, nothing is removed.
    for params in [
        json!({ "account": "claude-1" }),
        json!({ "account": "claude-1", "confirm": "claude-2" }),
        json!({ "account": "claude-1", "confirm": "" }),
    ] {
        let err = fx.call("account.remove", params).await.unwrap_err();
        assert_eq!(err.domain_code(), Some("confirmation_mismatch"), "{err}");
    }
    let list = fx.call("account.list", json!({})).await.unwrap();
    assert_eq!(names(&list), ["claude-1", "claude-2"]);

    // The typed name removes it; the CLI's --force confirms with the name itself.
    let r = fx
        .call(
            "account.remove",
            json!({ "account": "claude-1", "confirm": "claude-1" }),
        )
        .await
        .unwrap();
    assert_eq!(r["removed"], json!(true));
    let r = fx
        .call(
            "account.remove",
            json!({ "account": "claude-2", "force": true }),
        )
        .await
        .unwrap();
    assert_eq!(r["removed"], json!(true));
    let list = fx.call("account.list", json!({})).await.unwrap();
    assert!(names(&list).is_empty());
}

#[tokio::test]
async fn acct_005_rpc_enable_disable_and_flag() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 1, &finishing_script());
    let fx = Fx::with_env(env).await;
    let row = fx
        .call("account.disable", json!({ "account": "claude-a" }))
        .await
        .unwrap();
    assert_eq!(row["disabled"], json!(true));
    let row = fx
        .call("account.enable", json!({ "account": "claude-a" }))
        .await
        .unwrap();
    assert_eq!(row["disabled"], json!(false));
    let row = fx
        .call("account.flag", json!({ "account": "claude-a", "hours": 2 }))
        .await
        .unwrap();
    assert!(row["cooldown"].is_string(), "{row:#}");
    let row = fx
        .call(
            "account.flag",
            json!({ "account": "claude-a", "clear": true }),
        )
        .await
        .unwrap();
    assert!(row["cooldown"].is_null(), "{row:#}");
    let err = fx
        .call("account.enable", json!({ "account": "ghost" }))
        .await
        .unwrap_err();
    assert_eq!(err.domain_code(), Some("not_found"), "{err}");
}

#[tokio::test]
async fn acct_013_rpc_so_status() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 1, &finishing_script());
    let fx = Fx::with_env(env).await;
    let bar = fx.call("so.status", json!({})).await.unwrap();
    assert_eq!(bar["daemon"]["connected"], json!(true), "{bar:#}");
    let ipc = fx.call_ipc("so.status", json!({})).await.unwrap();
    assert_eq!(ipc["daemon"]["connected"], json!(true));

    // With the daemon gone the bar says so instead of failing.
    fx.env.stop_supervisor().await;
    let bar = fx.call("so.status", json!({})).await.unwrap();
    assert_eq!(bar["daemon"]["connected"], json!(false), "{bar:#}");
    assert_eq!(bar["daemon"]["label"], json!("SO unavailable"));
}
