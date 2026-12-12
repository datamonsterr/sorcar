//! Workspace selector resolution with CLI/RPC error formatting (CLI-009).

use std::path::Path;

use serde_json::json;
use sorcar_core::store::Store;
use sorcar_core::{ErrorCode as CoreErrorCode, Workspace, selector_suggestions};
use sorcar_rpc::proto::{ErrorCode, RpcError};

use crate::errors::core_to_rpc;

/// Resolves a workspace selector string (defaulting to `"active"` when omitted).
///
/// Delegates to [`Store::resolve_workspace`] and maps [`CoreErrorCode::NotFound`] into
/// [`ErrorCode::NotFound`] with `data.code = "selector_not_found"`, `suggestions`, and
/// `nextSteps` (CLI-009).
pub(crate) fn resolve_workspace(
    store: &Store,
    raw_selector: Option<&str>,
    cwd: Option<&Path>,
) -> Result<Workspace, RpcError> {
    let raw = raw_selector.unwrap_or("active");
    match store.resolve_workspace(raw, cwd) {
        Ok(ws) => Ok(ws),
        Err(err) if err.code() == CoreErrorCode::NotFound => {
            Err(selector_not_found_error(raw, err.to_string()))
        }
        Err(err) => Err(core_to_rpc(err)),
    }
}

fn selector_not_found_error(raw: &str, message: String) -> RpcError {
    let suggestions = selector_suggestions(raw);
    let mut next_steps = vec!["Run `sorcar workspace list` to see workspaces.".to_string()];
    for suggestion in &suggestions {
        next_steps.push(format!("Try --workspace {suggestion}"));
    }

    RpcError::raw(
        ErrorCode::NotFound.rpc_code(),
        message,
        Some(json!({
            "code": "selector_not_found",
            "selector": raw,
            "suggestions": suggestions,
            "nextSteps": next_steps,
        })),
    )
}
