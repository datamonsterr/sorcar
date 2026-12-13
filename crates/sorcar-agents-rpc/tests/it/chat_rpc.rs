//! chat.* over the sorcar runtime against a real in-process SO supervisor (fake harness).
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use crate::support::{FIRST_PROMPT, Fx, assistant_texts, script_resume, write_resumable};
use serde_json::json;
use sorcar_so::testing::{SoTestEnv, finishing_script, wait_until_async};

#[tokio::test]
async fn chat_001_rpc_start_show_and_wait() {
    let fx = Fx::new(&[("claude-a", finishing_script())]).await;
    let (_, mut events) = fx.rt.events().subscribe_local("chat", None).unwrap();

    let started = fx
        .call("chat.start", fx.start_params(FIRST_PROMPT))
        .await
        .unwrap();
    let chat = started["chatId"].as_str().unwrap().to_string();
    assert!(!chat.is_empty());

    let waited = fx.wait_done(&chat).await;
    assert_eq!(waited["view"]["status"], json!("done"), "{waited:#}");

    // chat.show over local call and over the real IPC client agree: the reply is there.
    let local = fx.call("chat.show", json!({ "chat": chat })).await.unwrap();
    let ipc = fx
        .call_ipc("chat.show", json!({ "chat": chat }))
        .await
        .unwrap();
    assert_eq!(assistant_texts(&local["view"]), ["done"], "{local:#}");
    assert_eq!(local, ipc);
    assert!(local["runId"].is_string());
    let view = fx.call("chat.view", json!({ "chat": chat })).await.unwrap();
    assert_eq!(view, local["view"]);

    // The chat service's changes arrive on the `chat` topic.
    let mut kinds = Vec::new();
    while let Ok(Some(n)) =
        tokio::time::timeout(std::time::Duration::from_secs(5), events.recv()).await
    {
        let data = &n.params["data"];
        assert_eq!(data["chatId"], json!(chat));
        let kind = data["kind"].as_str().unwrap().to_string();
        let done = kind == "finished";
        kinds.push(kind);
        if done {
            break;
        }
    }
    assert!(kinds.contains(&"started".to_string()), "{kinds:?}");
    assert!(kinds.contains(&"finished".to_string()), "{kinds:?}");
}

#[tokio::test]
async fn chat_001_rpc_start_needs_a_workspace_path() {
    let fx = Fx::new(&[("claude-a", finishing_script())]).await;
    for ws in [json!("active"), json!("/no/such/dir"), json!(null)] {
        let err = fx
            .call(
                "chat.start",
                json!({ "workspace": ws, "harness": "claude", "prompt": FIRST_PROMPT }),
            )
            .await
            .unwrap_err();
        assert_eq!(err.domain_code(), Some("invalid_argument"), "{err}");
        assert!(err.message.contains("workspace path is required"), "{err}");
    }
}

#[tokio::test]
async fn chat_003_rpc_send_follow_up() {
    let env = SoTestEnv::new();
    write_resumable(
        &env,
        "claude-a",
        &finishing_script(),
        &script_resume("and now add tests"),
    );
    let fx = Fx::with_env(env).await;
    let chat = fx.start(FIRST_PROMPT).await;
    fx.wait_done(&chat).await;

    let sent = fx
        .call(
            "chat.send",
            json!({ "chat": chat, "text": "and now add tests" }),
        )
        .await
        .unwrap();
    assert_eq!(sent["outcome"], json!("sent"), "{sent:#}");
    assert!(sent["messageId"].is_string());

    // Two replies once the resumed turn is over.
    wait_until_async(
        "both assistant replies",
        std::time::Duration::from_secs(5),
        || async { assistant_texts(&fx.wait_done(&chat).await["view"]).len() == 2 },
    )
    .await;
    let view = fx.wait_done(&chat).await["view"].clone();
    assert_eq!(assistant_texts(&view), ["done", "done"], "{view:#}");

    // Unknown chat and empty text are reported, not swallowed.
    let err = fx
        .call("chat.send", json!({ "chat": "nope", "text": "x" }))
        .await
        .unwrap_err();
    assert_eq!(err.domain_code(), Some("not_found"));
    let err = fx
        .call("chat.send", json!({ "chat": chat }))
        .await
        .unwrap_err();
    assert_eq!(err.domain_code(), Some("invalid_params"));
}

#[tokio::test]
async fn chat_018_rpc_list_by_workspace() {
    let fx = Fx::new(&[("claude-a", finishing_script())]).await;
    let chat = fx.start(FIRST_PROMPT).await;
    fx.wait_done(&chat).await;
    let other = tempfile::tempdir().unwrap();

    let all = fx.call("chat.list", json!({})).await.unwrap();
    assert_eq!(all["chats"].as_array().unwrap().len(), 1, "{all:#}");
    assert_eq!(all["chats"][0]["id"], json!(chat));

    let here = fx
        .call("chat.list", json!({ "workspace": fx.workspace() }))
        .await
        .unwrap();
    assert_eq!(here["chats"].as_array().unwrap().len(), 1);
    let there = fx
        .call(
            "chat.list",
            json!({ "workspace": other.path().display().to_string() }),
        )
        .await
        .unwrap();
    assert!(there["chats"].as_array().unwrap().is_empty());

    let hit = fx
        .call("chat.list", json!({ "search": "DO THE" }))
        .await
        .unwrap();
    assert_eq!(hit["chats"].as_array().unwrap().len(), 1);
    let miss = fx
        .call("chat.list", json!({ "search": "nomatch" }))
        .await
        .unwrap();
    assert!(miss["chats"].as_array().unwrap().is_empty());

    // A selector that is not a path cannot scope the list.
    let err = fx
        .call("chat.list", json!({ "workspace": "active" }))
        .await
        .unwrap_err();
    assert_eq!(err.domain_code(), Some("invalid_argument"));
}

#[tokio::test]
async fn chat_019_rpc_unavailable_has_so_message_and_accounts_hint() {
    // No account at all: SO answers UNAVAILABLE.
    let fx = Fx::new(&[]).await;
    let err = fx
        .call("chat.start", fx.start_params(FIRST_PROMPT))
        .await
        .unwrap_err();
    assert_eq!(err.domain_code(), Some("so_unavailable"), "{err}");
    assert!(!err.message.is_empty());
    assert_eq!(err.data.as_ref().unwrap()["openAccounts"], json!(true));
    // Over IPC the domain code and the hint survive the wire.
    let err = fx
        .call_ipc("chat.start", fx.start_params(FIRST_PROMPT))
        .await
        .unwrap_err();
    assert_eq!(err.domain_code(), Some("so_unavailable"));
    assert_eq!(err.data.as_ref().unwrap()["openAccounts"], json!(true));
    let listed = fx.call("chat.list", json!({})).await.unwrap();
    assert!(listed["chats"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn chat_019_rpc_unreachable_names_the_socket() {
    // The daemon is not running and cannot be started.
    let env = SoTestEnv::new();
    let socket = env.socket().display().to_string();
    let fx = Fx::over(env).await;
    let err = fx
        .call("chat.start", fx.start_params(FIRST_PROMPT))
        .await
        .unwrap_err();
    assert_eq!(err.domain_code(), Some("so_unreachable"), "{err}");
    assert!(err.message.contains(&socket), "{err}");
    assert_eq!(err.data.as_ref().unwrap()["socket"], json!(socket));
}
