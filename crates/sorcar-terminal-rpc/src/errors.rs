//! Error mapping and JSON parameter extraction helpers.

use std::path::PathBuf;

use serde_json::{Map, Value, json};
use sorcar_core::{CoreError, ErrorCode as CoreErrorCode};
use sorcar_rpc::proto::{ErrorCode, RpcError};
use sorcar_terminal::client::ClientError;
use sorcar_terminal::protocol::ErrorCode as PtydErrorCode;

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

/// Maps a [`ClientError`] from `sorcar-ptyd` into a JSON-RPC [`RpcError`].
pub(crate) fn client_to_rpc(err: ClientError) -> RpcError {
    match err {
        ClientError::Daemon(body) => match body.code {
            PtydErrorCode::NotFound | PtydErrorCode::Closed => {
                RpcError::new(ErrorCode::NotFound, body.message)
            }
            PtydErrorCode::Exited | PtydErrorCode::AlreadyExists => {
                RpcError::new(ErrorCode::Conflict, body.message)
            }
            PtydErrorCode::InvalidRequest => RpcError::new(ErrorCode::InvalidParams, body.message),
            PtydErrorCode::SpawnFailed | PtydErrorCode::Internal => {
                RpcError::new(ErrorCode::Internal, body.message)
            }
        },
        ClientError::Disconnected | ClientError::Io(_) => {
            RpcError::new(ErrorCode::Unavailable, err.to_string())
        }
        ClientError::Protocol(msg) => RpcError::new(ErrorCode::Internal, msg),
    }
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
        Some(Value::String(s)) if s == "true" => Ok(Some(true)),
        Some(Value::String(s)) if s == "false" => Ok(Some(false)),
        Some(_) => Err(invalid_params(format!("'{key}' must be a boolean"))),
    }
}

/// Extracts an optional `u64` parameter from `map`, accepting numbers or numeric strings.
pub(crate) fn opt_u64(map: &Map<String, Value>, key: &str) -> Result<Option<u64>, RpcError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .map(Some)
            .ok_or_else(|| invalid_params(format!("'{key}' must be a non-negative integer"))),
        Some(Value::String(s)) => s
            .trim()
            .parse::<u64>()
            .map(Some)
            .map_err(|_| invalid_params(format!("'{key}' must be a non-negative integer"))),
        Some(_) => Err(invalid_params(format!(
            "'{key}' must be a non-negative integer"
        ))),
    }
}

/// Extracts an optional `usize` parameter from `map`, accepting numbers or numeric strings.
pub(crate) fn opt_usize(map: &Map<String, Value>, key: &str) -> Result<Option<usize>, RpcError> {
    opt_u64(map, key)?
        .map(|n| {
            usize::try_from(n)
                .map_err(|_| invalid_params(format!("'{key}' is too large for usize")))
        })
        .transpose()
}

/// Extracts a required `u16` parameter from `map`, accepting numbers or numeric strings.
pub(crate) fn require_u16(map: &Map<String, Value>, key: &str) -> Result<u16, RpcError> {
    let val = opt_u64(map, key)?
        .ok_or_else(|| invalid_params(format!("missing required parameter '{key}'")))?;
    u16::try_from(val).map_err(|_| invalid_params(format!("'{key}' must fit in u16")))
}

/// Extracts an optional `cwd` path parameter from `map`.
pub(crate) fn opt_cwd(map: &Map<String, Value>) -> Result<Option<PathBuf>, RpcError> {
    opt_str(map, "cwd").map(|opt| opt.map(PathBuf::from))
}
