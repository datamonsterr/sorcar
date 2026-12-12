//! Ordered, idempotent SQLite schema migrations tracked via `PRAGMA user_version`.

use std::path::Path;

use rusqlite::Connection;

use crate::{CoreError, ErrorCode, error::Result};

/// Versioned SQLite schema migrations tracked via `PRAGMA user_version`.
#[derive(Debug, Clone, Copy)]
pub struct Migrations {
    /// Human-readable store name for error messages (e.g. `"sorcar"`, `"chats"`).
    pub name: &'static str,
    /// Ordered list of SQL migrations. Version `N` corresponds to `steps[N - 1]`.
    pub steps: &'static [&'static str],
}

impl Migrations {
    /// Number of migration steps.
    pub const fn len(&self) -> usize {
        self.steps.len()
    }

    /// Returns `true` if there are no migration steps.
    pub const fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Applies any pending migrations up to `self.steps.len()`, updating `PRAGMA user_version`.
    pub fn apply(&self, conn: &mut Connection) -> Result<()> {
        let current = conn.pragma_query_one::<u32>(None, "user_version")?;
        let target = u32::try_from(self.steps.len()).map_err(|_| {
            CoreError::new(
                ErrorCode::Store,
                format!("{} migration count exceeds u32::MAX", self.name),
            )
        })?;

        if current > target {
            return Err(CoreError::new(
                ErrorCode::Store,
                format!(
                    "{} database schema version {current} is newer than supported version {target}",
                    self.name
                ),
            ));
        }
        if current == target {
            return Ok(());
        }

        let tx = conn.transaction()?;
        for (idx, sql) in self.steps.iter().enumerate() {
            let version = u32::try_from(idx + 1).map_err(|_| {
                CoreError::new(
                    ErrorCode::Store,
                    format!("{} migration index exceeds u32::MAX", self.name),
                )
            })?;
            if version > current {
                tx.execute_batch(sql)?;
                tx.pragma_update(None, "user_version", version)?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

/// Opens (or creates) a SQLite database at `path`, executes `pragmas`, and applies `migrations`.
///
/// Creates missing parent directories automatically.
pub fn open_sqlite(
    path: impl AsRef<Path>,
    pragmas: &[&str],
    migrations: &Migrations,
) -> Result<Connection> {
    let path = path.as_ref();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut conn = Connection::open(path)?;
    configure_and_migrate(&mut conn, pragmas, migrations)?;
    Ok(conn)
}

/// Opens an ephemeral in-memory SQLite database, executes `pragmas`, and applies `migrations`.
pub fn open_sqlite_in_memory(pragmas: &[&str], migrations: &Migrations) -> Result<Connection> {
    let mut conn = Connection::open_in_memory()?;
    configure_and_migrate(&mut conn, pragmas, migrations)?;
    Ok(conn)
}

fn configure_and_migrate(
    conn: &mut Connection,
    pragmas: &[&str],
    migrations: &Migrations,
) -> Result<()> {
    for pragma in pragmas {
        conn.execute_batch(pragma)?;
    }
    migrations.apply(conn)
}

/// Ordered list of SQL migrations for `sorcar.db`. Version N corresponds to `MIGRATIONS.steps[N - 1]`.
pub(super) const MIGRATIONS: Migrations = Migrations {
    name: "sorcar",
    steps: &[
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
    ],
};

#[cfg(test)]
mod tests {
    use super::{Migrations, open_sqlite};
    use crate::ErrorCode;

    #[test]
    fn qual_008_core_runner_sets_user_version() {
        const TEST_MIGRATIONS: Migrations = Migrations {
            name: "test",
            steps: &[
                "CREATE TABLE items (id INTEGER PRIMARY KEY, val TEXT NOT NULL);",
                "ALTER TABLE items ADD COLUMN extra TEXT;",
            ],
        };

        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sub").join("test.db");

        // First open applies all steps and sets PRAGMA user_version.
        let conn = open_sqlite(&db, &["PRAGMA journal_mode = WAL;"], &TEST_MIGRATIONS).unwrap();
        let version: u32 = conn.pragma_query_one(None, "user_version").unwrap();
        assert_eq!(version, 2);
        conn.execute(
            "INSERT INTO items (id, val, extra) VALUES (1, 'a', 'b')",
            [],
        )
        .unwrap();
        drop(conn);

        // Reopen is a no-op and preserves existing data.
        let mut conn = open_sqlite(&db, &[], &TEST_MIGRATIONS).unwrap();
        let version: u32 = conn.pragma_query_one(None, "user_version").unwrap();
        assert_eq!(version, 2);
        let val: String = conn
            .query_row("SELECT val FROM items WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(val, "a");

        // A database with a newer user_version is refused.
        conn.pragma_update(None, "user_version", 99u32).unwrap();
        let err = TEST_MIGRATIONS.apply(&mut conn).unwrap_err();
        assert_eq!(err.code(), ErrorCode::Store);
    }
}
