use rusqlite::{OptionalExtension, Row, params};
use sorcar_core::{GateId, MessageId, RunId, TaskId};

use crate::error::Result;
use crate::model::{Gate, GateStatus, Message, MessageType, Priority};

use super::{OrchStore, map_insert_err, parse_enum, parse_json};

const MSG_COLS: &str = "id, seq, run_id, from_handle, to_handle, msg_type, subject, body, priority,
    task_id, dispatch_id, so_run_id, options, thread_id, payload, read, answered, created_at";
const GATE_COLS: &str = "id, run_id, task_id, question, options, status, resolution, created_at";

impl<'c> OrchStore<'c> {
    /// Inserts a message and returns the autoincrement `seq` assigned by SQLite.
    pub fn insert_message(&self, msg: &Message) -> Result<i64> {
        let options = serde_json::to_string(&msg.options)?;
        let payload = serde_json::to_string(&msg.payload)?;
        self.conn
            .execute(
                "INSERT INTO orch_messages (
                    id, run_id, from_handle, to_handle, msg_type, subject, body, priority,
                    task_id, dispatch_id, so_run_id, options, thread_id, payload, read, answered, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                params![
                    msg.id,
                    msg.run_id,
                    msg.from,
                    msg.to,
                    msg.msg_type.as_str(),
                    msg.subject,
                    msg.body,
                    msg.priority.as_str(),
                    msg.task_id,
                    msg.dispatch_id,
                    msg.so_run_id,
                    options,
                    msg.thread_id,
                    payload,
                    i64::from(msg.read),
                    i64::from(msg.answered),
                    msg.created_at,
                ],
            )
            .map_err(|e| map_insert_err(e, || format!("message {} already exists", msg.id)))?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Lists unread messages for `to` in FIFO `seq` order.
    pub fn list_unread_messages(&self, to: &str) -> Result<Vec<Message>> {
        let sql = format!(
            "SELECT {MSG_COLS} FROM orch_messages WHERE to_handle = ?1 AND read = 0 ORDER BY seq ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([to], row_to_message)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Lists messages of `run_id` addressed to `to` in FIFO `seq` order, optionally only unread.
    pub fn list_messages_for_run(
        &self,
        run_id: &RunId,
        to: &str,
        unread_only: bool,
    ) -> Result<Vec<Message>> {
        let sql = format!(
            "SELECT {MSG_COLS} FROM orch_messages
             WHERE run_id = ?1 AND to_handle = ?2 AND (?3 = 0 OR read = 0) ORDER BY seq ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![run_id, to, i64::from(unread_only)], row_to_message)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Lists messages threaded under `thread_id` (replies to a question) in `seq` order.
    pub fn list_thread_messages(&self, thread_id: &MessageId) -> Result<Vec<Message>> {
        let sql =
            format!("SELECT {MSG_COLS} FROM orch_messages WHERE thread_id = ?1 ORDER BY seq ASC");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([thread_id], row_to_message)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Marks a message as read.
    pub fn mark_message_read(&self, id: &MessageId) -> Result<()> {
        self.conn
            .execute("UPDATE orch_messages SET read = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Fetches a message by id.
    pub fn get_message(&self, id: &MessageId) -> Result<Option<Message>> {
        let sql = format!("SELECT {MSG_COLS} FROM orch_messages WHERE id = ?1");
        Ok(self.conn.query_row(&sql, [id], row_to_message).optional()?)
    }

    /// Marks a question message as answered.
    pub fn mark_message_answered(&self, id: &MessageId) -> Result<()> {
        self.conn
            .execute("UPDATE orch_messages SET answered = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Inserts a decision gate.
    pub fn insert_gate(&self, gate: &Gate) -> Result<()> {
        let options = serde_json::to_string(&gate.options)?;
        self.conn
            .execute(
                "INSERT INTO orch_gates (id, run_id, task_id, question, options, status, resolution, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    gate.id,
                    gate.run_id,
                    gate.task_id,
                    gate.question,
                    options,
                    gate.status.as_str(),
                    gate.resolution,
                    gate.created_at,
                ],
            )
            .map_err(|e| map_insert_err(e, || format!("gate {} already exists", gate.id)))?;
        Ok(())
    }

    /// Fetches a decision gate by id.
    pub fn get_gate(&self, id: &GateId) -> Result<Option<Gate>> {
        let sql = format!("SELECT {GATE_COLS} FROM orch_gates WHERE id = ?1");
        Ok(self.conn.query_row(&sql, [id], row_to_gate).optional()?)
    }

    /// Lists all decision gates for a task in creation order.
    pub fn list_gates_for_task(&self, task_id: &TaskId) -> Result<Vec<Gate>> {
        let sql = format!(
            "SELECT {GATE_COLS} FROM orch_gates WHERE task_id = ?1 ORDER BY created_at ASC, rowid ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([task_id], row_to_gate)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Updates a gate's status and resolution.
    pub fn update_gate(&self, gate: &Gate) -> Result<()> {
        self.conn.execute(
            "UPDATE orch_gates SET status = ?1, resolution = ?2 WHERE id = ?3",
            params![gate.status.as_str(), gate.resolution, gate.id],
        )?;
        Ok(())
    }
}

fn row_to_message(row: &Row<'_>) -> rusqlite::Result<Message> {
    let type_str: String = row.get(5)?;
    let msg_type = parse_enum(&type_str, MessageType::parse, "MessageType")
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let prio_str: String = row.get(8)?;
    let priority = parse_enum(&prio_str, Priority::parse, "Priority")
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let options = parse_json(&row.get::<_, String>(12)?)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let payload = parse_json(&row.get::<_, String>(14)?)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;

    Ok(Message {
        id: row.get(0)?,
        seq: row.get(1)?,
        run_id: row.get(2)?,
        from: row.get(3)?,
        to: row.get(4)?,
        msg_type,
        subject: row.get(6)?,
        body: row.get(7)?,
        priority,
        task_id: row.get(9)?,
        dispatch_id: row.get(10)?,
        so_run_id: row.get(11)?,
        options,
        thread_id: row.get(13)?,
        payload,
        read: row.get::<_, i64>(15)? != 0,
        answered: row.get::<_, i64>(16)? != 0,
        created_at: row.get(17)?,
    })
}

fn row_to_gate(row: &Row<'_>) -> rusqlite::Result<Gate> {
    let status_str: String = row.get(5)?;
    let status = parse_enum(&status_str, GateStatus::parse, "GateStatus")
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let options = parse_json(&row.get::<_, String>(4)?)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;

    Ok(Gate {
        id: row.get(0)?,
        run_id: row.get(1)?,
        task_id: row.get(2)?,
        question: row.get(3)?,
        options,
        status,
        resolution: row.get(6)?,
        created_at: row.get(7)?,
    })
}
