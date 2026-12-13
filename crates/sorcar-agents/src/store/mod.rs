//! `ChatStore`: sorcar's local record of chats in a SQLite file (CHAT-010, CHAT-018).
//!
//! The transcript itself lives in SO. Locally sorcar keeps what SO cannot: the chat record
//! (title, workspace, run id, unread), the user turns with their send state (SO never keeps
//! the first prompt, nor a message it refused) and the queued cards. Nothing here is a
//! credential or a token; the run id is the only SO handle stored.

mod migrations;

use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use so_core::Harness;
use sorcar_core::store::{open_sqlite, open_sqlite_in_memory};

use crate::composer::QueuedCard;
use crate::history::{ChatRecord, list_history};
use crate::status::ChatStatus;
use crate::transcript::{LocalTurn, SendState, TurnKind, UserTurn};

/// The local database failed.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// SQLite reported an error.
    #[error("chat store: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// The shared SQLite core layer reported an error.
    #[error("chat store: {0}")]
    Core(#[from] sorcar_core::CoreError),
    /// A background blocking store task failed to join.
    #[error("chat store task: {0}")]
    Task(#[from] tokio::task::JoinError),
    /// A stored value could not be read back.
    #[error("chat store: corrupt value: {0}")]
    Corrupt(String),
}

// WAL keeps the many small per-event writes cheap; a memory database ignores it.
const FILE_PRAGMAS: &[&str] = &["PRAGMA journal_mode = WAL;", "PRAGMA synchronous = NORMAL;"];
const MEMORY_PRAGMAS: &[&str] = &["PRAGMA synchronous = NORMAL;"];

/// SQLite-backed local chat record. Cheap to clone and call: every method is one short transaction.
#[derive(Debug, Clone)]
pub struct ChatStore {
    conn: Arc<Mutex<Connection>>,
}

fn to_text<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

fn from_text<T: DeserializeOwned>(s: &str) -> Result<T, StoreError> {
    serde_json::from_value(serde_json::Value::String(s.to_string()))
        .map_err(|e| StoreError::Corrupt(format!("{s}: {e}")))
}

fn ms(t: DateTime<Utc>) -> i64 {
    t.timestamp_millis()
}

fn from_ms(v: i64) -> Result<DateTime<Utc>, StoreError> {
    DateTime::from_timestamp_millis(v).ok_or_else(|| StoreError::Corrupt(format!("time {v}")))
}

impl ChatStore {
    /// Opens (creating it when missing) the database at `path` and runs pending migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let conn = open_sqlite(path, FILE_PRAGMAS, &migrations::CHAT_MIGRATIONS)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// An in-memory store, gone when dropped.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = open_sqlite_in_memory(MEMORY_PRAGMAS, &migrations::CHAT_MIGRATIONS)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs a blocking store operation off the async runtime via `tokio::task::spawn_blocking`.
    pub async fn call<F, T>(&self, f: F) -> Result<T, StoreError>
    where
        F: FnOnce(&Self) -> Result<T, StoreError> + Send + 'static,
        T: Send + 'static,
    {
        let store = self.clone();
        tokio::task::spawn_blocking(move || f(&store)).await?
    }

    /// Inserts or updates a chat record.
    pub fn save_chat(&self, r: &ChatRecord) -> Result<(), StoreError> {
        self.db().execute(
            "INSERT INTO chats (id, workspace, title, harness, account, model, run_id,
                first_message, created_at, last_activity, unread, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id) DO UPDATE SET workspace = ?2, title = ?3, harness = ?4,
                account = ?5, model = ?6, run_id = ?7, first_message = ?8,
                last_activity = ?10, unread = ?11, status = ?12",
            params![
                r.id,
                r.workspace,
                r.title,
                r.harness.map(|h| h.to_string()),
                r.account,
                r.model,
                r.run_id,
                r.first_message,
                ms(r.created_at),
                ms(r.last_activity),
                r.unread,
                r.status.as_str(),
            ],
        )?;
        Ok(())
    }

    /// Off-thread counterpart of [`Self::save_chat`].
    pub async fn save_chat_async(&self, r: ChatRecord) -> Result<(), StoreError> {
        self.call(move |s| s.save_chat(&r)).await
    }

    /// One chat record.
    pub fn chat(&self, id: &str) -> Result<Option<ChatRecord>, StoreError> {
        let db = self.db();
        let row = db
            .query_row(
                &format!("SELECT {CHAT_COLUMNS} FROM chats WHERE id = ?1"),
                [id],
                raw_chat,
            )
            .optional()?;
        row.map(RawChat::into_record).transpose()
    }

    /// Off-thread counterpart of [`Self::chat`].
    pub async fn chat_async(&self, id: String) -> Result<Option<ChatRecord>, StoreError> {
        self.call(move |s| s.chat(&id)).await
    }

    /// Every stored chat record, in no particular order.
    pub fn chats(&self) -> Result<Vec<ChatRecord>, StoreError> {
        let db = self.db();
        let mut stmt = db.prepare(&format!("SELECT {CHAT_COLUMNS} FROM chats"))?;
        let rows = stmt.query_map([], raw_chat)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?.into_record()?);
        }
        Ok(out)
    }

    /// Off-thread counterpart of [`Self::chats`].
    pub async fn chats_async(&self) -> Result<Vec<ChatRecord>, StoreError> {
        self.call(Self::chats).await
    }

    /// The history list (CHAT-018): chats of `scope` (all when `None`) whose title or first
    /// message contains `search` (case-insensitive), newest activity first.
    pub fn list(
        &self,
        scope: Option<&str>,
        search: Option<&str>,
    ) -> Result<Vec<ChatRecord>, StoreError> {
        let all = self.chats()?;
        Ok(list_history(&all, scope, search)
            .into_iter()
            .cloned()
            .collect())
    }

    /// Off-thread counterpart of [`Self::list`].
    pub async fn list_async(
        &self,
        scope: Option<String>,
        search: Option<String>,
    ) -> Result<Vec<ChatRecord>, StoreError> {
        self.call(move |s| s.list(scope.as_deref(), search.as_deref()))
            .await
    }

    /// Removes a chat with its turns and queue.
    pub fn delete_chat(&self, id: &str) -> Result<(), StoreError> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for table in ["turns", "queue"] {
            tx.execute(&format!("DELETE FROM {table} WHERE chat_id = ?1"), [id])?;
        }
        tx.execute("DELETE FROM chats WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// Off-thread counterpart of [`Self::delete_chat`].
    pub async fn delete_chat_async(&self, id: String) -> Result<(), StoreError> {
        self.call(move |s| s.delete_chat(&id)).await
    }

    /// Records a user turn, or updates its text and send state when it is already there.
    /// `at` is used only the first time (it fixes the turn's place in the transcript).
    pub fn save_turn(
        &self,
        chat_id: &str,
        turn: &UserTurn,
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let (state, error) = match &turn.send {
            SendState::Sending => ("sending", None),
            SendState::Sent => ("sent", None),
            SendState::NotSent { error } => ("not_sent", Some(error.as_str())),
        };
        self.db().execute(
            "INSERT INTO turns (chat_id, id, seq, at, text, kind, send, error, not_answered)
             VALUES (?1, ?2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM turns WHERE chat_id = ?1),
                ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(chat_id, id) DO UPDATE SET text = ?4, kind = ?5, send = ?6,
                error = ?7, not_answered = ?8",
            params![
                chat_id,
                turn.id,
                ms(at),
                turn.text,
                to_text(&turn.kind),
                state,
                error,
                turn.not_answered,
            ],
        )?;
        Ok(())
    }

    /// Off-thread counterpart of [`Self::save_turn`].
    pub async fn save_turn_async(
        &self,
        chat_id: String,
        turn: UserTurn,
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        self.call(move |s| s.save_turn(&chat_id, &turn, at)).await
    }

    /// The chat's recorded user turns, oldest first.
    pub fn turns(&self, chat_id: &str) -> Result<Vec<LocalTurn>, StoreError> {
        let db = self.db();
        let mut stmt = db.prepare(
            "SELECT id, at, text, kind, send, error, not_answered FROM turns
             WHERE chat_id = ?1 ORDER BY seq",
        )?;
        let rows = stmt.query_map([chat_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, bool>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, at, text, kind, send, error, not_answered) = row?;
            let send = match send.as_str() {
                "sent" => SendState::Sent,
                "not_sent" => SendState::NotSent {
                    error: error.unwrap_or_default(),
                },
                _ => SendState::Sending,
            };
            out.push(LocalTurn {
                at: from_ms(at)?,
                turn: UserTurn {
                    id,
                    text,
                    kind: from_text::<TurnKind>(&kind)?,
                    send,
                    not_answered,
                },
            });
        }
        Ok(out)
    }

    /// Off-thread counterpart of [`Self::turns`].
    pub async fn turns_async(&self, chat_id: String) -> Result<Vec<LocalTurn>, StoreError> {
        self.call(move |s| s.turns(&chat_id)).await
    }

    /// Replaces the chat's queued cards (submit order).
    pub fn set_queue(&self, chat_id: &str, cards: &[QueuedCard]) -> Result<(), StoreError> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM queue WHERE chat_id = ?1", [chat_id])?;
        for (seq, c) in cards.iter().enumerate() {
            tx.execute(
                "INSERT INTO queue (chat_id, seq, id, text) VALUES (?1, ?2, ?3, ?4)",
                params![chat_id, seq as i64, c.id, c.text],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Off-thread counterpart of [`Self::set_queue`].
    pub async fn set_queue_async(
        &self,
        chat_id: String,
        cards: Vec<QueuedCard>,
    ) -> Result<(), StoreError> {
        self.call(move |s| s.set_queue(&chat_id, &cards)).await
    }

    /// The chat's queued cards in submit order.
    pub fn queue(&self, chat_id: &str) -> Result<Vec<QueuedCard>, StoreError> {
        let db = self.db();
        let mut stmt = db.prepare("SELECT id, text FROM queue WHERE chat_id = ?1 ORDER BY seq")?;
        let rows = stmt.query_map([chat_id], |r| {
            Ok(QueuedCard {
                id: r.get(0)?,
                text: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Off-thread counterpart of [`Self::queue`].
    pub async fn queue_async(&self, chat_id: String) -> Result<Vec<QueuedCard>, StoreError> {
        self.call(move |s| s.queue(&chat_id)).await
    }
}

const CHAT_COLUMNS: &str = "id, workspace, title, harness, account, model, run_id, first_message, \
     created_at, last_activity, unread, status";

struct RawChat {
    id: String,
    workspace: String,
    title: String,
    harness: Option<String>,
    account: Option<String>,
    model: Option<String>,
    run_id: Option<String>,
    first_message: String,
    created_at: i64,
    last_activity: i64,
    unread: bool,
    status: String,
}

fn raw_chat(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawChat> {
    Ok(RawChat {
        id: r.get(0)?,
        workspace: r.get(1)?,
        title: r.get(2)?,
        harness: r.get(3)?,
        account: r.get(4)?,
        model: r.get(5)?,
        run_id: r.get(6)?,
        first_message: r.get(7)?,
        created_at: r.get(8)?,
        last_activity: r.get(9)?,
        unread: r.get(10)?,
        status: r.get(11)?,
    })
}

impl RawChat {
    fn into_record(self) -> Result<ChatRecord, StoreError> {
        let harness = self
            .harness
            .map(|h| Harness::from_str(&h).map_err(|_| StoreError::Corrupt(format!("harness {h}"))))
            .transpose()?;
        Ok(ChatRecord {
            id: self.id,
            workspace: self.workspace,
            title: self.title,
            harness,
            account: self.account,
            model: self.model,
            run_id: self.run_id,
            first_message: self.first_message,
            created_at: from_ms(self.created_at)?,
            last_activity: from_ms(self.last_activity)?,
            unread: self.unread,
            status: from_text::<ChatStatus>(&self.status)?,
        })
    }
}

/// Board workers also belong to the current profile. Read only the dispatch
/// ledger, never a client-supplied list of run IDs or the global SO history.
pub async fn board_roots(chat_db: &Path) -> Result<Vec<String>, StoreError> {
    let Some(parent) = chat_db.parent() else {
        return Ok(Vec::new());
    };
    let db = sorcar_core::paths::db_path(parent);
    Ok(tokio::task::spawn_blocking(move || sorcar_core::store::dispatch_run_ids(&db)).await??)
}
