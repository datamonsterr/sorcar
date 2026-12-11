//! JSON-RPC 2.0 wire types, protocol version, and structured error codes.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Current JSON-RPC runtime protocol version.
pub const PROTOCOL_VERSION: u32 = 1;

/// Domain error codes returned in `error.data.code` alongside stable integer JSON-RPC codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Invalid JSON payload.
    ParseError,
    /// Invalid JSON-RPC request object or active request ID reuse.
    InvalidRequest,
    /// Requested RPC method does not exist.
    MethodNotFound,
    /// Invalid parameters supplied to an RPC method.
    InvalidParams,
    /// Internal runtime failure.
    Internal,
    /// Underlying service or dependency is unavailable.
    Unavailable,
    /// Requested resource was not found.
    NotFound,
    /// Operation timed out.
    Timeout,
    /// Missing or invalid authentication token.
    Unauthorized,
    /// Request line exceeded the 1 MiB framing cap.
    RequestTooLarge,
    /// Domain argument validation failed.
    InvalidArgument,
    /// Resource or profile state conflict.
    Conflict,
    /// Request state does not match expected precondition.
    RequestMismatch,
    /// Runtime cannot be reached or closed before replying.
    RuntimeUnavailable,
    /// Client timed out waiting for a response from the runtime.
    RuntimeTimeout,
    /// Runtime identity changed while a request was in flight.
    RuntimeChanged,
    /// Runtime lacks a capability required by the caller.
    CapabilityMissing,
    /// No live runtime is running for the profile.
    NotRunning,
    /// In-flight request was cancelled.
    Cancelled,
}

impl ErrorCode {
    /// Every error code variant, in stable definition order.
    pub const ALL: [ErrorCode; 19] = [
        ErrorCode::ParseError,
        ErrorCode::InvalidRequest,
        ErrorCode::MethodNotFound,
        ErrorCode::InvalidParams,
        ErrorCode::Internal,
        ErrorCode::Unavailable,
        ErrorCode::NotFound,
        ErrorCode::Timeout,
        ErrorCode::Unauthorized,
        ErrorCode::RequestTooLarge,
        ErrorCode::InvalidArgument,
        ErrorCode::Conflict,
        ErrorCode::RequestMismatch,
        ErrorCode::RuntimeUnavailable,
        ErrorCode::RuntimeTimeout,
        ErrorCode::RuntimeChanged,
        ErrorCode::CapabilityMissing,
        ErrorCode::NotRunning,
        ErrorCode::Cancelled,
    ];

    /// Snake-case domain code string placed in `error.data.code`.
    pub const fn as_str(self) -> &'static str {
        match self {
            ErrorCode::ParseError => "parse_error",
            ErrorCode::InvalidRequest => "invalid_request",
            ErrorCode::MethodNotFound => "method_not_found",
            ErrorCode::InvalidParams => "invalid_params",
            ErrorCode::Internal => "internal",
            ErrorCode::Unavailable => "unavailable",
            ErrorCode::NotFound => "not_found",
            ErrorCode::Timeout => "timeout",
            ErrorCode::Unauthorized => "unauthorized",
            ErrorCode::RequestTooLarge => "request_too_large",
            ErrorCode::InvalidArgument => "invalid_argument",
            ErrorCode::Conflict => "conflict",
            ErrorCode::RequestMismatch => "request_mismatch",
            ErrorCode::RuntimeUnavailable => "runtime_unavailable",
            ErrorCode::RuntimeTimeout => "runtime_timeout",
            ErrorCode::RuntimeChanged => "runtime_changed",
            ErrorCode::CapabilityMissing => "capability_missing",
            ErrorCode::NotRunning => "not_running",
            ErrorCode::Cancelled => "cancelled",
        }
    }

    /// Stable integer JSON-RPC error code.
    pub const fn rpc_code(self) -> i64 {
        match self {
            ErrorCode::ParseError => -32700,
            ErrorCode::InvalidRequest => -32600,
            ErrorCode::MethodNotFound => -32601,
            ErrorCode::InvalidParams => -32602,
            ErrorCode::Internal => -32603,
            ErrorCode::NotFound => -32003,
            ErrorCode::Unavailable => -32004,
            ErrorCode::Timeout => -32005,
            ErrorCode::Unauthorized => -32010,
            ErrorCode::RequestTooLarge => -32011,
            ErrorCode::InvalidArgument => -32012,
            ErrorCode::Conflict => -32013,
            ErrorCode::RequestMismatch => -32014,
            ErrorCode::RuntimeUnavailable => -32020,
            ErrorCode::RuntimeTimeout => -32021,
            ErrorCode::RuntimeChanged => -32022,
            ErrorCode::CapabilityMissing => -32023,
            ErrorCode::NotRunning => -32024,
            ErrorCode::Cancelled => -32800,
        }
    }

    /// Default human-readable message for the error code.
    pub const fn default_message(self) -> &'static str {
        match self {
            ErrorCode::ParseError => "Invalid JSON",
            ErrorCode::InvalidRequest => "Invalid request",
            ErrorCode::MethodNotFound => "Method not found",
            ErrorCode::InvalidParams => "Invalid params",
            ErrorCode::Internal => "Internal error",
            ErrorCode::Unavailable => "Service unavailable",
            ErrorCode::NotFound => "Not found",
            ErrorCode::Timeout => "Operation timed out",
            ErrorCode::Unauthorized => "Unauthorized",
            ErrorCode::RequestTooLarge => "Request exceeds maximum size",
            ErrorCode::InvalidArgument => "Invalid argument",
            ErrorCode::Conflict => "Conflict",
            ErrorCode::RequestMismatch => "Request mismatch",
            ErrorCode::RuntimeUnavailable => "Cannot reach the sorcar runtime",
            ErrorCode::RuntimeTimeout => "Runtime request timed out",
            ErrorCode::RuntimeChanged => {
                "The sorcar runtime changed while the request was in flight."
            }
            ErrorCode::CapabilityMissing => "Required runtime capability is missing",
            ErrorCode::NotRunning => "sorcar is not running",
            ErrorCode::Cancelled => "Request cancelled",
        }
    }

    /// Parses a snake-case domain code string into an [`ErrorCode`].
    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| item.as_str() == code)
    }
}

/// Structured JSON-RPC 2.0 error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    /// Numeric JSON-RPC error code.
    pub code: i64,
    /// Human-readable error message.
    pub message: String,
    /// Optional structured error metadata (always carries `code` for domain errors).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    /// Builds an [`RpcError`] from an [`ErrorCode`] and message, setting `data.code`.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code.rpc_code(),
            message: message.into(),
            data: Some(json!({ "code": code.as_str() })),
        }
    }

    /// Builds an [`RpcError`] from an [`ErrorCode`], message, and extra structured fields.
    pub fn with_data(code: ErrorCode, message: impl Into<String>, extra: Value) -> Self {
        let data = match extra {
            Value::Object(mut map) => {
                map.insert("code".to_string(), Value::String(code.as_str().to_string()));
                Value::Object(map)
            }
            other => {
                let mut map = Map::new();
                map.insert("code".to_string(), Value::String(code.as_str().to_string()));
                map.insert("detail".to_string(), other);
                Value::Object(map)
            }
        };
        Self {
            code: code.rpc_code(),
            message: message.into(),
            data: Some(data),
        }
    }

    /// Builds an [`RpcError`] from raw parts without modifying `data`.
    pub fn raw(code: i64, message: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            code,
            message: message.into(),
            data,
        }
    }

    /// Maps an SO protocol error code into an [`RpcError`], preserving `data.so_code`.
    pub fn from_so(so_code: i64, message: impl Into<String>) -> Self {
        let mapped = match so_code {
            -32003 => ErrorCode::NotFound,
            -32004 => ErrorCode::Unavailable,
            -32005 => ErrorCode::Timeout,
            _ => ErrorCode::Internal,
        };
        Self::with_data(mapped, message, json!({ "so_code": so_code }))
    }

    /// Returns the domain error code string from `data.code`, if present.
    pub fn domain_code(&self) -> Option<&str> {
        self.data.as_ref()?.get("code")?.as_str()
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.domain_code() {
            Some(code) => write!(f, "[{code} ({})] {}", self.code, self.message),
            None => write!(f, "[{}] {}", self.code, self.message),
        }
    }
}

impl std::error::Error for RpcError {}

/// JSON-RPC 2.0 request message with top-level `authToken` extension member.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// JSON-RPC protocol version (`"2.0"`).
    pub jsonrpc: String,
    /// Request identifier; `None` denotes a notification with no reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    /// Target RPC method name.
    pub method: String,
    /// Method parameters.
    #[serde(default)]
    pub params: Value,
    /// Top-level authentication token extension member.
    #[serde(rename = "authToken", default, skip_serializing_if = "Option::is_none")]
    pub auth_token: Option<String>,
}

impl Request {
    /// Constructs a JSON-RPC 2.0 request with optional ID and auth token.
    pub fn new(
        id: Option<Value>,
        method: impl Into<String>,
        params: Value,
        auth_token: Option<String>,
    ) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            method: method.into(),
            params,
            auth_token,
        }
    }
}

/// Metadata attached to every runtime response under `_meta`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseMeta {
    /// Identifier of the runtime instance that produced this response.
    #[serde(rename = "runtimeId")]
    pub runtime_id: String,
}

/// JSON-RPC 2.0 response message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    /// JSON-RPC protocol version (`"2.0"`).
    pub jsonrpc: String,
    /// Echoed request identifier, or `Value::Null` when unavailable.
    pub id: Value,
    /// Result payload on success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Error payload on failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
    /// Runtime metadata attached to every response.
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<ResponseMeta>,
}

impl Response {
    /// Creates a success response with `_meta.runtimeId` populated.
    pub fn ok(id: Value, result: Value, runtime_id: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: Some(result),
            error: None,
            meta: Some(ResponseMeta {
                runtime_id: runtime_id.into(),
            }),
        }
    }

    /// Creates an error response with `_meta.runtimeId` populated.
    pub fn err(id: Value, error: RpcError, runtime_id: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: None,
            error: Some(error),
            meta: Some(ResponseMeta {
                runtime_id: runtime_id.into(),
            }),
        }
    }
}

/// Server-to-client JSON-RPC 2.0 notification (no `id`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    /// JSON-RPC protocol version (`"2.0"`).
    #[serde(default = "default_jsonrpc")]
    pub jsonrpc: String,
    /// Notification method name.
    pub method: String,
    /// Notification parameters.
    #[serde(default)]
    pub params: Value,
}

impl Notification {
    /// Creates a JSON-RPC 2.0 notification.
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            method: method.into(),
            params,
        }
    }
}

fn default_jsonrpc() -> String {
    "2.0".to_string()
}
