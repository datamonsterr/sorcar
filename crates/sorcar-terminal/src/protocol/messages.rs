//! Wire protocol message definitions for `sorcar-ptyd` IPC.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Current wire protocol version spoken by `sorcar-ptyd` and its clients.
pub const PROTOCOL_VERSION: u32 = 1;

/// Message sent from a client to `sorcar-ptyd`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// A request expecting a correlated [`ServerMessage::Response`].
    Request {
        /// Client-chosen request identifier echoed in the response.
        id: u64,
        /// Operation to execute.
        request: Request,
    },
}

/// Request payload sent inside [`ClientMessage::Request`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Protocol handshake exchanging capabilities and version.
    Hello {
        /// Protocol version supported by the client.
        protocol: u32,
    },
    /// Spawn a new PTY terminal session.
    Spawn(SpawnRequest),
    /// Attach to an existing terminal and receive buffered scrollback plus live events.
    Attach {
        /// Terminal handle identifier.
        handle: String,
        /// Optional byte cursor to resume reading from.
        cursor: Option<u64>,
    },
    /// Stop receiving live events for an attached terminal.
    Detach {
        /// Terminal handle identifier.
        handle: String,
    },
    /// Write raw bytes to a terminal's PTY input.
    Write {
        /// Terminal handle identifier.
        handle: String,
        /// Raw input bytes (encoded as base64 on the wire).
        #[serde(with = "base64_bytes")]
        data: Vec<u8>,
    },
    /// Send text and/or Enter to a terminal.
    Send {
        /// Terminal handle identifier.
        handle: String,
        /// Optional UTF-8 text to write before `enter`.
        text: Option<String>,
        /// Whether to append a carriage return after `text`.
        enter: bool,
    },
    /// Resize a terminal's PTY and emulator grid.
    Resize {
        /// Terminal handle identifier.
        handle: String,
        /// New column count.
        cols: u16,
        /// New row count.
        rows: u16,
    },
    /// Read buffered terminal output starting at an optional cursor.
    Read {
        /// Terminal handle identifier.
        handle: String,
        /// Byte offset cursor; `None` reads from the oldest retained byte.
        cursor: Option<u64>,
    },
    /// Terminate a terminal's process tree with a grace period.
    Close {
        /// Terminal handle identifier.
        handle: String,
        /// Milliseconds to wait after graceful termination before force-killing.
        grace_ms: u64,
    },
    /// List all terminals known to the daemon.
    List,
    /// Capture a serialized VT grid snapshot for a terminal.
    Snapshot {
        /// Terminal handle identifier.
        handle: String,
    },
    /// Shut down the daemon process.
    Shutdown {
        /// Whether to terminate all active terminal sessions before exiting.
        kill_all: bool,
    },
}

/// Parameters for [`Request::Spawn`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnRequest {
    /// Unique terminal handle identifier.
    pub handle: String,
    /// Optional executable path or command name; defaults to the user's shell.
    #[serde(default)]
    pub program: Option<String>,
    /// Optional command-line arguments passed to `program`.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Initial working directory of the spawned process.
    pub cwd: PathBuf,
    /// Environment variable overrides layered onto the inherited environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Initial terminal width in columns.
    pub cols: u16,
    /// Initial terminal height in rows.
    pub rows: u16,
    /// Optional command written once the shell signals readiness.
    #[serde(default)]
    pub startup_command: Option<String>,
}

/// Message sent from `sorcar-ptyd` to a connected client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// Reply to a [`ClientMessage::Request`] with matching `id`.
    Response {
        /// Request identifier echoed from the client request.
        id: u64,
        /// Success response or structured error body.
        #[serde(with = "response_result")]
        result: Result<Response, ErrorBody>,
    },
    /// Asynchronous event emitted for an attached terminal.
    Event {
        /// Terminal handle identifier.
        handle: String,
        /// Event payload.
        event: Event,
    },
}

/// Success payload inside [`ServerMessage::Response`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    /// Reply to [`Request::Hello`].
    Hello {
        /// Protocol version spoken by the daemon.
        protocol: u32,
        /// Operating system process ID of the daemon.
        daemon_pid: u32,
    },
    /// Reply to [`Request::Spawn`].
    Spawned {
        /// Metadata for the newly spawned terminal.
        info: TerminalInfo,
    },
    /// Reply to [`Request::Attach`].
    Attached {
        /// Current metadata for the terminal.
        info: TerminalInfo,
        /// Retained scrollback bytes from the requested cursor (base64 on the wire).
        #[serde(with = "base64_bytes")]
        scrollback: Vec<u8>,
        /// Absolute byte cursor immediately after `scrollback`.
        next_cursor: u64,
        /// Whether the requested cursor predated the oldest retained byte.
        truncated: bool,
    },
    /// Generic acknowledgement for operations with no additional payload.
    Ok,
    /// Reply to [`Request::Write`] and [`Request::Send`].
    Written {
        /// Number of bytes written to the PTY.
        bytes_written: usize,
    },
    /// Reply to [`Request::Read`].
    Read {
        /// Output bytes read from the terminal buffer (base64 on the wire).
        #[serde(with = "base64_bytes")]
        data: Vec<u8>,
        /// Absolute byte cursor immediately after `data`.
        next_cursor: u64,
        /// Whether the requested cursor predated the oldest retained byte.
        truncated: bool,
    },
    /// Reply to [`Request::List`].
    List {
        /// Metadata for every known terminal.
        terminals: Vec<TerminalInfo>,
    },
    /// Reply to [`Request::Snapshot`].
    Snapshot {
        /// Serialized emulator grid snapshot.
        snapshot: serde_json::Value,
    },
}

/// Metadata describing a terminal session managed by `sorcar-ptyd`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalInfo {
    /// Unique terminal handle identifier.
    pub handle: String,
    /// Process ID of the child process, if available.
    pub pid: Option<u32>,
    /// Foreground process of the PTY (unix), e.g. the running job; absent when unknown.
    #[serde(default)]
    pub foreground_pid: Option<u32>,
    /// Last known working directory of the terminal.
    pub cwd: PathBuf,
    /// Current terminal width in columns.
    pub cols: u16,
    /// Current terminal height in rows.
    pub rows: u16,
    /// Current lifecycle state of the terminal process.
    pub state: TerminalState,
    /// Current title reported by the terminal, if any.
    pub title: Option<String>,
}

/// Lifecycle state of a terminal session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalState {
    /// The child process is still running.
    Running,
    /// The child process has exited.
    Exited {
        /// Exit status code, or `None` if terminated by a signal without a numeric code.
        code: Option<i32>,
    },
}

/// Asynchronous event pushed by `sorcar-ptyd` for an attached terminal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// Live output bytes produced by the terminal.
    Output {
        /// Byte offset of the first byte in `data`.
        cursor: u64,
        /// Raw output bytes (base64 on the wire).
        #[serde(with = "base64_bytes")]
        data: Vec<u8>,
    },
    /// Terminal process exited.
    Exit {
        /// Exit status code, or `None` if unavailable.
        code: Option<i32>,
    },
    /// Terminal title updated (e.g. via OSC 0/2).
    Title {
        /// Updated title string.
        title: String,
    },
    /// Terminal working directory updated (e.g. via OSC 7 or polling).
    Cwd {
        /// Updated working directory path.
        cwd: PathBuf,
    },
}

/// Structured error returned in [`ServerMessage::Response`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// Machine-readable error classification.
    pub code: ErrorCode,
    /// Human-readable error description.
    pub message: String,
}

impl ErrorBody {
    /// Constructs a new [`ErrorBody`].
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for ErrorBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ErrorBody {}

/// Machine-readable error code for protocol responses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The requested terminal handle does not exist.
    NotFound,
    /// The terminal process has already exited.
    Exited,
    /// The terminal session has been closed.
    Closed,
    /// A terminal with the given handle already exists.
    AlreadyExists,
    /// The client sent a malformed or invalid request.
    InvalidRequest,
    /// Spawning the requested process failed.
    SpawnFailed,
    /// An unexpected internal error occurred in the daemon.
    Internal,
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::NotFound => "not_found",
            Self::Exited => "exited",
            Self::Closed => "closed",
            Self::AlreadyExists => "already_exists",
            Self::InvalidRequest => "invalid_request",
            Self::SpawnFailed => "spawn_failed",
            Self::Internal => "internal",
        };
        f.write_str(name)
    }
}

mod base64_bytes {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        let encoded = String::deserialize(deserializer)?;
        STANDARD.decode(&encoded).map_err(serde::de::Error::custom)
    }
}

mod response_result {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{ErrorBody, Response};

    #[derive(Serialize)]
    #[serde(rename_all = "lowercase")]
    enum WireResultRef<'a> {
        Ok(&'a Response),
        Error(&'a ErrorBody),
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum WireResult {
        Ok(Response),
        Error(ErrorBody),
    }

    pub(super) fn serialize<S: Serializer>(
        result: &Result<Response, ErrorBody>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match result {
            Ok(response) => WireResultRef::Ok(response).serialize(serializer),
            Err(error) => WireResultRef::Error(error).serialize(serializer),
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Result<Response, ErrorBody>, D::Error> {
        match WireResult::deserialize(deserializer)? {
            WireResult::Ok(response) => Ok(Ok(response)),
            WireResult::Error(error) => Ok(Err(error)),
        }
    }
}
