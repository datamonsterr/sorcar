//! RPC method registration for [`OrchestrationModule`].

use std::future::Future;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use sorcar_orchestration::OrchError;
use sorcar_orchestration::backend::SoBackend;
use sorcar_orchestration::engine::Orchestrator;
use sorcar_rpc::proto::{ErrorCode, RpcError};
use sorcar_rpc::server::{CallContext, Registry};

use crate::ModuleInner;
use crate::errors::map_orch_error;
use crate::params::{
    as_object, opt_string, parse_accept, parse_ask, parse_check, parse_dispatch_selector,
    parse_gate_create, parse_gate_resolve, parse_inbox, parse_reject, parse_reply,
    parse_run_create, parse_send, parse_task_cancel, parse_task_create, parse_task_list,
    parse_task_update, parse_worker_list, parse_worker_start,
};

fn to_json_value<T: Serialize>(val: T) -> Result<Value, RpcError> {
    serde_json::to_value(val)
        .map_err(|e| RpcError::new(ErrorCode::Internal, format!("failed to encode result: {e}")))
}

fn reg_fn<B, F, Fut, R>(
    registry: &mut Registry,
    inner: &Arc<ModuleInner<B>>,
    method: &str,
    handler: F,
) -> Result<(), RpcError>
where
    B: SoBackend,
    F: Fn(Arc<Orchestrator<B>>, serde_json::Map<String, Value>) -> Fut
        + Clone
        + Send
        + Sync
        + 'static,
    Fut: Future<Output = Result<R, RpcError>> + Send + 'static,
    R: Serialize,
{
    let inner = Arc::clone(inner);
    registry.register(method, move |_ctx: CallContext, params: Value| {
        let inner = Arc::clone(&inner);
        let handler = handler.clone();
        async move {
            let map = as_object(params)?;
            let engine = inner.engine().await?;
            let res = handler(engine, map).await?;
            to_json_value(res)
        }
    })
}

fn engine_res<T>(res: Result<T, OrchError>) -> Result<T, RpcError> {
    res.map_err(map_orch_error)
}

#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
pub(crate) fn register_all<B: SoBackend>(
    registry: &mut Registry,
    inner: &Arc<ModuleInner<B>>,
) -> Result<(), RpcError> {
    reg_fn(
        registry,
        inner,
        "orchestration.run-create",
        |engine, map| async move {
            let input = parse_run_create(&map)?;
            engine_res(engine.run_create(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.task-create",
        |engine, map| async move {
            let input = parse_task_create(&map).await?;
            engine_res(engine.task_create(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.task-list",
        |engine, map| async move {
            let input = parse_task_list(&map)?;
            engine_res(engine.task_list(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.task-update",
        |engine, map| async move {
            let input = parse_task_update(&map).await?;
            engine_res(engine.task_update(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.task-cancel",
        |engine, map| async move {
            let input = parse_task_cancel(&map)?;
            engine_res(engine.task_cancel(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.gate-create",
        |engine, map| async move {
            let input = parse_gate_create(&map)?;
            engine_res(engine.gate_create(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.gate-resolve",
        |engine, map| async move {
            let input = parse_gate_resolve(&map)?;
            engine_res(engine.gate_resolve(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.convergence",
        |engine, map| async move {
            let run = opt_string(&map, "run")?.map(Into::into);
            engine_res(engine.convergence(run).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.board",
        |engine, map| async move {
            let run = opt_string(&map, "run")?.map(Into::into);
            engine_res(engine.board(run).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.worker-start",
        |engine, map| async move {
            let input = parse_worker_start(&map).await?;
            engine_res(engine.worker_start(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.worker-list",
        |engine, map| async move {
            let input = parse_worker_list(&map)?;
            engine_res(engine.worker_list(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.send",
        |engine, map| async move {
            let input = parse_send(&map).await?;
            engine_res(engine.send(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.ask",
        |engine, map| async move {
            let input = parse_ask(&map)?;
            engine_res(engine.ask(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.reply",
        |engine, map| async move {
            let input = parse_reply(&map).await?;
            engine_res(engine.reply(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.check",
        |engine, map| async move {
            let input = parse_check(&map)?;
            engine_res(engine.check(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.inbox",
        |engine, map| async move {
            let input = parse_inbox(&map)?;
            engine_res(engine.inbox(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.review",
        |engine, map| async move {
            let input = parse_dispatch_selector(&map)?;
            engine_res(engine.review(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.accept",
        |engine, map| async move {
            let input = parse_accept(&map)?;
            engine_res(engine.accept(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.reject",
        |engine, map| async move {
            let input = parse_reject(&map)?;
            engine_res(engine.reject(input).await)
        },
    )?;
    reg_fn(
        registry,
        inner,
        "orchestration.reconcile",
        |engine, _map| async move { engine_res(engine.reconcile().await) },
    )
}
