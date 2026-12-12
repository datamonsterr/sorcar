//! Error mapping and JSON parameter extraction helpers.

use std::path::PathBuf;

use serde_json::{Map, Value, json};
use sorcar_core::{CoreError, ErrorCode as CoreErrorCode};
use sorcar_git::GitError;
use sorcar_rpc::proto::{ErrorCode, RpcError};

/// Maps a [`CoreError`] into a JSON-RPC [`RpcError`].
pub(crate) fn core_to_rpc(err: CoreError) -> RpcError {
    let msg = err.to_string();
    match err.code() {
        CoreErrorCode::InvalidArgument => RpcError::new(ErrorCode::InvalidArgument, msg),
        CoreErrorCode::NotFound => RpcError::new(ErrorCode::NotFound, msg),
        CoreErrorCode::Ambiguous => RpcError::raw(
            ErrorCode::Conflict.rpc_code(),
            msg,
            Some(json!({ "code": "ambiguous" })),
        ),
        CoreErrorCode::Conflict => RpcError::new(ErrorCode::Conflict, msg),
        CoreErrorCode::Git | CoreErrorCode::Store | CoreErrorCode::Io => {
            RpcError::new(ErrorCode::Internal, msg)
        }
    }
}

/// Maps a [`GitError`] into a JSON-RPC [`RpcError`].
pub(crate) fn git_to_rpc(err: GitError) -> RpcError {
    core_to_rpc(CoreError::from(err))
}

/// Builds an [`ErrorCode::InvalidParams`] error.
pub(crate) fn invalid_params(msg: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::InvalidParams, msg)
}

/// Extracts a JSON object from `params`, treating `null` as an empty object.
pub(crate) fn params_object(params: &Value) -> Result<Map<String, Value>, RpcError> {
    match params {
        Value::Object(map) => Ok(map.clone()),
        Value::Null => Ok(Map::new()),
        _ => Err(invalid_params("params must be a JSON object")),
    }
}

/// Extracts an optional string parameter from `map`.
pub(crate) fn opt_str<'a>(
    map: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, RpcError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(invalid_params(format!("'{key}' must be a string"))),
    }
}

/// Extracts a required string parameter from `map`.
pub(crate) fn require_str<'a>(map: &'a Map<String, Value>, key: &str) -> Result<&'a str, RpcError> {
    opt_str(map, key)?.ok_or_else(|| invalid_params(format!("missing required parameter '{key}'")))
}

/// Extracts an optional boolean parameter from `map`.
pub(crate) fn opt_bool(map: &Map<String, Value>, key: &str) -> Result<Option<bool>, RpcError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(invalid_params(format!("'{key}' must be a boolean"))),
    }
}

/// Extracts an optional `cwd` path parameter from `map`.
pub(crate) fn opt_cwd(map: &Map<String, Value>) -> Result<Option<PathBuf>, RpcError> {
    opt_str(map, "cwd").map(|opt| opt.map(PathBuf::from))
}
