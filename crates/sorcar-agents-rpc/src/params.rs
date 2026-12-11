//! Reading RPC parameters: the CLI sends every flag as a string (or `true` for a switch), the
//! UI sends typed JSON, so numbers and booleans are accepted in both forms.

use serde_json::{Map, Value};
use sorcar_rpc::{ErrorCode, RpcError};

/// A call's parameters as a JSON object.
pub(crate) struct Params(Map<String, Value>);

impl Params {
    /// `null` (no params) counts as an empty object; anything but an object is rejected.
    pub(crate) fn new(value: Value) -> Result<Self, RpcError> {
        match value {
            Value::Object(map) => Ok(Self(map)),
            Value::Null => Ok(Self(Map::new())),
            _ => Err(RpcError::new(
                ErrorCode::InvalidParams,
                "params must be an object",
            )),
        }
    }

    fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key).filter(|v| !v.is_null())
    }

    /// An optional string; an empty string counts as absent.
    pub(crate) fn opt_str(&self, key: &str) -> Result<Option<String>, RpcError> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(invalid(key, "must be a string")),
        }
    }

    /// A required string.
    pub(crate) fn str(&self, key: &str) -> Result<String, RpcError> {
        self.opt_str(key)?.ok_or_else(|| missing(key))
    }

    /// An optional unsigned integer, given as a number or a numeric string.
    pub(crate) fn opt_u64(&self, key: &str) -> Result<Option<u64>, RpcError> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Number(n)) => n
                .as_u64()
                .map(Some)
                .ok_or_else(|| invalid(key, "must be a non-negative integer")),
            Some(Value::String(s)) => s
                .trim()
                .parse()
                .map(Some)
                .map_err(|_| invalid(key, "must be a non-negative integer")),
            Some(_) => Err(invalid(key, "must be a non-negative integer")),
        }
    }

    /// A switch: absent is `false`; `true`, `"true"` and `"1"` are `true`.
    pub(crate) fn flag(&self, key: &str) -> Result<bool, RpcError> {
        match self.get(key) {
            None => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(Value::String(s)) => match s.trim() {
                "true" | "1" => Ok(true),
                "false" | "0" | "" => Ok(false),
                _ => Err(invalid(key, "must be a boolean")),
            },
            Some(_) => Err(invalid(key, "must be a boolean")),
        }
    }
}

fn missing(key: &str) -> RpcError {
    RpcError::new(
        ErrorCode::InvalidParams,
        format!("missing required parameter `{key}`"),
    )
}

fn invalid(key: &str, what: &str) -> RpcError {
    RpcError::new(ErrorCode::InvalidParams, format!("`{key}` {what}"))
}
