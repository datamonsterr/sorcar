//! Additional edge-case tests for concurrency, notifications, blank lines, and module status.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use sorcar_rpc::client::{CallOptions, Client};
use sorcar_rpc::discovery::RuntimeInfo;
use sorcar_rpc::events::register_event_methods;
use sorcar_rpc::framing::{self, Frame, LineReader};
use sorcar_rpc::profile::Profile;
use sorcar_rpc::proto::{PROTOCOL_VERSION, Request, RpcError};
use sorcar_rpc::server::{CallContext, Registry, RpcModule, Server, ServerConfig};
use sorcar_rpc::transport::{self, Listener};
use tokio::sync::{Notify, oneshot};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn concurrent_calls_do_not_block_same_connection() -> TestResult {
    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let runtime_id = uuid::Uuid::new_v4().to_string();
    let auth_token = "tok".to_string();

    let gate = Arc::new(Notify::new());
    let (entered_tx, entered_rx) = oneshot::channel();
    let entered_tx = Arc::new(std::sync::Mutex::new(Some(entered_tx)));
    let mut registry = Registry::new();
    let gate_clone = Arc::clone(&gate);
    let entered_tx_clone = Arc::clone(&entered_tx);
    registry.register("slow.wait", move |_ctx: CallContext, _params: Value| {
        let g = Arc::clone(&gate_clone);
        let entered_tx = Arc::clone(&entered_tx_clone);
        async move {
            if let Some(tx) = entered_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            g.notified().await;
            Ok(json!({ "slow": true }))
        }
    })?;
    registry.register(
        "fast.ping",
        |_ctx: CallContext, _params: Value| async move { Ok(json!({ "pong": true })) },
    )?;

    let (listener, endpoint) = Listener::bind(&profile, &runtime_id)?;
    let info = RuntimeInfo {
        runtime_id: runtime_id.clone(),
        pid: std::process::id(),
        endpoint,
        auth_token: auth_token.clone(),
        started_at: 1,
    };

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let srv_task = tokio::spawn(async move {
        let _ = Server::serve(
            listener,
            Arc::new(registry),
            ServerConfig::new(runtime_id, auth_token),
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await;
    });

    let client = Arc::new(Client::connect(&info).await?);
    let slow_client = Arc::clone(&client);
    let slow_handle = tokio::spawn(async move {
        slow_client
            .call("slow.wait", json!({}), CallOptions::default())
            .await
    });

    entered_rx.await?;
    let fast = client
        .call(
            "fast.ping",
            json!({}),
            CallOptions {
                timeout: Duration::from_secs(1),
            },
        )
        .await?;
    assert_eq!(fast, json!({ "pong": true }));

    gate.notify_waiters();
    let slow = slow_handle.await??;
    assert_eq!(slow, json!({ "slow": true }));

    drop(client);
    let _ = shutdown_tx.send(());
    let _ = srv_task.await;
    Ok(())
}

#[tokio::test]
async fn notifications_and_blank_lines_produce_no_spurious_replies() -> TestResult {
    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let runtime_id = uuid::Uuid::new_v4().to_string();
    let auth_token = "tok".to_string();

    let notified = Arc::new(AtomicBool::new(false));
    let mut registry = Registry::new();
    register_event_methods(&mut registry)?;

    let notified_clone = Arc::clone(&notified);
    registry.register("note.fire", move |_ctx: CallContext, _params: Value| {
        let flag = Arc::clone(&notified_clone);
        async move {
            flag.store(true, Ordering::SeqCst);
            Ok(json!({}))
        }
    })?;
    registry.register("ping", |_ctx: CallContext, _params: Value| async move {
        Ok(json!({ "v": PROTOCOL_VERSION }))
    })?;

    let (listener, endpoint) = Listener::bind(&profile, &runtime_id)?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let srv_task = tokio::spawn(async move {
        let _ = Server::serve(
            listener,
            Arc::new(registry),
            ServerConfig::new(runtime_id, auth_token.clone()),
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await;
    });

    let stream = transport::connect(&endpoint).await?;
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = LineReader::new(read_half);

    // Blank lines and a notification (no id) followed by a normal request.
    tokio::io::AsyncWriteExt::write_all(&mut write_half, b"\n   \t \n").await?;
    let note = Request::new(None, "note.fire", json!({}), Some("tok".to_string()));
    framing::write_json_line(&mut write_half, &note).await?;
    let ping = Request::new(Some(json!(1)), "ping", json!({}), Some("tok".to_string()));
    framing::write_json_line(&mut write_half, &ping).await?;

    let Frame::Line(line) = reader.read_frame().await? else {
        return Err("expected reply line".into());
    };
    let reply: Value = serde_json::from_str(&line)?;
    assert_eq!(reply.get("id"), Some(&json!(1)));
    assert_eq!(reply.pointer("/result/v"), Some(&json!(PROTOCOL_VERSION)));
    assert!(notified.load(Ordering::SeqCst));

    drop(write_half);
    drop(reader);
    let _ = shutdown_tx.send(());
    let _ = srv_task.await;
    Ok(())
}

#[test]
fn duplicate_method_registration_returns_conflict() -> TestResult {
    struct ModA;
    impl RpcModule for ModA {
        fn name(&self) -> &'static str {
            "a"
        }
        fn register(&self, registry: &mut Registry) -> Result<(), RpcError> {
            registry.register("dup.method", |_ctx, _params| async { Ok(json!({})) })
        }
        fn status(&self) -> Option<Value> {
            Some(json!({ "ready": true }))
        }
    }

    let mut reg = Registry::new();
    reg.add_module(Arc::new(ModA))?;
    assert_eq!(
        reg.module_statuses().get("a"),
        Some(&json!({ "ready": true }))
    );

    let err = match reg.register("dup.method", |_ctx, _params| async { Ok(json!({})) }) {
        Ok(()) => return Err("expected conflict on duplicate method".into()),
        Err(e) => e,
    };
    assert_eq!(err.domain_code(), Some("conflict"));
    Ok(())
}
