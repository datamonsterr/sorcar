use rusqlite::{OptionalExtension, params};
use sorcar_core::{RequestId, SoEventId};

use crate::error::Result;

use super::{OrchStore, RequestRecord};

impl<'c> OrchStore<'c> {
    /// Looks up a previously recorded idempotent request by `request_id`.
    pub fn get_request(&self, request_id: &RequestId) -> Result<Option<RequestRecord>> {
        let sql = "SELECT request_id, method, params_hash, receipt_json, created_at
                   FROM orch_requests WHERE request_id = ?1";
        let record = self
            .conn
            .query_row(sql, [request_id], |row| {
                Ok(RequestRecord {
                    request_id: row.get(0)?,
                    method: row.get(1)?,
                    params_hash: row.get(2)?,
                    receipt_json: row.get(3)?,
                    created_at: row.get(4)?,
                })
            })
            .optional()?;
        Ok(record)
    }

    /// Stores or replaces an idempotency ledger record.
    pub fn put_request(&self, record: &RequestRecord) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO orch_requests (request_id, method, params_hash, receipt_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                record.request_id,
                record.method,
                record.params_hash,
                record.receipt_json,
                record.created_at,
            ],
        )?;
        Ok(())
    }

    /// Records `event_id` in `orch_seen_events` if new, returning `true` when inserted and
    /// `false` if it was already seen.
    pub fn mark_event_seen(&self, event_id: &SoEventId, created_at: i64) -> Result<bool> {
        let changes = self.conn.execute(
            "INSERT OR IGNORE INTO orch_seen_events (event_id, created_at) VALUES (?1, ?2)",
            params![event_id, created_at],
        )?;
        Ok(changes == 1)
    }

    /// Reads an orchestration app key/value entry.
    pub fn get_app(&self, key: &str) -> Result<Option<String>> {
        let val = self
            .conn
            .query_row("SELECT value FROM orch_app WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(val)
    }

    /// Writes an orchestration app key/value entry.
    pub fn set_app(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO orch_app (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    /// Deletes an orchestration app key/value entry.
    pub fn delete_app(&self, key: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM orch_app WHERE key = ?1", [key])?;
        Ok(())
    }
}
