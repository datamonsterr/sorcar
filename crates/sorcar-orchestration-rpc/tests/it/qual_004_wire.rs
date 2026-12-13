//! QUAL-004 golden JSON-RPC payloads, captured through the registered handlers.

use std::sync::Arc;

use serde_json::Value;
use sorcar_core::store::Store;
use sorcar_orchestration::backend::{SoRunState, SpawnReceipt};
use sorcar_orchestration::engine::Orchestrator;
use sorcar_orchestration::fake::{FakeBackend, run_info};
use sorcar_orchestration::store::OrchStore;
use sorcar_orchestration_rpc::OrchestrationModule;
use sorcar_rpc::server::{CallContext, EventBus, Registry};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const RUN: &str = r#"{
    "id":"run-1","objective":"ship","coordinator":"human","status":"active",
    "soSessionId":"session-1","cwd":null,"createdAt":1
}"#;
const TASK: &str = r#"{
    "id":"task-1","runId":"run-1","title":"Build","spec":"Build",
    "displayName":null,"status":"ready","deps":[],"parent":null,"result":null,
    "note":null,"attemptSeries":0,"createdAt":1,"updatedAt":1
}"#;
const DISPATCH: &str = r#"{
    "id":"dispatch-1","taskId":"task-1","runId":"run-1","soRunId":"so-1",
    "soSessionId":"session-1","status":"dispatched","soState":"running","attempt":1,
    "harness":null,"account":null,"model":null,"worktreeMode":"current","cwd":null,
    "worktree":null,"branch":null,"warnings":[],"review":false,"checks":[],
    "reviewBlocked":false,"failedChecks":[],"checkResults":[],"result":null,
    "createdAt":1,"finishedAt":null
}"#;
const GATE: &str = r#"{
    "id":"gate-1","runId":"run-1","taskId":"task-1","question":"Proceed?",
    "options":["yes"],"status":"pending","resolution":null,"createdAt":1
}"#;
const QUESTION: &str = r#"{
    "id":"message-1","seq":1,"runId":"run-1","from":"dispatch:dispatch-1",
    "to":"coordinator","msgType":"question","subject":"Choose","body":"Choose",
    "priority":"normal","taskId":"task-1","dispatchId":"dispatch-1","soRunId":"so-1",
    "options":["yes"],"threadId":null,"payload":null,"read":false,"answered":false,"createdAt":1
}"#;
const ANSWER: &str = r#"{
    "id":"message-2","seq":2,"runId":"run-1","from":"dispatch:dispatch-1",
    "to":"coordinator","msgType":"answer","subject":"Choose","body":"yes",
    "priority":"normal","taskId":"task-1","dispatchId":"dispatch-1","soRunId":"so-1",
    "options":[],"threadId":"message-1","payload":null,"read":false,"answered":false,"createdAt":1
}"#;

fn registry(seed: impl FnOnce(&OrchStore<'_>) -> TestResult) -> TestResult<Registry> {
    let store = Store::open_in_memory()?;
    let fixture = OrchStore::new(store.conn());
    fixture.insert_run(&serde_json::from_str(RUN)?)?;
    fixture.insert_task(&serde_json::from_str(TASK)?)?;
    seed(&fixture)?;

    let backend = FakeBackend::new();
    backend.set_run(run_info("so-1", SoRunState::Running));
    backend.push_spawn_result(Ok(SpawnReceipt {
        run_id: "so-2".into(),
        state: SoRunState::Running,
        warnings: Vec::new(),
    }));
    let mut registry = Registry::new();
    registry.add_module(Arc::new(OrchestrationModule::with_engine(
        Orchestrator::new(backend, store),
    )))?;
    Ok(registry)
}

fn worker(store: &OrchStore<'_>) -> TestResult {
    store.insert_dispatch(&serde_json::from_str(DISPATCH)?)?;
    Ok(())
}

fn question(store: &OrchStore<'_>) -> TestResult {
    worker(store)?;
    store.insert_message(&serde_json::from_str(QUESTION)?)?;
    Ok(())
}

async fn call(registry: Registry, method: &str, params: &str) -> TestResult<Value> {
    Ok(registry
        .call(
            CallContext::local("qual-004", EventBus::new()),
            &format!("orchestration.{method}"),
            serde_json::from_str(params)?,
        )
        .await?)
}

fn assert_wire(actual: &Value, expected: &str) -> TestResult {
    let serialized = serde_json::to_string(actual)?;
    assert_eq!(
        serde_json::from_str::<Value>(&serialized)?,
        serde_json::from_str::<Value>(expected)?
    );
    Ok(())
}

fn fix_generated_id(result: &mut Value, field: &str, prefix: &str, fixed: &str) -> TestResult {
    let id = result[field].as_str().ok_or("expected a string ID")?;
    let suffix = id
        .strip_prefix(prefix)
        .ok_or("missing generated ID prefix")?;
    assert_eq!(suffix.len(), 32);
    assert!(suffix.bytes().all(|b| b.is_ascii_hexdigit()));
    result[field] = fixed.into();
    Ok(())
}

fn fix_timestamp(result: &mut Value, field: &str) {
    assert!(result[field].as_i64().is_some_and(|value| value > 0));
    result[field] = 1.into();
}

#[tokio::test]
async fn qual_004_golden_orchestration_run_create() -> TestResult {
    let mut actual = call(
        registry(|_| Ok(()))?,
        "run-create",
        r#"{"objective":"new"}"#,
    )
    .await?;
    fix_generated_id(&mut actual, "id", "run_", "run-2")?;
    fix_timestamp(&mut actual, "createdAt");
    assert_wire(
        &actual,
        r#"{
        "id":"run-2","objective":"new","coordinator":"human","status":"active",
        "soSessionId":null,"cwd":null,"createdAt":1
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_task_create() -> TestResult {
    let mut actual = call(
        registry(|_| Ok(()))?,
        "task-create",
        r#"{"run":"run-1","spec":"Follow up","deps":["task-1"],"parent":"task-1"}"#,
    )
    .await?;
    fix_generated_id(&mut actual, "id", "task_", "task-2")?;
    fix_timestamp(&mut actual, "createdAt");
    fix_timestamp(&mut actual, "updatedAt");
    assert_wire(
        &actual,
        r#"{
        "id":"task-2","runId":"run-1","title":"Follow up","spec":"Follow up",
        "displayName":null,"status":"pending","deps":["task-1"],"parent":"task-1",
        "result":null,"note":null,"attemptSeries":0,"createdAt":1,"updatedAt":1
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_task_list() -> TestResult {
    let actual = call(registry(worker)?, "task-list", r#"{"run":"run-1"}"#).await?;
    assert_wire(
        &actual,
        r#"[{
        "id":"task-1","runId":"run-1","title":"Build","spec":"Build",
        "displayName":null,"status":"ready","deps":[],"parent":null,"result":null,
        "note":null,"attemptSeries":0,"createdAt":1,"updatedAt":1,
        "display":"ready","row":"task-1 [ready] Build","dispatchId":"dispatch-1",
        "branch":null,"checkResults":[],"failedChecks":[]
    }]"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_task_update() -> TestResult {
    let mut actual = call(
        registry(|_| Ok(()))?,
        "task-update",
        r#"{"run":"run-1","id":"task-1","note":"in progress"}"#,
    )
    .await?;
    fix_timestamp(&mut actual, "updatedAt");
    assert_wire(
        &actual,
        r#"{
        "id":"task-1","runId":"run-1","title":"Build","spec":"Build",
        "displayName":null,"status":"ready","deps":[],"parent":null,"result":null,
        "note":"in progress","attemptSeries":0,"createdAt":1,"updatedAt":1
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_task_cancel() -> TestResult {
    let mut actual = call(
        registry(worker)?,
        "task-cancel",
        r#"{"run":"run-1","task":"task-1"}"#,
    )
    .await?;
    fix_timestamp(&mut actual, "updatedAt");
    assert_wire(
        &actual,
        r#"{
        "id":"task-1","runId":"run-1","title":"Build","spec":"Build",
        "displayName":null,"status":"failed","deps":[],"parent":null,"result":"cancelled",
        "note":null,"attemptSeries":0,"createdAt":1,"updatedAt":1
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_gate_create() -> TestResult {
    let mut actual = call(
        registry(|_| Ok(()))?,
        "gate-create",
        r#"{"task":"task-1","question":"Proceed?","options":["yes"]}"#,
    )
    .await?;
    fix_generated_id(&mut actual, "id", "gate_", "gate-1")?;
    fix_timestamp(&mut actual, "createdAt");
    assert_wire(&actual, GATE)
}

#[tokio::test]
async fn qual_004_golden_orchestration_gate_resolve() -> TestResult {
    let reg = registry(|store| {
        store.insert_gate(&serde_json::from_str(GATE)?)?;
        Ok(())
    })?;
    let actual = call(reg, "gate-resolve", r#"{"id":"gate-1","resolution":"yes"}"#).await?;
    assert_wire(
        &actual,
        r#"{
        "id":"gate-1","runId":"run-1","taskId":"task-1","question":"Proceed?",
        "options":["yes"],"status":"resolved","resolution":"yes","createdAt":1
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_convergence() -> TestResult {
    let actual = call(registry(|_| Ok(()))?, "convergence", r#"{"run":"run-1"}"#).await?;
    assert_wire(&actual, r#"{"state":"in_progress","message":null}"#)
}

#[tokio::test]
async fn qual_004_golden_orchestration_board() -> TestResult {
    let actual = call(registry(question)?, "board", r#"{"run":"run-1"}"#).await?;
    assert_wire(
        &actual,
        r#"{
        "run":{"id":"run-1","objective":"ship","coordinator":"human","status":"active",
            "convergence":{"state":"in_progress","message":null}},
        "columns":[
            {"status":"pending","title":"Pending","cards":[]},
            {"status":"ready","title":"Ready","cards":[{
                "taskId":"task-1","title":"Build","status":"ready","display":"waiting","deps":[],
                "liveDispatch":{"id":"dispatch-1","soRunId":"so-1","soState":"running",
                    "harness":null,"account":null,"model":null,"branch":null,"worktree":null},
                "badges":[{"kind":"questionWaiting"},{"kind":"attempt","attempt":1,"limit":3}],
                "note":null
            }]},
            {"status":"blocked","title":"Blocked","cards":[]},
            {"status":"dispatched","title":"In Progress","cards":[]},
            {"status":"completed","title":"Completed","cards":[]},
            {"status":"failed","title":"Failed","cards":[]}
        ],
        "inbox":{"unreadCount":1,"unreadHighPriorityCount":0,"oldestUnreadSubjects":["Choose"]}
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_worker_start() -> TestResult {
    let mut actual = call(
        registry(|_| Ok(()))?,
        "worker-start",
        r#"{"run":"run-1","task":"task-1","requestId":"request-1"}"#,
    )
    .await?;
    fix_generated_id(&mut actual, "dispatchId", "ctx_", "dispatch-2")?;
    assert_wire(
        &actual,
        r#"{
        "dispatchId":"dispatch-2","taskId":"task-1","soRunId":"so-2","warnings":[]
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_worker_list() -> TestResult {
    let actual = call(registry(worker)?, "worker-list", r#"{"run":"run-1"}"#).await?;
    assert_wire(
        &actual,
        r#"[{
        "id":"dispatch-1","taskId":"task-1","runId":"run-1","soRunId":"so-1",
        "soSessionId":"session-1","status":"dispatched","soState":"running","attempt":1,
        "harness":null,"account":null,"model":null,"worktreeMode":"current","cwd":null,
        "worktree":null,"branch":null,"warnings":[],"review":false,"checks":[],
        "reviewBlocked":false,"failedChecks":[],"checkResults":[],"result":null,
        "createdAt":1,"finishedAt":null
    }]"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_send() -> TestResult {
    let mut actual = call(
        registry(worker)?,
        "send",
        r#"{"run":"run-1","to":"dispatch:dispatch-1","subject":"Update","requestId":"request-1"}"#,
    )
    .await?;
    fix_generated_id(&mut actual, "messageId", "msg_", "message-1")?;
    assert_wire(
        &actual,
        r#"{
        "messageId":"message-1","deliveries":[{"dispatchId":"dispatch-1","soRunId":"so-1",
        "resumed":false}],"duplicate":false
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_ask() -> TestResult {
    let mut actual = call(
        registry(worker)?,
        "ask",
        r#"{"run":"run-1","from":"dispatch:dispatch-1","question":"Proceed?"}"#,
    )
    .await?;
    fix_generated_id(&mut actual, "messageId", "msg_", "message-1")?;
    assert_wire(&actual, r#"{"messageId":"message-1","answer":null}"#)
}

#[tokio::test]
async fn qual_004_golden_orchestration_reply() -> TestResult {
    let mut actual = call(
        registry(question)?,
        "reply",
        r#"{"id":"message-1","body":"yes"}"#,
    )
    .await?;
    fix_generated_id(&mut actual, "messageId", "msg_", "message-2")?;
    assert_wire(
        &actual,
        r#"{
        "messageId":"message-2","questionId":"message-1","deliveredAs":"answer","resumed":false
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_check() -> TestResult {
    let actual = call(
        registry(question)?,
        "check",
        r#"{"run":"run-1","peek":true}"#,
    )
    .await?;
    assert_wire(
        &actual,
        r#"{
        "messages":[{
            "id":"message-1","seq":1,"runId":"run-1","from":"dispatch:dispatch-1",
            "to":"coordinator","msgType":"question","subject":"Choose","body":"Choose",
            "priority":"normal","taskId":"task-1","dispatchId":"dispatch-1","soRunId":"so-1",
            "options":["yes"],"threadId":null,"payload":null,"read":false,"answered":false,"createdAt":1
        }],
        "text":"message-1 [question] from dispatch:dispatch-1: Choose"
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_inbox() -> TestResult {
    let reg = registry(|store| {
        question(store)?;
        store.insert_message(&serde_json::from_str(ANSWER)?)?;
        Ok(())
    })?;
    let actual = call(reg, "inbox", r#"{"run":"run-1","limit":1}"#).await?;
    assert_wire(
        &actual,
        r#"[{
        "id":"message-2","seq":2,"runId":"run-1","from":"dispatch:dispatch-1",
        "to":"coordinator","msgType":"answer","subject":"Choose","body":"yes","priority":"normal",
        "taskId":"task-1","dispatchId":"dispatch-1","soRunId":"so-1","options":[],
        "threadId":"message-1","payload":null,"read":false,"answered":false,"createdAt":1
    }]"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_review() -> TestResult {
    let actual = call(
        registry(worker)?,
        "review",
        r#"{"run":"run-1","dispatchId":"dispatch-1"}"#,
    )
    .await?;
    assert_wire(
        &actual,
        r#"{
        "dispatchId":"dispatch-1","taskId":"task-1","soRunId":"so-1","state":"running",
        "base":"","branch":"","stat":"","files":[],"truncated":false,"notice":null,
        "actions":[],"worktree":null,"checks":[],"failedChecks":[],"error":null
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_accept() -> TestResult {
    let actual = call(
        registry(worker)?,
        "accept",
        r#"{"run":"run-1","taskId":"task-1"}"#,
    )
    .await?;
    assert_wire(
        &actual,
        r#"{
        "dispatchId":"dispatch-1","taskId":"task-1","merged":false,"branch":null,
        "mergeCommand":null,"note":null
    }"#,
    )
}

#[tokio::test]
async fn qual_004_golden_orchestration_reject() -> TestResult {
    let actual = call(
        registry(worker)?,
        "reject",
        r#"{"run":"run-1","dispatch":"dispatch-1","feedback":"Try again"}"#,
    )
    .await?;
    assert_wire(&actual, DISPATCH)
}

#[tokio::test]
async fn qual_004_golden_orchestration_reconcile() -> TestResult {
    let actual = call(registry(worker)?, "reconcile", "{}").await?;
    assert_wire(&actual, r#"{"settled":[],"lost":[],"live":["dispatch-1"]}"#)
}
