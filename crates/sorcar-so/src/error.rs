//! Errors of the SO adapter.

use so_core::proto::{INVALID_PARAMS, NOT_FOUND, UNAVAILABLE};
use so_supervisor::ClientError;

/// Anything that can go wrong talking to the SO daemon.
#[derive(Debug, Clone, thiserror::Error)]
pub enum SoError {
    /// The daemon is not running and could not be started (or did not answer `hello` in time).
    #[error("SO daemon unreachable at {socket}: {detail}")]
    Unreachable {
        /// The socket path (Unix) or pipe name (Windows) that was tried.
        socket: String,
        /// What went wrong, e.g. the spawn error or the daemon's startup log tail.
        detail: String,
    },
    /// SO answered with a JSON-RPC error. Keep `code` to branch on it
    /// (see [`SoError::is_unavailable`], [`SoError::is_invalid_params`], [`SoError::is_not_found`]).
    #[error("SO error {code}: {message}")]
    Rpc {
        /// JSON-RPC error code, e.g. `UNAVAILABLE` (-32004).
        code: i64,
        /// Human readable message from SO.
        message: String,
    },
    /// The connection closed while the call was in flight (the daemon went away).
    #[error("connection to the SO daemon closed")]
    Disconnected,
    /// A call or connect did not complete in time.
    #[error("SO call timed out")]
    Timeout,
    /// Any other failure (I/O, malformed JSON, oversized request, bad local config).
    #[error("{0}")]
    Other(String),
}

impl SoError {
    /// Builds an error from SO's JSON-RPC code and message.
    pub fn rpc(code: i64, message: impl Into<String>) -> Self {
        Self::Rpc {
            code,
            message: message.into(),
        }
    }

    /// Returns the daemon's message for an RPC error, or the display text for other errors.
    pub fn into_message(self) -> String {
        match self {
            Self::Rpc { message, .. } => message,
            error => error.to_string(),
        }
    }

    /// SO reported `UNAVAILABLE` (-32004): e.g. no eligible account or harness.
    pub fn is_unavailable(&self) -> bool {
        self.rpc_code() == Some(UNAVAILABLE)
    }

    /// SO reported `INVALID_PARAMS` (-32602).
    pub fn is_invalid_params(&self) -> bool {
        self.rpc_code() == Some(INVALID_PARAMS)
    }

    /// SO reported `NOT_FOUND` (-32003): unknown run or account.
    pub fn is_not_found(&self) -> bool {
        self.rpc_code() == Some(NOT_FOUND)
    }

    /// The JSON-RPC code, when this is an [`SoError::Rpc`].
    pub fn rpc_code(&self) -> Option<i64> {
        match self {
            Self::Rpc { code, .. } => Some(*code),
            _ => None,
        }
    }

    /// Whether the daemon connection is gone (so a retry after reconnecting may help).
    pub fn is_connection_lost(&self) -> bool {
        matches!(self, Self::Disconnected | Self::Unreachable { .. })
    }
}

impl From<ClientError> for SoError {
    /// Maps a call-time [`ClientError`]. Connect-time failures go through
    /// [`SoError::unreachable`] instead so they name the socket.
    fn from(e: ClientError) -> Self {
        match e {
            ClientError::Rpc(r) => Self::rpc(r.code, r.message),
            ClientError::Disconnected => Self::Disconnected,
            ClientError::Timeout(_) | ClientError::CallTimeout(_) => Self::Timeout,
            other => Self::Other(other.to_string()),
        }
    }
}

impl SoError {
    /// Maps a connect-time [`ClientError`]: everything but an SO-level rejection means the
    /// daemon could not be reached, and the message names `socket`.
    pub(crate) fn from_connect(e: ClientError, socket: &str) -> Self {
        match e {
            ClientError::Rpc(_) => e.into(),
            other => Self::unreachable(socket, other.to_string()),
        }
    }

    pub(crate) fn unreachable(socket: &str, detail: impl Into<String>) -> Self {
        Self::Unreachable {
            socket: socket.to_string(),
            detail: detail.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use so_core::proto::RpcError;

    #[test]
    fn rpc_013_rpc_codes_survive_mapping() {
        for (code, unavailable, invalid, missing) in [
            (UNAVAILABLE, true, false, false),
            (INVALID_PARAMS, false, true, false),
            (NOT_FOUND, false, false, true),
        ] {
            let e: SoError = ClientError::Rpc(RpcError::new(code, "m")).into();
            assert_eq!(e.rpc_code(), Some(code));
            assert_eq!(
                (e.is_unavailable(), e.is_invalid_params(), e.is_not_found()),
                (unavailable, invalid, missing)
            );
        }
    }

    #[test]
    fn rpc_013_transport_errors_map_to_connection_variants() {
        assert!(matches!(
            SoError::from(ClientError::Disconnected),
            SoError::Disconnected
        ));
        assert!(matches!(
            SoError::from(ClientError::CallTimeout(std::time::Duration::ZERO)),
            SoError::Timeout
        ));
        let e = SoError::from_connect(ClientError::Startup("boom".into()), "/run/so.sock");
        assert!(e.to_string().contains("/run/so.sock"));
        assert!(e.is_connection_lost());
    }
}
