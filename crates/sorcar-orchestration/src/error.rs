//! Orchestration errors with Orca-compatible string codes.

use serde_json::{Value, json};

use crate::backend::SoError;

/// Result alias for orchestration operations.
pub type Result<T> = std::result::Result<T, OrchError>;

/// An orchestration failure: a stable string `code`, a human message and optional `data`.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct OrchError {
    /// Stable machine code such as `invalid_argument` or `task_not_ready`.
    pub code: &'static str,
    /// Human readable message.
    pub message: String,
    /// Structured details for agents (camelCase keys).
    pub data: Option<Value>,
}

impl OrchError {
    /// Builds an error with `code` and `message`.
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// Attaches structured `data`.
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    /// `invalid_argument`.
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(codes::INVALID_ARGUMENT, message)
    }

    /// `not_found`.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(codes::NOT_FOUND, message)
    }
}

impl From<rusqlite::Error> for OrchError {
    fn from(e: rusqlite::Error) -> Self {
        Self::new(codes::STORE, format!("orchestration store error: {e}"))
    }
}

impl From<SoError> for OrchError {
    fn from(err: SoError) -> Self {
        let code = err.rpc_code();
        Self::new(codes::SO_ERROR, err.into_message()).with_data(json!({ "soCode": code }))
    }
}

impl From<serde_json::Error> for OrchError {
    fn from(e: serde_json::Error) -> Self {
        Self::new(
            codes::STORE,
            format!("orchestration store encoding error: {e}"),
        )
    }
}

/// Error codes.
pub mod codes {
    /// Bad or missing input.
    pub const INVALID_ARGUMENT: &str = "invalid_argument";
    /// Unknown run, task, dispatch, message or gate.
    pub const NOT_FOUND: &str = "not_found";
    /// State conflict (for example a cycle or an already settled dispatch).
    pub const CONFLICT: &str = "conflict";
    /// A task cannot be dispatched in its current status.
    pub const TASK_NOT_READY: &str = "task_not_ready";
    /// The task's circuit breaker tripped.
    pub const CIRCUIT_BROKEN: &str = "circuit_broken";
    /// A request id was reused with different parameters.
    pub const REQUEST_MISMATCH: &str = "request_mismatch";
    /// A decision gate was resolved twice with different answers.
    pub const ANSWER_CONFLICT: &str = "answer_conflict";
    /// A wait elapsed.
    pub const TIMEOUT: &str = "timeout";
    /// SO refused or failed a call; `data.soCode` carries SO's numeric code when known.
    pub const SO_ERROR: &str = "so_error";
    /// SQLite or encoding failure.
    pub const STORE: &str = "store";
}
