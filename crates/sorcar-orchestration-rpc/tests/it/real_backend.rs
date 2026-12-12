//! Extended method coverage and real-backend SO error tests for [`OrchestrationModule`].

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use sorcar_core::paths::db_path;
use sorcar_core::store::Store;
use sorcar_orchestration::backend::{SO_DEPTH_LIMIT, SoAcceptOutcome, SoRunState};
use sorcar_orchestration::engine::{DispatchReceipt, Orchestrator};
use sorcar_orchestration::fake::{FakeBackend, run_info};
use sorcar_orchestration::model::{Dispatch, DispatchStatus, TaskStatus, WorktreeMode};
use sorcar_orchestration::store::OrchStore;
use sorcar_orchestration_rpc::OrchestrationModule;
use sorcar_rpc::proto::{ErrorCode, RpcError};
use sorcar_rpc::server::{CallContext, EventBus, Registry, RpcModule};

type TestResult = Result<(), Box<dyn std::error::Error>>;

async fn wait_until_async<F, Fut>(what: &str, mut condition: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !condition().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn opt<T>(val: Option<T>, msg: &str) -> Result<T, Box<dyn std::error::Error>> {
    val.ok_or_else(|| msg.into())
}

fn setup_fake() -> Result<(Registry, FakeBackend), Box<dyn std::error::Error>> {
    let store = Store::open_in_memory()?;
    let fake = FakeBackend::new();
    let engine = Orchestrator::new(fake.clone(), store);
    let module = Arc::new(OrchestrationModule::with_engine(engine));
    let mut registry = Registry::new();
    registry.add_module(module)?;
    Ok((registry, fake))
}

async fn call(registry: &Registry, method: &str, params: Value) -> Result<Value, RpcError> {
    let ctx = CallContext::local("test-rt", EventBus::new());
    registry.call(ctx, method, params).await
}

async fn call_err(
    registry: &Registry,
    method: &str,
    params: Value,
) -> Result<RpcError, Box<dyn std::error::Error>> {
    match call(registry, method, params).await {
        Ok(val) => Err(format!("expected {method} to fail, got {val}").into()),
        Err(err) => Ok(err),
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
async fn additional_methods_and_so_error_data_preserved() -> TestResult {
    let (reg, fake) = setup_fake()?;
    call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "more" }),
    )
    .await?;

    let t1 = call(
        &reg,
        "orchestration.task-create",
        json!({ "spec": "Gated" }),
    )
    .await?;
    let t1_id = opt(t1.get("id").and_then(Value::as_str), "t1 id")?.to_string();

    let gate = call(
        &reg,
        "orchestration.gate-create",
        json!({ "task": t1_id, "question": "Proceed?", "options": "yes,no" }),
    )
    .await?;
    let gate_id = opt(gate.get("id").and_then(Value::as_str), "gate id")?.to_string();

    let conv_stuck = call(&reg, "orchestration.convergence", json!({})).await?;
    assert_eq!(
        conv_stuck.get("state").and_then(Value::as_str),
        Some("stuck")
    );

    call(
        &reg,
        "orchestration.gate-resolve",
        json!({ "id": gate_id, "resolution": "yes" }),
    )
    .await?;

    let receipt: DispatchReceipt = serde_json::from_value(
        call(&reg, "orchestration.worker-start", json!({ "task": t1_id })).await?,
    )?;
    let mut info = run_info(&receipt.so_run_id, SoRunState::PendingReview);
    info.branch = Some("so/t1".to_string());
    fake.set_run(info);

    let review = call(
        &reg,
        "orchestration.review",
        json!({ "dispatch": receipt.dispatch_id }),
    )
    .await?;
    assert_eq!(
        review.get("state").and_then(Value::as_str),
        Some("pending_review")
    );

    call(
        &reg,
        "orchestration.reject",
        json!({ "task": t1_id, "feedback": "Add tests" }),
    )
    .await?;

    fake.push_accept_result(Ok(SoAcceptOutcome {
        merged: true,
        branch: Some("so/t1".to_string()),
        merge_command: None,
        note: None,
    }));
    let accepted = call(
        &reg,
        "orchestration.accept",
        json!({ "task": t1_id, "merge": "true" }),
    )
    .await?;
    assert_eq!(accepted.get("merged").and_then(Value::as_bool), Some(true));

    // Depth-limit error preserves data.code = "so_error" and data.soCode = -32001.
    fake.push_spawn_error(Some(SO_DEPTH_LIMIT), "depth limit reached");
    let so_err = call_err(
        &reg,
        "orchestration.worker-start",
        json!({ "spec": "too deep" }),
    )
    .await?;
    assert_eq!(so_err.domain_code(), Some("so_error"));
    assert_eq!(
        so_err
            .data
            .as_ref()
            .and_then(|d| d.get("soCode"))
            .and_then(Value::as_i64),
        Some(SO_DEPTH_LIMIT)
    );

    // Task cancel & reconcile.
    let rec = call(&reg, "orchestration.reconcile", json!({})).await?;
    assert!(rec.get("settled").is_some());

    let t2 = call(
        &reg,
        "orchestration.task-create",
        json!({ "spec": "cancel me" }),
    )
    .await?;
    let t2_id = opt(t2.get("id").and_then(Value::as_str), "t2 id")?.to_string();
    call(&reg, "orchestration.worker-start", json!({ "task": t2_id })).await?;
    let cancelled = call(&reg, "orchestration.task-cancel", json!({ "task": t2_id })).await?;
    assert_eq!(
        cancelled.get("status").and_then(Value::as_str),
        Some("failed")
    );
    assert_eq!(
        cancelled.get("result").and_then(Value::as_str),
        Some("cancelled")
    );

    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
fn real_backend_reports_clear_error_when_so_unreachable() -> TestResult {
    if std::env::var_os("SORCAR_TEST_SO_UNREACHABLE_CHILD").is_some() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        return rt.block_on(async {
            // 1. Fresh lazy module does not create sorcar.db until first call.
            let lazy_dir = tempfile::tempdir()?;
            let lazy_mod = Arc::new(OrchestrationModule::new(lazy_dir.path().to_path_buf()));
            assert!(!db_path(lazy_dir.path()).exists());
            let mut lazy_reg = Registry::new();
            lazy_reg.add_module(Arc::clone(&lazy_mod) as Arc<dyn RpcModule>)?;
            let run = call(
                &lazy_reg,
                "orchestration.run-create",
                json!({ "objective": "lazy" }),
            )
            .await?;
            assert!(run.get("id").is_some());
            assert!(db_path(lazy_dir.path()).exists());

            // 2. Pre-seeded live dispatch triggers background reconcile error recorded in status().
            let dir = tempfile::tempdir()?;
            let profile_dir = dir.path().to_path_buf();
            {
                let store = Store::open(db_path(&profile_dir))?;
                let orch_store = OrchStore::new(store.conn());
                orch_store.insert_run(&sorcar_orchestration::model::Run {
                    id: "run_seed".into(),
                    objective: "seed".into(),
                    coordinator: "human".into(),
                    status: sorcar_orchestration::model::RunStatus::Active,
                    so_session_id: None,
                    cwd: None,
                    created_at: 1,
                })?;
                orch_store.insert_task(&sorcar_orchestration::model::Task {
                    id: "task_seed".into(),
                    run_id: "run_seed".into(),
                    title: "seed".into(),
                    spec: "seed".into(),
                    display_name: None,
                    status: TaskStatus::Dispatched,
                    deps: Vec::new(),
                    parent: None,
                    result: None,
                    note: None,
                    attempt_series: 0,
                    created_at: 1,
                    updated_at: 1,
                })?;
                orch_store.insert_dispatch(&Dispatch {
                    id: "ctx_seed".into(),
                    task_id: "task_seed".into(),
                    run_id: "run_seed".into(),
                    so_run_id: "so_missing".into(),
                    so_session_id: None,
                    status: DispatchStatus::Dispatched,
                    so_state: "running".into(),
                    attempt: 1,
                    harness: None,
                    account: None,
                    model: None,
                    worktree_mode: WorktreeMode::New,
                    cwd: None,
                    worktree: None,
                    branch: None,
                    warnings: Vec::new(),
                    review: false,
                    checks: Vec::new(),
                    review_blocked: false,
                    failed_checks: Vec::new(),
                    check_results: Vec::new(),
                    result: None,
                    created_at: 1,
                    finished_at: None,
                })?;
            }

            let module = Arc::new(OrchestrationModule::new(profile_dir));
            let mut reg = Registry::new();
            reg.add_module(Arc::clone(&module) as Arc<dyn RpcModule>)?;

            let err = call_err(
                &reg,
                "orchestration.worker-start",
                json!({ "spec": "needs SO" }),
            )
            .await?;
            assert_eq!(err.code, ErrorCode::Unavailable.rpc_code());
            assert_eq!(err.domain_code(), Some("so_error"));
            assert!(!err.message.trim().is_empty());

            wait_until_async("background reconcile", || async {
                module
                    .status()
                    .and_then(|status| status.get("reconciling").and_then(Value::as_bool))
                    == Some(false)
            })
            .await;
            let status = opt(module.status(), "module status")?;
            assert!(
                status
                    .get("lastReconcileError")
                    .and_then(Value::as_str)
                    .is_some_and(|m| !m.is_empty()),
                "expected lastReconcileError in status: {status}"
            );
            Ok(())
        });
    }

    let dir = tempfile::tempdir()?;
    #[cfg(unix)]
    let missing_sock = dir.path().join("missing.sock");
    #[cfg(windows)]
    let missing_sock = format!(r"\\.\pipe\sorcar-orchestration-test-{}", std::process::id());
    let exe = std::env::current_exe()?;
    let out = std::process::Command::new(exe)
        .arg("--exact")
        .arg("real_backend_reports_clear_error_when_so_unreachable")
        .env("SORCAR_TEST_SO_UNREACHABLE_CHILD", "1")
        .env("SO_SOCKET", &missing_sock)
        .env("SO_CONFIG_DIR", dir.path())
        .output()?;
    assert!(
        out.status.success(),
        "child failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

#[tokio::test]
async fn orch_board_rpc_returns_columns_for_newest_run() -> TestResult {
    let (reg, _fake) = setup_fake()?;
    call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "board" }),
    )
    .await?;
    call(
        &reg,
        "orchestration.task-create",
        json!({ "spec": "First" }),
    )
    .await?;
    let board = call(&reg, "orchestration.board", json!({})).await?;
    assert_eq!(
        board.pointer("/run/objective").and_then(Value::as_str),
        Some("board")
    );
    let columns = opt(board.get("columns").and_then(Value::as_array), "columns")?;
    assert_eq!(columns.len(), 6);
    Ok(())
}
