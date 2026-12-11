//! Integration tests for sorcar-rpc protocol framing, auth, errors, keepalive, and cancellation.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use sorcar_rpc::client::{CallOptions, Client};
use sorcar_rpc::discovery::{Endpoint, RuntimeInfo};
use sorcar_rpc::framing::{self, Frame, LineReader, MAX_LINE_BYTES};
use sorcar_rpc::profile::Profile;
use sorcar_rpc::proto::{ErrorCode, PROTOCOL_VERSION, Request, Response, RpcError};
use sorcar_rpc::server::{CallContext, Registry, Server, ServerConfig};
use sorcar_rpc::transport::{self, Listener};
use tokio::sync::{Notify, oneshot};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn opt<T>(val: Option<T>, msg: &str) -> Result<T, Box<dyn std::error::Error>> {
    val.ok_or_else(|| msg.into())
}

struct TestServer {
    info: RuntimeInfo,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl TestServer {
    async fn start(
        mut registry: Registry,
        keepalive_interval: Duration,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let profile = Profile::at(dir.path());
        let runtime_id = uuid::Uuid::new_v4().to_string();
        let auth_token = "test-secret-token".to_string();

        registry.register("status.get", {
            let rid = runtime_id.clone();
            move |_ctx: CallContext, _params: Value| {
                let rid = rid.clone();
                async move {
                    Ok(json!({
                        "runtimeId": rid,
                        "version": env!("CARGO_PKG_VERSION"),
                        "protocolVersion": PROTOCOL_VERSION,
                        "capabilities": ["events.v1"],
                    }))
                }
            }
        })?;

        let (listener, endpoint) = Listener::bind(&profile, &runtime_id)?;
        let info = RuntimeInfo {
            runtime_id: runtime_id.clone(),
            pid: std::process::id(),
            endpoint,
            auth_token: auth_token.clone(),
            started_at: 1_700_000_000_000,
        };

        let mut config = ServerConfig::new(runtime_id, auth_token);
        config.keepalive_interval = keepalive_interval;

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let registry = Arc::new(registry);
        let task = tokio::spawn(async move {
            let _ = Server::serve(listener, registry, config, async move {
                let _ = shutdown_rx.await;
            })
            .await;
        });

        Ok(Self {
            info,
            shutdown_tx: Some(shutdown_tx),
            task,
            _dir: dir,
        })
    }

    async fn stop(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.task.await;
    }
}

async fn read_json_reply<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut LineReader<R>,
) -> Result<Value, Box<dyn std::error::Error>> {
    match reader.read_frame().await? {
        Frame::Line(line) => Ok(serde_json::from_str(&line)?),
        other => Err(format!("unexpected frame: {other:?}").into()),
    }
}

#[tokio::test]
async fn rpc_003_framing_invalid_json_unknown_method_and_too_large() -> TestResult {
    let srv = TestServer::start(Registry::new(), Duration::from_secs(15)).await?;
    let stream = transport::connect(&srv.info.endpoint).await?;
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = LineReader::new(read_half);

    // 1. Valid status.get request.
    let req = Request::new(
        Some(json!(1)),
        "status.get",
        json!({}),
        Some(srv.info.auth_token.clone()),
    );
    framing::write_json_line(&mut write_half, &req).await?;
    let reply = read_json_reply(&mut reader).await?;
    assert_eq!(reply.get("jsonrpc"), Some(&json!("2.0")));
    assert_eq!(reply.get("id"), Some(&json!(1)));
    assert!(reply.get("result").is_some());

    // 2. Invalid JSON -> -32700 with id null, connection keeps serving.
    tokio::io::AsyncWriteExt::write_all(&mut write_half, b"{not valid json\n").await?;
    tokio::io::AsyncWriteExt::flush(&mut write_half).await?;
    let parse_err = read_json_reply(&mut reader).await?;
    assert_eq!(parse_err.get("id"), Some(&Value::Null));
    assert_eq!(
        parse_err.pointer("/error/code"),
        Some(&json!(ErrorCode::ParseError.rpc_code()))
    );

    // 3. Unknown method -> -32601 "Unknown method: nope".
    let nope = Request::new(
        Some(json!(2)),
        "nope",
        json!({}),
        Some(srv.info.auth_token.clone()),
    );
    framing::write_json_line(&mut write_half, &nope).await?;
    let nope_reply = read_json_reply(&mut reader).await?;
    assert_eq!(nope_reply.get("id"), Some(&json!(2)));
    assert_eq!(
        nope_reply.pointer("/error/code"),
        Some(&json!(ErrorCode::MethodNotFound.rpc_code()))
    );
    assert_eq!(
        nope_reply.pointer("/error/message"),
        Some(&json!("Unknown method: nope"))
    );

    // 4. Over 1 MiB line -> request_too_large, then connection stays usable.
    let huge = "a".repeat(MAX_LINE_BYTES + 128);
    let huge_line = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"status.get\",\"params\":{{\"pad\":\"{huge}\"}},\"authToken\":\"{}\"}}\n",
        srv.info.auth_token
    );
    tokio::io::AsyncWriteExt::write_all(&mut write_half, huge_line.as_bytes()).await?;
    tokio::io::AsyncWriteExt::flush(&mut write_half).await?;
    let large_reply = read_json_reply(&mut reader).await?;
    assert_eq!(large_reply.get("id"), Some(&Value::Null));
    assert_eq!(
        large_reply.pointer("/error/data/code"),
        Some(&json!("request_too_large"))
    );

    // Connection still usable afterwards.
    let follow_up = Request::new(
        Some(json!(4)),
        "status.get",
        json!({}),
        Some(srv.info.auth_token.clone()),
    );
    framing::write_json_line(&mut write_half, &follow_up).await?;
    let ok_reply = read_json_reply(&mut reader).await?;
    assert_eq!(ok_reply.get("id"), Some(&json!(4)));
    assert!(ok_reply.get("result").is_some());

    drop(write_half);
    srv.stop().await;
    Ok(())
}

#[tokio::test]
async fn rpc_004_auth_token_required_and_blocks_side_effects() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut registry = Registry::new();
    let calls_clone = Arc::clone(&calls);
    registry.register("side.effect", move |_ctx: CallContext, _params: Value| {
        let c = Arc::clone(&calls_clone);
        async move {
            c.fetch_add(1, Ordering::SeqCst);
            Ok(json!({ "ok": true }))
        }
    })?;

    let srv = TestServer::start(registry, Duration::from_secs(15)).await?;
    let stream = transport::connect(&srv.info.endpoint).await?;
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = LineReader::new(read_half);

    // Missing token.
    let missing = Request::new(Some(json!(1)), "side.effect", json!({}), None);
    framing::write_json_line(&mut write_half, &missing).await?;
    let reply1 = read_json_reply(&mut reader).await?;
    assert_eq!(
        reply1.pointer("/error/data/code"),
        Some(&json!("unauthorized"))
    );
    assert_eq!(
        reply1.pointer("/error/message"),
        Some(&json!("Missing auth token"))
    );

    // Wrong token.
    let wrong = Request::new(
        Some(json!(2)),
        "side.effect",
        json!({}),
        Some("wrong-token".to_string()),
    );
    framing::write_json_line(&mut write_half, &wrong).await?;
    let reply2 = read_json_reply(&mut reader).await?;
    assert_eq!(
        reply2.pointer("/error/data/code"),
        Some(&json!("unauthorized"))
    );
    assert_eq!(
        reply2.pointer("/error/message"),
        Some(&json!("Invalid auth token"))
    );

    assert_eq!(calls.load(Ordering::SeqCst), 0);

    drop(write_half);
    srv.stop().await;
    Ok(())
}

#[test]
fn rpc_005_structured_error_codes_and_from_so() -> TestResult {
    let mut seen_codes = HashSet::new();
    for code in ErrorCode::ALL {
        assert!(
            seen_codes.insert(code.rpc_code()),
            "duplicate rpc_code for {code:?}"
        );
        let err = RpcError::new(code, code.default_message());
        assert_eq!(err.domain_code(), Some(code.as_str()));
        assert!(!err.message.trim().is_empty());
        assert_eq!(ErrorCode::parse(code.as_str()), Some(code));
    }

    for expected in [
        ErrorCode::NotFound,
        ErrorCode::InvalidArgument,
        ErrorCode::Conflict,
        ErrorCode::Unavailable,
        ErrorCode::Timeout,
        ErrorCode::RequestMismatch,
    ] {
        let err = RpcError::new(expected, "details");
        let data = opt(err.data.as_ref(), "missing error data")?;
        assert_eq!(data.get("code"), Some(&json!(expected.as_str())));
    }

    let so_unavail = RpcError::from_so(-32004, "daemon unreachable");
    assert_eq!(so_unavail.domain_code(), Some("unavailable"));
    assert_eq!(so_unavail.code, ErrorCode::Unavailable.rpc_code());
    assert_eq!(
        opt(so_unavail.data.as_ref(), "missing data")?.get("so_code"),
        Some(&json!(-32004))
    );

    assert_eq!(
        RpcError::from_so(-32003, "missing").domain_code(),
        Some("not_found")
    );
    assert_eq!(
        RpcError::from_so(-32005, "slow").domain_code(),
        Some("timeout")
    );
    assert_eq!(
        RpcError::from_so(-32999, "other").domain_code(),
        Some("internal")
    );
    Ok(())
}

async fn bind_fake_server(
    dir: &tempfile::TempDir,
    runtime_id: &str,
) -> Result<(Listener, RuntimeInfo), Box<dyn std::error::Error>> {
    let profile = Profile::at(dir.path());
    let (listener, endpoint) = Listener::bind(&profile, runtime_id)?;
    let info = RuntimeInfo {
        runtime_id: runtime_id.to_string(),
        pid: std::process::id(),
        endpoint,
        auth_token: "tok".to_string(),
        started_at: 1,
    };
    Ok((listener, info))
}

#[tokio::test]
async fn rpc_007_runtime_changed_and_connection_closed() -> TestResult {
    // 1. Fake server replies with a different _meta.runtimeId -> runtime_changed.
    let dir1 = tempfile::tempdir()?;
    let (mut listener1, info1) = bind_fake_server(&dir1, "runtime-old").await?;
    let srv1 = tokio::spawn(async move {
        if let Ok(stream) = listener1.accept().await {
            let (read_half, mut write_half) = tokio::io::split(stream);
            let mut reader = LineReader::new(read_half);
            if let Ok(Frame::Line(line)) = reader.read_frame().await
                && let Ok(req) = serde_json::from_str::<Request>(&line)
            {
                let resp = Response::ok(
                    req.id.unwrap_or(Value::Null),
                    json!({ "ok": true }),
                    "runtime-new",
                );
                let _ = framing::write_json_line(&mut write_half, &resp).await;
            }
        }
    });

    let client1 = Client::connect(&info1).await?;
    let err1 = match client1
        .call("status.get", json!({}), CallOptions::default())
        .await
    {
        Ok(v) => return Err(format!("expected runtime_changed, got {v}").into()),
        Err(e) => e,
    };
    assert_eq!(err1.domain_code(), Some("runtime_changed"));
    assert_eq!(
        err1.message,
        "The sorcar runtime changed while the request was in flight."
    );
    let _ = srv1.await;

    // 2. Fake server closes connection before replying -> runtime_unavailable.
    let dir2 = tempfile::tempdir()?;
    let (mut listener2, info2) = bind_fake_server(&dir2, "runtime-drop").await?;
    let srv2 = tokio::spawn(async move {
        if let Ok(stream) = listener2.accept().await {
            let (read_half, write_half) = tokio::io::split(stream);
            let mut reader = LineReader::new(read_half);
            let _ = reader.read_frame().await;
            drop(write_half);
        }
    });

    let client2 = Client::connect(&info2).await?;
    let err2 = match client2
        .call("status.get", json!({}), CallOptions::default())
        .await
    {
        Ok(v) => return Err(format!("expected runtime_unavailable, got {v}").into()),
        Err(e) => e,
    };
    assert_eq!(err2.domain_code(), Some("runtime_unavailable"));
    let _ = srv2.await;

    // Also check Endpoint helper constructors serialize cleanly.
    let ep_pipe = Endpoint::named_pipe(r"\\.\pipe\sorcar-test");
    assert_eq!(
        serde_json::to_value(&ep_pipe)?.get("kind"),
        Some(&json!("named-pipe"))
    );
    Ok(())
}

#[tokio::test]
async fn rpc_008_timeout_and_keepalive_reset() -> TestResult {
    // 1. Method that never replies with keepalive > timeout (15s vs 200ms) -> runtime_timeout.
    let never_gate = Arc::new(Notify::new());
    let mut reg_hang = Registry::new();
    let gate_clone = Arc::clone(&never_gate);
    reg_hang.register("slow.hang", move |_ctx: CallContext, _params: Value| {
        let g = Arc::clone(&gate_clone);
        async move {
            g.notified().await;
            Ok(json!({}))
        }
    })?;

    let srv_hang = TestServer::start(reg_hang, Duration::from_secs(15)).await?;
    let client_hang = Client::connect(&srv_hang.info).await?;

    let err = match client_hang
        .call(
            "slow.hang",
            json!({}),
            CallOptions {
                timeout: Duration::from_millis(200),
            },
        )
        .await
    {
        Ok(v) => return Err(format!("expected timeout, got {v}").into()),
        Err(e) => e,
    };
    assert_eq!(err.domain_code(), Some("runtime_timeout"));
    assert_eq!(
        opt(err.data.as_ref(), "missing timeout data")?.get("requestSent"),
        Some(&json!(true))
    );
    never_gate.notify_waiters();
    drop(client_hang);
    srv_hang.stop().await;

    // 2. 600ms method with 100ms keepalive and 250ms client timeout -> succeeds.
    let mut reg_keepalive = Registry::new();
    reg_keepalive.register(
        "slow.keepalive",
        |_ctx: CallContext, _params: Value| async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            Ok(json!({ "done": true }))
        },
    )?;

    let srv_ka = TestServer::start(reg_keepalive, Duration::from_millis(100)).await?;
    let client_ka = Client::connect(&srv_ka.info).await?;
    let res = client_ka
        .call(
            "slow.keepalive",
            json!({}),
            CallOptions {
                timeout: Duration::from_millis(250),
            },
        )
        .await?;
    assert_eq!(res, json!({ "done": true }));

    drop(client_ka);
    srv_ka.stop().await;
    Ok(())
}

#[tokio::test]
async fn rpc_010_cancel_request_and_duplicate_active_id() -> TestResult {
    struct DropFlag(Arc<AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let started = Arc::new(Notify::new());
    let dropped = Arc::new(AtomicBool::new(false));

    let mut registry = Registry::new();
    let started_clone = Arc::clone(&started);
    let dropped_clone = Arc::clone(&dropped);
    registry.register("work.long", move |_ctx: CallContext, _params: Value| {
        let s = Arc::clone(&started_clone);
        let d = Arc::clone(&dropped_clone);
        async move {
            let _guard = DropFlag(d);
            s.notify_one();
            std::future::pending::<()>().await;
            Ok(json!({}))
        }
    })?;

    let srv = TestServer::start(registry, Duration::from_secs(15)).await?;
    let client = Arc::new(Client::connect(&srv.info).await?);

    // Start in-flight request with id 2.
    let client_task = Arc::clone(&client);
    let call_handle = tokio::spawn(async move {
        client_task
            .call_with_id(json!(2), "work.long", json!({}), CallOptions::default())
            .await
    });

    started.notified().await;

    // Reusing active id 2 via raw line on same connection -> invalid_request.
    let stream = transport::connect(&srv.info.endpoint).await?;
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut raw_reader = LineReader::new(read_half);
    let first_raw = Request::new(
        Some(json!(9)),
        "work.long",
        json!({}),
        Some(srv.info.auth_token.clone()),
    );
    let dup_raw = Request::new(
        Some(json!(9)),
        "status.get",
        json!({}),
        Some(srv.info.auth_token.clone()),
    );
    framing::write_json_line(&mut write_half, &first_raw).await?;
    // Ensure server processes id 9 before duplicate id 9 arrives.
    tokio::time::sleep(Duration::from_millis(30)).await;
    framing::write_json_line(&mut write_half, &dup_raw).await?;
    let dup_reply = read_json_reply(&mut raw_reader).await?;
    assert_eq!(dup_reply.get("id"), Some(&json!(9)));
    assert_eq!(
        dup_reply.pointer("/error/data/code"),
        Some(&json!("invalid_request"))
    );
    drop(write_half);

    // Cancel id 2 -> cancelled error and handler future dropped.
    client.cancel(json!(2))?;
    let cancel_res = call_handle.await?;
    let err = match cancel_res {
        Ok(v) => return Err(format!("expected cancelled error, got {v}").into()),
        Err(e) => e,
    };
    assert_eq!(err.domain_code(), Some("cancelled"));
    assert!(
        dropped.load(Ordering::SeqCst),
        "handler future was not dropped"
    );

    drop(client);
    srv.stop().await;
    Ok(())
}
