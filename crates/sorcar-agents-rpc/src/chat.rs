//! `chat.*` handlers.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use sorcar_agents::service::{ChatService, SendOutcome};
use sorcar_agents::spawn::ChatStartRequest;
use sorcar_rpc::{CallContext, ErrorCode, Registry, RpcError};
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

use crate::errors::{chat_error, invalid_argument, start_failure};
use crate::params::Params;
use crate::route;
use crate::state::{Shared, to_json};

/// `chat.wait` without `timeout-ms`.
const DEFAULT_WAIT_MS: u64 = 300_000;
/// Longest the wait sleeps before it looks at the chat again, in case a change was missed.
const WAIT_TICK: Duration = Duration::from_millis(250);

pub(crate) fn register(reg: &mut Registry, shared: &Arc<Shared>) -> Result<(), RpcError> {
    route(reg, shared, "workers.snapshot", crate::workers::snapshot)?;
    route(reg, shared, "chat.start", start)?;
    route(reg, shared, "chat.list", list)?;
    route(reg, shared, "chat.send", send)?;
    route(reg, shared, "chat.steer", steer)?;
    route(reg, shared, "chat.answer", answer)?;
    route(reg, shared, "chat.decide", decide)?;
    route(reg, shared, "chat.retry", retry)?;
    route(reg, shared, "chat.stop", stop)?;
    route(reg, shared, "chat.delete", delete)?;
    route(reg, shared, "chat.deleteCard", delete_card)?;
    route(reg, shared, "chat.focus", focus)?;
    route(reg, shared, "chat.blur", blur)?;
    route(reg, shared, "chat.unreadWorkspaces", unread_workspaces)?;
    route(reg, shared, "chat.wait", wait)?;
    route(reg, shared, "chat.show", show)?;
    route(reg, shared, "chat.view", view)
}

/// Reads the `chat` param and returns the service next to it.
async fn target<'a>(
    shared: &'a Shared,
    ctx: &CallContext,
    params: Value,
) -> Result<(&'a ChatService, Params, String), RpcError> {
    let p = Params::new(params)?;
    let chat = p.str("chat")?;
    let svc = shared.chats(ctx).await?;
    Ok((svc, p, chat))
}

fn outcome(chat: &str, o: &SendOutcome) -> Value {
    let mut v = match o {
        SendOutcome::Ignored => json!({ "outcome": "ignored" }),
        SendOutcome::Command(c) => json!({ "outcome": "command", "command": c }),
        SendOutcome::Refused(reason) => json!({ "outcome": "refused", "reason": reason }),
        SendOutcome::Queued { card_id } => json!({ "outcome": "queued", "cardId": card_id }),
        SendOutcome::Sent { message_id } => json!({ "outcome": "sent", "messageId": message_id }),
        SendOutcome::NotSent { message_id, error } => {
            json!({ "outcome": "notSent", "messageId": message_id, "error": error })
        }
    };
    v["chatId"] = json!(chat);
    v
}

async fn start(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let p = Params::new(params)?;
    let selector = p.str("workspace").map_err(|_| {
        invalid_argument("a workspace path is required for now (`workspace` is missing)")
    })?;
    let workspace = shared
        .resolver
        .resolve(&selector)
        .map_err(invalid_argument)?;
    let req = ChatStartRequest {
        workspace_path: workspace.to_string_lossy().into_owned(),
        harness: p.opt_str("harness")?,
        model_ref: p.opt_str("model")?,
        account: p.opt_str("account")?,
        prompt: p.opt_str("prompt")?.unwrap_or_default(),
        name: p.opt_str("name")?,
    };
    let svc = shared.chats(&ctx).await?;
    let chat_id = svc.start(req).await.map_err(|f| start_failure(&f))?;
    let view = svc.view(&chat_id).map_err(|e| chat_error(&e))?;
    Ok(json!({ "chatId": chat_id, "view": to_json(&view)? }))
}

async fn list(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let p = Params::new(params)?;
    // History keeps chats of workspaces that may be gone, so a path is used as given.
    let scope = match p.opt_str("workspace")? {
        None => None,
        Some(sel) => Some(match shared.resolver.resolve(&sel) {
            Ok(path) => path.to_string_lossy().into_owned(),
            Err(_) if std::path::Path::new(&sel).is_absolute() => sel,
            Err(msg) => return Err(invalid_argument(msg)),
        }),
    };
    let search = p.opt_str("search")?;
    let svc = shared.chats(&ctx).await?;
    let chats = svc
        .list_async(scope.as_deref(), search.as_deref())
        .await
        .map_err(|e| chat_error(&e))?;
    Ok(json!({ "chats": to_json(&chats)? }))
}

async fn send(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, p, chat) = target(&shared, &ctx, params).await?;
    let text = p.str("text")?;
    let o = svc.send(&chat, &text).await.map_err(|e| chat_error(&e))?;
    Ok(outcome(&chat, &o))
}

async fn steer(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, p, chat) = target(&shared, &ctx, params).await?;
    let text = p.str("text")?;
    let o = svc.steer(&chat, &text).await.map_err(|e| chat_error(&e))?;
    Ok(outcome(&chat, &o))
}

async fn decide(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, p, chat) = target(&shared, &ctx, params).await?;
    let allow = match p.str("decision")?.as_str() {
        "allow" => true,
        "deny" => false,
        _ => return Err(invalid_argument("expected allow or deny")),
    };
    svc.decide(&chat, p.str("requestId")?, allow)
        .await
        .map_err(|e| chat_error(&e))?;
    Ok(Value::Null)
}

async fn answer(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, p, chat) = target(&shared, &ctx, params).await?;
    let text = p.str("text")?;
    let o = svc.answer(&chat, &text).await.map_err(|e| chat_error(&e))?;
    Ok(outcome(&chat, &o))
}

async fn retry(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, p, chat) = target(&shared, &ctx, params).await?;
    let message = p.str("message")?;
    let o = svc
        .retry(&chat, &message)
        .await
        .map_err(|e| chat_error(&e))?;
    Ok(outcome(&chat, &o))
}

async fn stop(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, _, chat) = target(&shared, &ctx, params).await?;
    svc.stop(&chat).await.map_err(|e| chat_error(&e))?;
    Ok(json!({ "chatId": chat, "stopped": true }))
}

async fn delete(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, _, chat) = target(&shared, &ctx, params).await?;
    svc.delete(&chat).await.map_err(|e| chat_error(&e))?;
    Ok(json!({ "chatId": chat, "deleted": true }))
}

async fn delete_card(
    shared: Arc<Shared>,
    ctx: CallContext,
    params: Value,
) -> Result<Value, RpcError> {
    let (svc, p, chat) = target(&shared, &ctx, params).await?;
    let card = p.str("card")?;
    let removed = svc
        .delete_card_async(&chat, &card)
        .await
        .map_err(|e| chat_error(&e))?;
    Ok(json!({ "chatId": chat, "removed": removed }))
}

async fn focus(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, _, chat) = target(&shared, &ctx, params).await?;
    svc.focus_async(&chat).await.map_err(|e| chat_error(&e))?;
    Ok(json!({ "chatId": chat, "focused": true }))
}

async fn blur(shared: Arc<Shared>, ctx: CallContext, _params: Value) -> Result<Value, RpcError> {
    shared.chats(&ctx).await?.blur();
    Ok(json!({ "focused": false }))
}

async fn unread_workspaces(
    shared: Arc<Shared>,
    ctx: CallContext,
    _params: Value,
) -> Result<Value, RpcError> {
    let svc = shared.chats(&ctx).await?;
    Ok(json!({ "workspaces": svc.unread_workspaces() }))
}

async fn view(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, _, chat) = target(&shared, &ctx, params).await?;
    to_json(&svc.view(&chat).map_err(|e| chat_error(&e))?)
}

async fn show(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, _, chat) = target(&shared, &ctx, params).await?;
    let view = svc.view(&chat).map_err(|e| chat_error(&e))?;
    let run_id = svc.run_id(&chat).map_err(|e| chat_error(&e))?;
    Ok(json!({ "chatId": chat, "runId": run_id, "view": to_json(&view)? }))
}

/// Resolves when the chat's turn ends (its status is not working or queued) or on timeout;
/// either way the reply carries the current view.
async fn wait(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let (svc, p, chat) = target(&shared, &ctx, params).await?;
    let ms = match p.opt_u64("timeout-ms")? {
        Some(ms) => ms,
        None => p.opt_u64("timeoutMs")?.unwrap_or(DEFAULT_WAIT_MS),
    };
    let deadline = Instant::now() + Duration::from_millis(ms);
    // Subscribed before the first look, so no change slips between the look and the wait.
    let mut changes = svc.changes();
    loop {
        let view = svc.view(&chat).map_err(|e| chat_error(&e))?;
        let timed_out = Instant::now() >= deadline;
        if !view.status.is_busy() || timed_out {
            return Ok(json!({
                "chatId": chat,
                "timedOut": view.status.is_busy() && timed_out,
                "view": to_json(&view)?,
            }));
        }
        let slice = deadline
            .saturating_duration_since(Instant::now())
            .min(WAIT_TICK);
        tokio::select! {
            () = ctx.cancelled() => {
                return Err(RpcError::new(ErrorCode::Cancelled, "chat.wait cancelled"));
            }
            received = tokio::time::timeout(slice, changes.recv()) => {
                if matches!(received, Ok(Err(RecvError::Closed))) {
                    tokio::time::sleep(slice).await;
                }
            }
        }
    }
}
