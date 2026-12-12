//! Errors shared by the headless crates, with a stable machine-readable code.

/// Stable error codes surfaced over JSON-RPC and the CLI (`error.code`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// A caller-supplied value is invalid (empty name, bad selector syntax).
    InvalidArgument,
    /// The requested project or workspace does not exist.
    NotFound,
    /// A selector matched more than one workspace.
    Ambiguous,
    /// The operation conflicts with current state (branch checked out elsewhere, dirty tree).
    Conflict,
    /// A git command failed.
    Git,
    /// The SQLite store failed.
    Store,
    /// Any other I/O failure.
    Io,
}

/// Error type of `sorcar-core` and the crates built on it.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// A failure with a stable code and a human-readable message.
    #[error("{message}")]
    Coded {
        /// Machine-readable kind.
        code: ErrorCode,
        /// Human-readable message.
        message: String,
    },
    /// SQLite failure.
    #[error("store: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// File system failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

impl CoreError {
    /// Builds a coded error.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::Coded {
            code,
            message: message.into(),
        }
    }

    /// The stable code of this error.
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Coded { code, .. } => *code,
            Self::Sqlite(_) => ErrorCode::Store,
            Self::Io(_) => ErrorCode::Io,
        }
    }
}

/// Result alias for [`CoreError`].
pub type Result<T> = std::result::Result<T, CoreError>;
