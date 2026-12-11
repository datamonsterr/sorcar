//! Mapping service errors to [`RpcError`]s with domain codes in `data.code`.
//!
//! The integer JSON-RPC code comes from the closest [`ErrorCode`]; `data.code` carries the
//! more specific domain code (`so_unavailable`, `so_unreachable`, `confirmation_mismatch`).

use serde_json::{Map, Value, json};
use so_core::proto::{INVALID_PARAMS, NOT_FOUND, UNAVAILABLE};
use sorcar_agents::accounts::AccountError;
use sorcar_agents::service::ChatError;
use sorcar_agents::spawn::StartFailure;
use sorcar_rpc::{ErrorCode, RpcError};
use sorcar_so::SoError;

/// Domain code: SO is up but has nothing eligible (no account); `openAccounts` is set.
pub const SO_UNAVAILABLE: &str = "so_unavailable";
/// Domain code: the SO daemon could not be reached; the message names the socket.
pub const SO_UNREACHABLE: &str = "so_unreachable";
/// Domain code: the typed confirmation does not match the account name.
pub const CONFIRMATION_MISMATCH: &str = "confirmation_mismatch";

/// An error whose rpc code is `base` and whose `data.code` is `domain`, plus `extra` fields.
pub(crate) fn domain_error(
    base: ErrorCode,
    domain: &str,
    message: impl Into<String>,
    extra: Value,
) -> RpcError {
    let mut data = match extra {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    data.insert("code".into(), Value::String(domain.to_string()));
    RpcError::raw(base.rpc_code(), message, Some(Value::Object(data)))
}

pub(crate) fn invalid_argument(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::InvalidArgument, message)
}

fn rpc_error_with_so_code(code: ErrorCode, message: String, so_code: i64) -> RpcError {
    RpcError::with_data(code, message, json!({ "soCode": so_code }))
}

/// The error of a failed SO call (SO's own message is kept).
pub(crate) fn so_error(err: &SoError) -> RpcError {
    match err {
        SoError::Unreachable { socket, detail } => domain_error(
            ErrorCode::Unavailable,
            SO_UNREACHABLE,
            err.to_string(),
            json!({ "socket": socket, "detail": detail }),
        ),
        SoError::Rpc { code, message } if *code == UNAVAILABLE => domain_error(
            ErrorCode::Unavailable,
            SO_UNAVAILABLE,
            message.clone(),
            json!({ "openAccounts": true, "soCode": code }),
        ),
        SoError::Rpc { code, message } if *code == INVALID_PARAMS => {
            rpc_error_with_so_code(ErrorCode::InvalidArgument, message.clone(), *code)
        }
        SoError::Rpc { code, message } if *code == NOT_FOUND => {
            rpc_error_with_so_code(ErrorCode::NotFound, message.clone(), *code)
        }
        SoError::Rpc { code, message } => {
            rpc_error_with_so_code(ErrorCode::Internal, message.clone(), *code)
        }
        SoError::Disconnected => domain_error(
            ErrorCode::Unavailable,
            SO_UNREACHABLE,
            err.to_string(),
            json!({}),
        ),
        SoError::Timeout => RpcError::new(ErrorCode::Timeout, err.to_string()),
        SoError::Other(_) => RpcError::new(ErrorCode::Internal, err.to_string()),
    }
}

/// The error of a failed chat operation.
pub(crate) fn chat_error(err: &ChatError) -> RpcError {
    match err {
        ChatError::UnknownChat(_) => RpcError::new(ErrorCode::NotFound, err.to_string()),
        ChatError::NoRun | ChatError::NotRetryable(_) => invalid_argument(err.to_string()),
        ChatError::So(e) => so_error(e),
        ChatError::Store(_) => RpcError::new(ErrorCode::Internal, err.to_string()),
    }
}

/// The error of a failed account operation.
pub(crate) fn account_error(err: &AccountError) -> RpcError {
    match err {
        AccountError::InvalidName(_)
        | AccountError::ShadowsCommand(_)
        | AccountError::InvalidDuration => invalid_argument(err.user_message()),
        AccountError::NoFreeName(_) => RpcError::new(ErrorCode::Conflict, err.to_string()),
        AccountError::ConfirmationMismatch { expected } => domain_error(
            ErrorCode::InvalidArgument,
            CONFIRMATION_MISMATCH,
            err.to_string(),
            json!({ "expected": expected }),
        ),
        AccountError::So(e) => so_error(e),
        AccountError::Scan(_) => RpcError::new(ErrorCode::Internal, err.to_string()),
    }
}

/// The error of a chat that failed to start (CHAT-019): SO's own message, an `openAccounts`
/// hint when no account is eligible, the socket path when the daemon is unreachable.
pub(crate) fn start_failure(failure: &StartFailure) -> RpcError {
    if failure.open_accounts {
        return domain_error(
            ErrorCode::Unavailable,
            SO_UNAVAILABLE,
            failure.message.clone(),
            json!({ "openAccounts": true, "soCode": failure.code }),
        );
    }
    match failure.code {
        Some(code) if code == INVALID_PARAMS => {
            rpc_error_with_so_code(ErrorCode::InvalidArgument, failure.message.clone(), code)
        }
        Some(code) if code == NOT_FOUND => {
            rpc_error_with_so_code(ErrorCode::NotFound, failure.message.clone(), code)
        }
        Some(code) => rpc_error_with_so_code(ErrorCode::Internal, failure.message.clone(), code),
        None => {
            let socket = unreachable_socket(&failure.message);
            let domain = if socket.is_some() {
                SO_UNREACHABLE
            } else {
                ErrorCode::Internal.as_str()
            };
            let base = if socket.is_some() {
                ErrorCode::Unavailable
            } else {
                ErrorCode::Internal
            };
            domain_error(
                base,
                domain,
                failure.message.clone(),
                json!({ "socket": socket }),
            )
        }
    }
}

/// The socket path of `sorcar_agents::spawn::start_failure_unreachable`'s message.
fn unreachable_socket(message: &str) -> Option<String> {
    let rest = message.strip_prefix("SO is unreachable")?;
    let start = rest.rfind("(socket ")? + "(socket ".len();
    rest[start..].strip_suffix(')').map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_019_unavailable_start_failure_carries_so_message_and_hint() {
        let f = StartFailure {
            message: "no eligible account".into(),
            code: Some(UNAVAILABLE),
            open_accounts: true,
        };
        let e = start_failure(&f);
        assert_eq!(e.domain_code(), Some(SO_UNAVAILABLE));
        assert_eq!(e.message, "no eligible account");
        assert_eq!(
            e.data.as_ref().and_then(|d| d["openAccounts"].as_bool()),
            Some(true)
        );
    }

    #[test]
    fn chat_019_unreachable_start_failure_names_the_socket() {
        let f = sorcar_agents::spawn::start_failure_unreachable("/run/so.sock");
        let e = start_failure(&f);
        assert_eq!(e.domain_code(), Some(SO_UNREACHABLE));
        assert_eq!(
            e.data.as_ref().and_then(|d| d["socket"].as_str()),
            Some("/run/so.sock")
        );
    }
}
