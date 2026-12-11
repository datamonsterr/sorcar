//! Workspace selector resolution for `terminal.*` RPC methods.

use std::path::Path;

use serde_json::json;
use sorcar_core::store::Store;
use sorcar_core::{CoreError, ErrorCode as CoreErrorCode, Workspace};
use sorcar_rpc::proto::{ErrorCode, RpcError};

use crate::errors::core_to_rpc;

/// Resolves a workspace selector string (defaulting to `"active"` when omitted).
///
/// Supports everything [`Store::resolve_workspace`] accepts (`id:`, `path:`, `branch:`,
/// `active`, `current` with `cwd`, bare id-or-name) plus `name:<name>`.
///
/// When resolution fails with not found, returns [`ErrorCode::NotFound`] with
/// `data.code = "selector_not_found"`, `suggestions`, and `nextSteps`.
pub(crate) fn resolve_workspace(
    store: &Store,
    raw_selector: Option<&str>,
    cwd: Option<&Path>,
) -> Result<Workspace, RpcError> {
    let raw = raw_selector.unwrap_or("active");
    let trimmed = raw.trim();

    if let Some(rest) = trimmed.strip_prefix("name:") {
        let name = rest.trim();
        if name.is_empty() {
            return Err(core_to_rpc(CoreError::new(
                CoreErrorCode::InvalidArgument,
                "workspace selector 'name:' requires a value",
            )));
        }
        let mut matches: Vec<Workspace> = store
            .list_workspaces(None)
            .map_err(core_to_rpc)?
            .into_iter()
            .filter(|ws| ws.name == name)
            .collect();
        return match matches.len() {
            0 => Err(selector_not_found_error(
                raw,
                trimmed,
                format!("no workspace matched selector 'name:{name}'"),
            )),
            1 => Ok(matches.remove(0)),
            n => Err(core_to_rpc(CoreError::new(
                CoreErrorCode::Ambiguous,
                format!("selector 'name:{name}' matched {n} workspaces"),
            ))),
        };
    }

    match store.resolve_workspace(raw, cwd) {
        Ok(ws) => Ok(ws),
        Err(err) if err.code() == CoreErrorCode::NotFound => {
            Err(selector_not_found_error(raw, trimmed, err.to_string()))
        }
        Err(err) => Err(core_to_rpc(err)),
    }
}

fn selector_not_found_error(raw: &str, trimmed: &str, message: String) -> RpcError {
    let suggestions = build_suggestions(trimmed);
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

fn build_suggestions(trimmed: &str) -> Vec<String> {
    let is_prefixed_or_keyword = trimmed == "active"
        || trimmed == "current"
        || trimmed.starts_with("id:")
        || trimmed.starts_with("path:")
        || trimmed.starts_with("branch:")
        || trimmed.starts_with("name:");

    if is_prefixed_or_keyword || trimmed.is_empty() {
        return Vec::new();
    }

    if Path::new(trimmed).is_absolute() {
        return vec![format!("path:{trimmed}")];
    }

    vec![format!("name:{trimmed}"), format!("branch:{trimmed}")]
}
