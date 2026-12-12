//! Ordered, idempotent SQLite schema migrations tracked via `PRAGMA user_version`.

use rusqlite::Connection;

use crate::{CoreError, ErrorCode, error::Result};

/// Ordered list of SQL migrations. Version N corresponds to `MIGRATIONS[N - 1]`.
pub(super) const MIGRATIONS: &[&str] = &[
    r#"
    CREATE TABLE projects (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        root TEXT NOT NULL,
        kind TEXT NOT NULL CHECK (kind IN ('repo', 'folder')),
        default_base TEXT
    );
    CREATE INDEX idx_projects_root ON projects(root);

    CREATE TABLE workspaces (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        name_pinned INTEGER NOT NULL DEFAULT 0 CHECK (name_pinned IN (0, 1)),
        branch TEXT,
        path TEXT NOT NULL,
        is_main INTEGER NOT NULL DEFAULT 0 CHECK (is_main IN (0, 1)),
        missing INTEGER NOT NULL DEFAULT 0 CHECK (missing IN (0, 1)),
        unread INTEGER NOT NULL DEFAULT 0 CHECK (unread IN (0, 1))
    );
    CREATE INDEX idx_workspaces_project ON workspaces(project_id);
    CREATE INDEX idx_workspaces_path ON workspaces(path);

    CREATE TABLE app_state (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    "#,
    include_str!("migrations/0002_orchestration.sql"),
];

/// Applies any pending migrations up to `MIGRATIONS.len()`, updating `PRAGMA user_version`.
pub(super) fn migrate(conn: &mut Connection) -> Result<()> {
    let current = conn.pragma_query_one::<u32>(None, "user_version")?;
    let target = u32::try_from(MIGRATIONS.len())
        .map_err(|_| CoreError::new(ErrorCode::Store, "migration count exceeds u32::MAX"))?;

    if current > target {
        return Err(CoreError::new(
            ErrorCode::Store,
            format!("database schema version {current} is newer than supported version {target}"),
        ));
    }
    if current == target {
        return Ok(());
    }

    let tx = conn.transaction()?;
    for (idx, sql) in MIGRATIONS.iter().enumerate() {
        let version = u32::try_from(idx + 1)
            .map_err(|_| CoreError::new(ErrorCode::Store, "migration index exceeds u32::MAX"))?;
        if version > current {
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", version)?;
        }
    }
    tx.commit()?;
    Ok(())
}
