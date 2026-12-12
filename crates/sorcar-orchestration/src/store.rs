//! SQLite persistence for orchestration runs, tasks, dispatches, messages, gates, and ledgers.
//!
//! No orchestration policy lives here; see [`crate::dag`] for DAG and gate rules.

mod dispatches;
mod ledger;
mod messages_gates;
mod runs_tasks;
#[cfg(test)]
mod tests;

use rusqlite::Connection;
use serde::de::DeserializeOwned;
use sorcar_core::RequestId;

use crate::error::{OrchError, Result, codes};

/// Idempotency ledger entry stored in `orch_requests`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRecord {
    /// Client-supplied request id.
    pub request_id: RequestId,
    /// RPC method name.
    pub method: String,
    /// Canonical hash of request parameters.
    pub params_hash: String,
    /// Serialised JSON receipt returned on first execution.
    pub receipt_json: String,
    /// Creation time in Unix milliseconds.
    pub created_at: i64,
}

/// Thin CRUD wrapper over a `rusqlite::Connection` for orchestration tables.
#[derive(Debug, Clone, Copy)]
pub struct OrchStore<'c> {
    conn: &'c Connection,
}

impl<'c> OrchStore<'c> {
    /// Creates a store handle over `conn`.
    pub fn new(conn: &'c Connection) -> Self {
        Self { conn }
    }

    /// Returns the underlying SQLite connection.
    pub fn conn(&self) -> &'c Connection {
        self.conn
    }
}

pub(crate) fn parse_enum<T>(raw: &str, parse: fn(&str) -> Option<T>, kind: &str) -> Result<T> {
    parse(raw).ok_or_else(|| OrchError::new(codes::STORE, format!("invalid {kind} value: {raw}")))
}

pub(crate) fn parse_json<T: DeserializeOwned>(raw: &str) -> Result<T> {
    Ok(serde_json::from_str(raw)?)
}

pub(crate) fn to_u32(val: i64, field: &str) -> Result<u32> {
    u32::try_from(val).map_err(|_| {
        OrchError::new(
            codes::STORE,
            format!("integer overflow reading {field}: {val}"),
        )
    })
}

pub(crate) fn map_insert_err(
    err: rusqlite::Error,
    conflict_msg: impl FnOnce() -> String,
) -> OrchError {
    match err {
        rusqlite::Error::SqliteFailure(sqlite_err, _)
            if sqlite_err.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            OrchError::new(codes::CONFLICT, conflict_msg())
        }
        other => OrchError::from(other),
    }
}
