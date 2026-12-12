//! The module is a cheap citizen of the runtime: SO is only contacted on demand.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

mod support;

use serde_json::json;
use sorcar_so::testing::{SoTestEnv, finishing_script};
use support::Fx;

#[tokio::test]
async fn rpc_013_rpc_module_connects_lazily() {
    let env = SoTestEnv::new();
    env.write_account("claude-a", "claude", 1, &finishing_script());
    let fx = Fx::with_env(env).await;

    // Nothing has touched SO: not at startup, not by status.get, not by a failed call.
    assert_eq!(fx.env.connected_clients().await, Some(0));
    let status = fx.call("status.get", json!({})).await.unwrap();
    assert!(
        status["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "chat.v1")
    );
    assert_eq!(status["modules"]["agents"]["so"], json!("not_contacted"));
    let err = fx
        .call("chat.show", json!({ "chat": "x" }))
        .await
        .unwrap_err();
    assert_eq!(err.domain_code(), Some("not_found"));
    let err = fx.call("chat.send", json!({})).await.unwrap_err();
    assert_eq!(err.domain_code(), Some("invalid_params"));
    assert_eq!(fx.env.connected_clients().await, Some(0));

    // The first account call connects.
    fx.call("account.list", json!({})).await.unwrap();
    assert!(fx.env.connected_clients().await.unwrap() >= 1);
    let status = fx.call_ipc("status.get", json!({})).await.unwrap();
    assert_eq!(status["modules"]["agents"]["so"], json!("in_use"));
}

#[tokio::test]
async fn rpc_013_rpc_status_works_without_so() {
    // No supervisor at all: the runtime and status.get work, and nothing tried to start SO.
    let env = SoTestEnv::new();
    let fx = Fx::over(env).await;
    let status = fx.call_ipc("status.get", json!({})).await.unwrap();
    assert_eq!(status["modules"]["agents"]["so"], json!("not_contacted"));
    assert!(!fx.env.supervisor_running().await);
}
