//! Integration tests for sorcar-runtime discovery, transport, capabilities, events, shared state, and locking.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use sorcar_rpc::client::{CallOptions, Client, require_capability};
use sorcar_rpc::discovery::{self, Endpoint, RuntimeInfo};
use sorcar_rpc::profile::Profile;
use sorcar_rpc::proto::RpcError;
use sorcar_rpc::server::{CallContext, Registry, RpcModule};
use sorcar_runtime::RuntimeBuilder;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn opt<T>(val: Option<T>, msg: &str) -> Result<T, Box<dyn std::error::Error>> {
    val.ok_or_else(|| msg.into())
}

#[tokio::test]
async fn rpc_001_discovery_file_lifecycle_and_stale_detection() -> TestResult {
    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());

    let handle = RuntimeBuilder::new(profile.clone()).start().await?;
    let json_path = profile.runtime_json();
    assert!(json_path.exists());

    let raw_text = std::fs::read_to_string(&json_path)?;
    let parsed: Value = serde_json::from_str(&raw_text)?;
    assert_eq!(
        parsed.get("runtimeId").and_then(Value::as_str),
        Some(handle.info().runtime_id.as_str())
    );
    assert_eq!(
        parsed.get("pid").and_then(Value::as_u64),
        Some(u64::from(std::process::id()))
    );
    assert!(parsed.get("endpoint").is_some());
    assert!(parsed.get("authToken").and_then(Value::as_str).is_some());
    assert!(parsed.get("startedAt").and_then(Value::as_u64).is_some());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&json_path)?.permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    let live = discovery::read_live(&profile)?;
    assert_eq!(live.runtime_id, handle.info().runtime_id);

    handle.shutdown().await?;
    assert!(!json_path.exists());

    // Stale runtime.json with dead pid 999999 and no lock holder -> not_running.
    let stale = RuntimeInfo {
        runtime_id: "stale-id".to_string(),
        pid: 999_999,
        endpoint: Endpoint::unix(profile.socket_path().to_string_lossy()),
        auth_token: "stale-tok".to_string(),
        started_at: 1,
    };
    discovery::write(&profile, &stale)?;

    let err = match discovery::read_live(&profile) {
        Ok(info) => return Err(format!("expected not_running, got {info:?}").into()),
        Err(e) => e,
    };
    assert_eq!(err.message, "sorcar is not running");
    assert_eq!(err.domain_code(), Some("not_running"));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn rpc_002_unix_socket_permissions_and_bad_dir_refusal() -> TestResult {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let handle = RuntimeBuilder::new(profile.clone()).start().await?;

    let sock_dir_mode = std::fs::metadata(profile.socket_dir())?
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(sock_dir_mode, 0o700);

    let sock_mode = std::fs::metadata(profile.socket_path())?
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(sock_mode, 0o600);

    handle.shutdown().await?;

    // Group-readable socket directory -> refused and message names the directory.
    let bad_dir = tempfile::tempdir()?;
    let bad_profile = Profile::at(bad_dir.path());
    let sock_dir = bad_profile.socket_dir();
    std::fs::create_dir_all(&sock_dir)?;
    std::fs::set_permissions(&sock_dir, std::fs::Permissions::from_mode(0o750))?;

    let err = match RuntimeBuilder::new(bad_profile).start().await {
        Ok(_) => return Err("expected start refusal for 0750 socket dir".into()),
        Err(e) => e,
    };
    let expected_path = sock_dir.display().to_string();
    assert!(
        err.message.contains(&expected_path),
        "error `{}` did not name `{expected_path}`",
        err.message
    );
    Ok(())
}

#[tokio::test]
async fn rpc_002_client_connects_and_calls_status_over_ipc() -> TestResult {
    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let handle = RuntimeBuilder::new(profile.clone()).start().await?;

    let info = discovery::read_live(&profile)?;
    let client = Client::connect(&info).await?;
    let status = client.status().await?;
    assert_eq!(
        status.get("runtimeId").and_then(Value::as_str),
        Some(handle.info().runtime_id.as_str())
    );

    drop(client);
    handle.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn rpc_006_capabilities_and_preflight_guard() -> TestResult {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct GuardModule(Arc<AtomicUsize>);
    impl RpcModule for GuardModule {
        fn name(&self) -> &'static str {
            "orch-test"
        }
        fn register(&self, registry: &mut Registry) -> Result<(), RpcError> {
            let counter = Arc::clone(&self.0);
            registry.register("orchestration.mutate", move |_ctx, _params| {
                let c = Arc::clone(&counter);
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Ok(json!({ "mutated": true }))
                }
            })
        }
    }

    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let calls = Arc::new(AtomicUsize::new(0));
    let handle = RuntimeBuilder::new(profile)
        .module(Arc::new(GuardModule(Arc::clone(&calls))))
        .start()
        .await?;

    let client = Client::connect(handle.info()).await?;
    let status = client.status().await?;
    assert_eq!(
        status.get("runtimeId").and_then(Value::as_str),
        Some(handle.info().runtime_id.as_str())
    );
    assert_eq!(
        status.get("version").and_then(Value::as_str),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(status.get("protocolVersion"), Some(&json!(1)));
    let caps = opt(
        status.get("capabilities").and_then(Value::as_array),
        "missing capabilities",
    )?;
    assert!(caps.contains(&json!("events.v1")));

    // Missing capability -> fails before calling server.
    let cap_err = match require_capability(&status, "missing.v1") {
        Ok(()) => return Err("expected capability_missing".into()),
        Err(e) => e,
    };
    assert_eq!(cap_err.domain_code(), Some("capability_missing"));
    assert!(cap_err.message.contains("no effects were applied"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    drop(client);
    handle.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn rpc_009_event_subscriptions_filter_and_unsubscribe() -> TestResult {
    struct EventsTestModule;
    impl RpcModule for EventsTestModule {
        fn name(&self) -> &'static str {
            "events-test"
        }
        fn register(&self, registry: &mut Registry) -> Result<(), RpcError> {
            registry.register(
                "terminal.emit",
                |ctx: CallContext, params: Value| async move {
                    ctx.events().publish("terminal.output", params);
                    Ok(json!({ "ok": true }))
                },
            )?;
            registry.register(
                "workspace.create",
                |ctx: CallContext, params: Value| async move {
                    let id = params.get("id").cloned().unwrap_or_else(|| json!("ws-1"));
                    ctx.events()
                        .publish("workspace.changed", json!({ "id": id }));
                    Ok(json!({ "id": id }))
                },
            )
        }
    }

    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let handle = RuntimeBuilder::new(profile)
        .module(Arc::new(EventsTestModule))
        .start()
        .await?;

    let subscriber = Client::connect(handle.info()).await?;
    let actor = Client::connect(handle.info()).await?;

    let mut term_sub = subscriber
        .subscribe("terminal.output", Some(json!({ "handle": "h" })))
        .await?;
    let mut ws_sub = subscriber.subscribe("workspace.changed", None).await?;

    // Unmatched handle should be filtered out; matching handle delivered.
    actor
        .call(
            "terminal.emit",
            json!({ "handle": "other", "data": "ignored" }),
            CallOptions::default(),
        )
        .await?;
    actor
        .call(
            "terminal.emit",
            json!({ "handle": "h", "data": "x" }),
            CallOptions::default(),
        )
        .await?;

    let notif = opt(
        tokio::time::timeout(std::time::Duration::from_secs(2), term_sub.recv()).await?,
        "missing terminal event",
    )?;
    assert_eq!(notif.params.get("topic"), Some(&json!("terminal.output")));
    assert_eq!(notif.params.pointer("/data/handle"), Some(&json!("h")));
    assert_eq!(notif.params.pointer("/data/data"), Some(&json!("x")));

    // workspace.changed emitted by another client.
    actor
        .call(
            "workspace.create",
            json!({ "id": "ws-42" }),
            CallOptions::default(),
        )
        .await?;
    let ws_notif = opt(
        tokio::time::timeout(std::time::Duration::from_secs(2), ws_sub.recv()).await?,
        "missing workspace event",
    )?;
    assert_eq!(
        ws_notif.params.get("topic"),
        Some(&json!("workspace.changed"))
    );
    assert_eq!(ws_notif.params.pointer("/data/id"), Some(&json!("ws-42")));

    // Unsubscribe -> receives no further events.
    subscriber.unsubscribe(term_sub.id()).await?;
    actor
        .call(
            "terminal.emit",
            json!({ "handle": "h", "data": "after" }),
            CallOptions::default(),
        )
        .await?;
    let after = tokio::time::timeout(std::time::Duration::from_millis(80), term_sub.recv()).await;
    assert!(
        after.is_err(),
        "received event after unsubscribe: {after:?}"
    );

    drop(actor);
    drop(subscriber);
    handle.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn rpc_011_ui_and_cli_share_one_runtime_state() -> TestResult {
    struct SharedWorkspaceModule {
        items: Arc<Mutex<Vec<String>>>,
    }
    impl RpcModule for SharedWorkspaceModule {
        fn name(&self) -> &'static str {
            "workspaces"
        }
        fn capabilities(&self) -> Vec<String> {
            vec!["workspace.v1".to_string()]
        }
        fn register(&self, registry: &mut Registry) -> Result<(), RpcError> {
            let items_add = Arc::clone(&self.items);
            registry.register("workspace.add", move |_ctx, params: Value| {
                let items = Arc::clone(&items_add);
                async move {
                    let name = params
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("default")
                        .to_string();
                    if let Ok(mut guard) = items.lock() {
                        guard.push(name.clone());
                    }
                    Ok(json!({ "name": name }))
                }
            })?;

            let items_list = Arc::clone(&self.items);
            registry.register("workspace.list", move |_ctx, _params: Value| {
                let items = Arc::clone(&items_list);
                async move {
                    let list = items.lock().map(|g| g.clone()).unwrap_or_default();
                    Ok(json!({ "items": list }))
                }
            })
        }
    }

    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let module = Arc::new(SharedWorkspaceModule {
        items: Arc::new(Mutex::new(Vec::new())),
    });

    let handle = RuntimeBuilder::new(profile).module(module).start().await?;
    let client = Client::connect(handle.info()).await?;

    client
        .call(
            "workspace.add",
            json!({ "name": "feat-rpc" }),
            CallOptions::default(),
        )
        .await?;

    let local_state = handle.call_local("workspace.list", json!({})).await?;
    assert_eq!(local_state, json!({ "items": ["feat-rpc"] }));

    drop(client);
    handle.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn rpc_012_single_runtime_per_profile_conflict() -> TestResult {
    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());

    let first = RuntimeBuilder::new(profile.clone()).start().await?;
    let first_id = first.info().runtime_id.clone();

    let err = match RuntimeBuilder::new(profile.clone()).start().await {
        Ok(_) => return Err("expected second runtime start to fail with conflict".into()),
        Err(e) => e,
    };
    assert_eq!(err.domain_code(), Some("conflict"));
    assert_eq!(err.message, "sorcar is already running for this profile");
    assert_eq!(
        opt(err.data.as_ref(), "missing conflict data")?.get("runtimeId"),
        Some(&json!(first_id))
    );

    // First runtime remains completely functional.
    let client = Client::connect(first.info()).await?;
    let status = client.status().await?;
    assert_eq!(
        status.get("runtimeId"),
        Some(&json!(first.info().runtime_id))
    );

    drop(client);
    first.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn orchestration_module_registered_with_capability() -> TestResult {
    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let handle = RuntimeBuilder::new(profile.clone()).start().await?;

    let client = Client::connect(handle.info()).await?;
    let status = client.status().await?;
    let caps = opt(
        status.get("capabilities").and_then(Value::as_array),
        "missing capabilities",
    )?;
    assert!(caps.contains(&json!("orchestration.v1")));
    assert_eq!(
        status.pointer("/modules/orchestration/initialized"),
        Some(&json!(false))
    );
    assert!(!dir.path().join("sorcar.db").exists());

    drop(client);
    handle.shutdown().await?;
    Ok(())
}
