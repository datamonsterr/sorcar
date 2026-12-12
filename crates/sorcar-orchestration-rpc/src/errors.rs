//! Mapping between [`OrchError`] and [`RpcError`].

use serde_json::{Map, Value};
use sorcar_orchestration::OrchError;
use sorcar_orchestration::error::codes;
use sorcar_rpc::proto::{ErrorCode, RpcError};

/// Builds an `invalid_argument` RPC error.
pub(crate) fn invalid_argument(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::InvalidArgument, message)
}

/// Converts an orchestration [`OrchError`] into an [`RpcError`], preserving `data.code` as
/// `OrchError.code` and merging any structured `OrchError.data` fields.
pub(crate) fn map_orch_error(err: OrchError) -> RpcError {
    let rpc_code = match err.code {
        codes::INVALID_ARGUMENT => ErrorCode::InvalidArgument,
        codes::NOT_FOUND => ErrorCode::NotFound,
        codes::CONFLICT
        | codes::TASK_NOT_READY
        | codes::CIRCUIT_BROKEN
        | codes::ANSWER_CONFLICT => ErrorCode::Conflict,
        codes::REQUEST_MISMATCH => ErrorCode::RequestMismatch,
        codes::TIMEOUT => ErrorCode::Timeout,
        codes::SO_ERROR => map_so_error_code(err.data.as_ref()),
        codes::STORE => ErrorCode::Internal,
        _ => ErrorCode::Internal,
    };

    let mut map = match err.data {
        Some(Value::Object(m)) => m,
        Some(other) => {
            let mut m = Map::new();
            m.insert("detail".to_string(), other);
            m
        }
        None => Map::new(),
    };
    map.insert("code".to_string(), Value::String(err.code.to_string()));

    RpcError::raw(rpc_code.rpc_code(), err.message, Some(Value::Object(map)))
}

fn map_so_error_code(data: Option<&Value>) -> ErrorCode {
    match data.and_then(|d| d.get("soCode")).and_then(Value::as_i64) {
        None => ErrorCode::Unavailable,
        Some(-32003) => ErrorCode::NotFound,
        Some(-32004) => ErrorCode::Unavailable,
        Some(-32005) => ErrorCode::Timeout,
        Some(_) => ErrorCode::Internal,
    }
}
