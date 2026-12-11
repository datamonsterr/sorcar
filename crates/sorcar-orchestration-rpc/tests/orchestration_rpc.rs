//! Integration tests for [`OrchestrationModule`] over `sorcar-rpc` using `FakeBackend`.

use std::sync::Arc;

use serde_json::{Value, json};
use sorcar_core::store::Store;
use sorcar_orchestration::engine::{DispatchReceipt, Orchestrator};
use sorcar_orchestration::fake::FakeBackend;
use sorcar_orchestration_rpc::OrchestrationModule;
use sorcar_rpc::proto::{ErrorCode, RpcError};
use sorcar_rpc::server::{CallContext, EventBus, Registry};

type TestResult = Result<(), Box<dyn std::error::Error>>;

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
async fn orch_001_run_create_rpc_binds_and_defaults() -> TestResult {
    let (reg, _) = setup_fake()?;

    let run1 = call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "ship A" }),
    )
    .await?;
    let run1_id = opt(run1.get("id").and_then(Value::as_str), "run1 id")?.to_string();

    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let run2 = call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "ship B", "from": "coord-1" }),
    )
    .await?;
    let run2_id = opt(run2.get("id").and_then(Value::as_str), "run2 id")?.to_string();
    assert_eq!(
        run2.get("coordinator").and_then(Value::as_str),
        Some("coord-1")
    );

    let task = call(
        &reg,
        "orchestration.task-create",
        json!({ "spec": "Build B", "ignoredFlag": "ignored" }),
    )
    .await?;
    assert_eq!(
        task.get("runId").and_then(Value::as_str),
        Some(run2_id.as_str())
    );

    let list_default = call(&reg, "orchestration.task-list", Value::Null).await?;
    let arr_default = opt(list_default.as_array(), "task list array")?;
    assert_eq!(arr_default.len(), 1);

    let list_first = call(&reg, "orchestration.task-list", json!({ "run": run1_id })).await?;
    let arr_first = opt(list_first.as_array(), "task list array")?;
    assert!(arr_first.is_empty());

    Ok(())
}

#[tokio::test]
async fn orch_002_task_create_rpc_parses_deps_flag_string() -> TestResult {
    let (reg, _) = setup_fake()?;
    call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "dag" }),
    )
    .await?;

    let t1 = call(
        &reg,
        "orchestration.task-create",
        json!({ "spec": "First step", "task-title": "First" }),
    )
    .await?;
    let t1_id = opt(t1.get("id").and_then(Value::as_str), "t1 id")?.to_string();
    assert_eq!(t1.get("status").and_then(Value::as_str), Some("ready"));

    let deps_flag = format!(r#"["{t1_id}"]"#);
    let t2 = call(
        &reg,
        "orchestration.task-create",
        json!({
            "spec": "Second step",
            "task-title": "Second",
            "displayName": "Step 2",
            "deps": deps_flag,
        }),
    )
    .await?;
    assert_eq!(t2.get("title").and_then(Value::as_str), Some("Second"));
    assert_eq!(
        t2.get("displayName").and_then(Value::as_str),
        Some("Step 2")
    );
    assert_eq!(t2.get("status").and_then(Value::as_str), Some("pending"));
    assert_eq!(t2.get("deps"), Some(&json!([t1_id])));

    // --spec-file reads from disk; '-' is invalid_argument over RPC.
    let dir = tempfile::tempdir()?;
    let spec_path = dir.path().join("spec.txt");
    std::fs::write(&spec_path, "From file spec")?;
    let t3 = call(
        &reg,
        "orchestration.task-create",
        json!({ "spec-file": spec_path.to_string_lossy() }),
    )
    .await?;
    assert_eq!(
        t3.get("spec").and_then(Value::as_str),
        Some("From file spec")
    );

    let stdin_err = call_err(
        &reg,
        "orchestration.task-create",
        json!({ "spec-file": "-" }),
    )
    .await?;
    assert_eq!(stdin_err.domain_code(), Some("invalid_argument"));

    Ok(())
}

#[tokio::test]
async fn orch_005_worker_start_rpc_pending_task_error_data() -> TestResult {
    let (reg, fake) = setup_fake()?;
    call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "deps" }),
    )
    .await?;

    let a = call(&reg, "orchestration.task-create", json!({ "spec": "A" })).await?;
    let a_id = opt(a.get("id").and_then(Value::as_str), "a id")?.to_string();
    let b = call(
        &reg,
        "orchestration.task-create",
        json!({ "spec": "B", "deps": format!(r#"["{a_id}"]"#) }),
    )
    .await?;
    let b_id = opt(b.get("id").and_then(Value::as_str), "b id")?.to_string();

    let err = call_err(&reg, "orchestration.worker-start", json!({ "task": b_id })).await?;
    assert_eq!(err.code, ErrorCode::Conflict.rpc_code());
    assert_eq!(err.domain_code(), Some("task_not_ready"));
    let data = opt(err.data.as_ref(), "missing error data")?;
    assert_eq!(
        data.get("taskId").and_then(Value::as_str),
        Some(b_id.as_str())
    );
    assert_eq!(data.get("status").and_then(Value::as_str), Some("pending"));
    assert_eq!(data.get("unmetDependencies"), Some(&json!([a_id])));
    assert!(fake.spawns().is_empty());

    // Ready task with CSV checks and retry-request idempotency.
    let first = call(
        &reg,
        "orchestration.worker-start",
        json!({
            "task": a_id,
            "review": "true",
            "checks": "ci, cmd:cargo test",
            "retry-request": "req_start_1"
        }),
    )
    .await?;
    let replay = call(
        &reg,
        "orchestration.worker-start",
        json!({
            "task": a_id,
            "review": true,
            "checks": ["ci", "cmd:cargo test"],
            "retry-request": "req_start_1"
        }),
    )
    .await?;
    assert_eq!(first, replay);
    assert_eq!(fake.spawns().len(), 1);
    assert_eq!(
        fake.spawns()[0].spec.checks,
        vec!["ci".to_string(), "cmd:cargo test".to_string()]
    );

    Ok(())
}

#[tokio::test]
async fn orch_009_send_worker_done_without_outcome_is_invalid_argument() -> TestResult {
    let (reg, _) = setup_fake()?;
    call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "send" }),
    )
    .await?;
    let receipt: DispatchReceipt = serde_json::from_value(
        call(
            &reg,
            "orchestration.worker-start",
            json!({ "spec": "work" }),
        )
        .await?,
    )?;

    let err = call_err(
        &reg,
        "orchestration.send",
        json!({
            "type": "worker_done",
            "from": format!("dispatch:{}", receipt.dispatch_id),
            "subject": "finished",
        }),
    )
    .await?;
    assert_eq!(err.code, ErrorCode::InvalidArgument.rpc_code());
    assert_eq!(err.domain_code(), Some("invalid_argument"));

    let ok = call(
        &reg,
        "orchestration.send",
        json!({
            "type": "worker_done",
            "from": format!("dispatch:{}", receipt.dispatch_id),
            "subject": "finished",
            "outcome": "succeeded",
            "files-modified": "src/a.rs, src/b.rs"
        }),
    )
    .await?;
    assert!(ok.get("messageId").and_then(Value::as_str).is_some());

    let body_stdin_err = call_err(
        &reg,
        "orchestration.send",
        json!({ "subject": "hi", "body-file": "-" }),
    )
    .await?;
    assert_eq!(body_stdin_err.domain_code(), Some("invalid_argument"));

    Ok(())
}

#[tokio::test]
async fn orch_013_ask_timeout_ms_bounds_rpc() -> TestResult {
    let (reg, _) = setup_fake()?;
    call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "ask" }),
    )
    .await?;
    let receipt: DispatchReceipt = serde_json::from_value(
        call(
            &reg,
            "orchestration.worker-start",
            json!({ "spec": "work" }),
        )
        .await?,
    )?;
    let from = format!("dispatch:{}", receipt.dispatch_id);

    for bad in [json!(0), json!("0"), json!(1_800_001), json!("1800001")] {
        let err = call_err(
            &reg,
            "orchestration.ask",
            json!({ "from": from, "question": "q?", "timeout-ms": bad }),
        )
        .await?;
        assert_eq!(err.domain_code(), Some("invalid_argument"));
    }

    // Numeric string within bounds and default wait=false returns immediately.
    let res = call(
        &reg,
        "orchestration.ask",
        json!({
            "from": from,
            "question": "Which DB?",
            "options": "sqlite, postgres",
            "timeout-ms": "1800000"
        }),
    )
    .await?;
    let msg_id = opt(
        res.get("messageId").and_then(Value::as_str),
        "question messageId",
    )?;
    assert_eq!(res.get("answer"), Some(&Value::Null));

    let reply = call(
        &reg,
        "orchestration.reply",
        json!({ "id": msg_id, "body": "sqlite" }),
    )
    .await?;
    assert_eq!(
        reply.get("deliveredAs").and_then(Value::as_str),
        Some("answer")
    );

    Ok(())
}

#[tokio::test]
async fn orch_016_check_peek_switch() -> TestResult {
    let (reg, _) = setup_fake()?;
    call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "mail" }),
    )
    .await?;
    call(
        &reg,
        "orchestration.send",
        json!({ "subject": "msg1", "type": "status" }),
    )
    .await?;
    call(
        &reg,
        "orchestration.send",
        json!({ "subject": "msg2", "type": "escalation" }),
    )
    .await?;

    let peek1 = call(&reg, "orchestration.check", json!({ "peek": true })).await?;
    assert_eq!(
        opt(peek1.get("messages").and_then(Value::as_array), "msgs")?.len(),
        2
    );

    let peek2 = call(
        &reg,
        "orchestration.check",
        json!({ "peek": "true", "types": "escalation" }),
    )
    .await?;
    let esc_msgs = opt(peek2.get("messages").and_then(Value::as_array), "msgs")?;
    assert_eq!(esc_msgs.len(), 1);
    assert_eq!(
        esc_msgs[0].get("subject").and_then(Value::as_str),
        Some("msg2")
    );

    let consumed = call(&reg, "orchestration.check", json!({})).await?;
    assert_eq!(
        opt(consumed.get("messages").and_then(Value::as_array), "msgs")?.len(),
        2
    );

    let empty = call(&reg, "orchestration.check", json!({})).await?;
    assert!(opt(empty.get("messages").and_then(Value::as_array), "msgs")?.is_empty());
    assert_eq!(
        empty.get("text").and_then(Value::as_str),
        Some("No messages.")
    );

    let inbox = call(&reg, "orchestration.inbox", json!({ "limit": "1" })).await?;
    assert_eq!(opt(inbox.as_array(), "inbox array")?.len(), 1);

    Ok(())
}

#[tokio::test]
async fn orch_017_task_update_note_with_status_rejected_rpc() -> TestResult {
    let (reg, _) = setup_fake()?;
    call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "notes" }),
    )
    .await?;
    let task = call(&reg, "orchestration.task-create", json!({ "spec": "work" })).await?;
    let task_id = opt(task.get("id").and_then(Value::as_str), "task id")?.to_string();

    let err = call_err(
        &reg,
        "orchestration.task-update",
        json!({ "id": task_id, "note": "step 2/5", "status": "ready" }),
    )
    .await?;
    assert_eq!(err.domain_code(), Some("invalid_argument"));

    let updated = call(
        &reg,
        "orchestration.task-update",
        json!({ "id": task_id, "note": "step 2/5" }),
    )
    .await?;
    assert_eq!(
        updated.get("note").and_then(Value::as_str),
        Some("step 2/5")
    );

    let dir = tempfile::tempdir()?;
    let note_path = dir.path().join("note.txt");
    std::fs::write(&note_path, "step 3/5")?;
    let from_file = call(
        &reg,
        "orchestration.task-update",
        json!({ "id": task_id, "note-file": note_path.to_string_lossy() }),
    )
    .await?;
    assert_eq!(
        from_file.get("note").and_then(Value::as_str),
        Some("step 3/5")
    );

    let stdin_err = call_err(
        &reg,
        "orchestration.task-update",
        json!({ "id": task_id, "note-file": "-" }),
    )
    .await?;
    assert_eq!(stdin_err.domain_code(), Some("invalid_argument"));

    Ok(())
}

#[tokio::test]
async fn orch_026_worker_list_limit_101_rejected_rpc() -> TestResult {
    let (reg, _) = setup_fake()?;
    call(
        &reg,
        "orchestration.run-create",
        json!({ "objective": "list" }),
    )
    .await?;

    for bad in [json!(101), json!("101"), json!("0")] {
        let err = call_err(&reg, "orchestration.worker-list", json!({ "limit": bad })).await?;
        assert_eq!(err.domain_code(), Some("invalid_argument"));
    }

    let ok = call(&reg, "orchestration.worker-list", json!({ "limit": "20" })).await?;
    assert!(opt(ok.as_array(), "worker list")?.is_empty());

    Ok(())
}
