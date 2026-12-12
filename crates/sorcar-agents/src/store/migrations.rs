//! Versioned SQLite schema migrations for `chats.db`.

use sorcar_core::store::Migrations;

/// Ordered list of SQL migrations for `chats.db`.
pub(super) const CHAT_MIGRATIONS: Migrations = Migrations {
    name: "chats",
    steps: &[r#"
CREATE TABLE IF NOT EXISTS chats (
    id TEXT PRIMARY KEY,
    workspace TEXT NOT NULL,
    title TEXT NOT NULL,
    harness TEXT,
    account TEXT,
    model TEXT,
    run_id TEXT,
    first_message TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_activity INTEGER NOT NULL,
    unread INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS turns (
    chat_id TEXT NOT NULL,
    id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    at INTEGER NOT NULL,
    text TEXT NOT NULL,
    kind TEXT NOT NULL,
    send TEXT NOT NULL,
    error TEXT,
    not_answered INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (chat_id, id)
);
CREATE TABLE IF NOT EXISTS queue (
    chat_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    id TEXT NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (chat_id, id)
);
"#],
};
