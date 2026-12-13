//! The SQLite store: projects, workspaces and app state, with schema migrations.

mod migrations;
mod selectors;
#[cfg(test)]
mod tests;

use std::fmt;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::naming;
use crate::types::{Project, ProjectId, ProjectKind, Workspace, WorkspaceId, WorkspaceSelector};
use crate::{CoreError, ErrorCode, error::Result};

pub use migrations::{Migrations, open_sqlite, open_sqlite_in_memory};
pub use selectors::selector_suggestions;

const ACTIVE_WORKSPACE_KEY: &str = "active_workspace_id";
const FILE_PRAGMAS: &[&str] = &[
    "PRAGMA foreign_keys = ON;",
    "PRAGMA busy_timeout = 5000;",
    "PRAGMA journal_mode = WAL;",
];
const MEMORY_PRAGMAS: &[&str] = &["PRAGMA foreign_keys = ON;", "PRAGMA busy_timeout = 5000;"];

/// SQLite-backed persistence for sorcar projects, workspaces and app state.
pub struct Store {
    conn: Connection,
}

impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

impl Store {
    /// Opens (or creates) the SQLite database at `path` and runs any pending migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = open_sqlite(path, FILE_PRAGMAS, &migrations::MIGRATIONS)?;
        Ok(Self { conn })
    }

    /// Opens an ephemeral in-memory SQLite database and runs all migrations.
    pub fn open_in_memory() -> Result<Self> {
        let conn = open_sqlite_in_memory(MEMORY_PRAGMAS, &migrations::MIGRATIONS)?;
        Ok(Self { conn })
    }

    /// The underlying connection, for crates that own tables added through [`migrations`]
    /// (orchestration). Callers must not change the schema.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Returns the current SQLite `PRAGMA user_version` schema version.
    pub fn schema_version(&self) -> Result<u32> {
        Ok(self.conn.pragma_query_one::<u32>(None, "user_version")?)
    }

    /// Inserts a new project. Fails with [`ErrorCode::Conflict`] if a project with the same id exists.
    pub fn insert_project(&self, project: &Project) -> Result<()> {
        let name = naming::sanitize_display_name(&project.name).ok_or_else(|| {
            CoreError::new(ErrorCode::InvalidArgument, "project name must not be empty")
        })?;
        let root = project.root.to_string_lossy();
        let res = self.conn.execute(
            "INSERT INTO projects (id, name, root, kind, default_base) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                project.id.as_str(),
                name,
                root.as_ref(),
                project.kind.as_str(),
                project.default_base.as_deref(),
            ],
        );
        match res {
            Ok(_) => Ok(()),
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Err(CoreError::new(
                    ErrorCode::Conflict,
                    format!("project '{}' already exists", project.id.as_str()),
                ))
            }
            Err(err) => Err(err.into()),
        }
    }

    /// Lists all registered projects in insertion order.
    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, root, kind, default_base FROM projects ORDER BY rowid ASC",
        )?;
        let rows = stmt.query_map([], row_to_project)?;
        let mut projects = Vec::new();
        for row in rows {
            projects.push(row?);
        }
        Ok(projects)
    }

    /// Returns a project by id, or `None` if it does not exist.
    pub fn get_project(&self, id: &ProjectId) -> Result<Option<Project>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, root, kind, default_base FROM projects WHERE id = ?1")?;
        stmt.query_row([id.as_str()], row_to_project)
            .optional()
            .map_err(CoreError::from)
    }

    /// Removes a project and all of its workspaces. Returns `true` if the project existed.
    pub fn remove_project(&self, id: &ProjectId) -> Result<bool> {
        if let Some(active_id) = self.get_active_workspace_id()?
            && let Some(active_ws) = self.get_workspace(&active_id)?
            && active_ws.project_id == *id
        {
            self.set_active_workspace(None)?;
        }
        let changed = self
            .conn
            .execute("DELETE FROM projects WHERE id = ?1", [id.as_str()])?;
        Ok(changed > 0)
    }

    /// Inserts or updates a workspace. Sanitises the display name before storing (WS-003).
    pub fn upsert_workspace(&self, workspace: &Workspace) -> Result<()> {
        let clean_name =
            sanitize_stored_workspace_name(&workspace.name, workspace.branch.as_deref())?;
        let path = workspace.path.to_string_lossy();
        let res = self.conn.execute(
            "INSERT INTO workspaces (id, project_id, name, name_pinned, branch, path, is_main, missing, unread)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
                 project_id = excluded.project_id,
                 name = excluded.name,
                 name_pinned = excluded.name_pinned,
                 branch = excluded.branch,
                 path = excluded.path,
                 is_main = excluded.is_main,
                 missing = excluded.missing,
                 unread = excluded.unread",
            params![
                workspace.id.as_str(),
                workspace.project_id.as_str(),
                clean_name,
                i32::from(workspace.name_pinned),
                workspace.branch.as_deref(),
                path.as_ref(),
                i32::from(workspace.is_main),
                i32::from(workspace.missing),
                i32::from(workspace.unread),
            ],
        );
        match res {
            Ok(_) => Ok(()),
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Err(CoreError::new(
                    ErrorCode::NotFound,
                    format!(
                        "owning project '{}' not found",
                        workspace.project_id.as_str()
                    ),
                ))
            }
            Err(err) => Err(err.into()),
        }
    }

    /// Lists workspaces, optionally filtered to a single project (`Some(project_id)`).
    pub fn list_workspaces(&self, project_id: Option<&ProjectId>) -> Result<Vec<Workspace>> {
        let mut workspaces = Vec::new();
        match project_id {
            Some(pid) => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, project_id, name, name_pinned, branch, path, is_main, missing, unread
                     FROM workspaces WHERE project_id = ?1 ORDER BY is_main DESC, rowid ASC",
                )?;
                for row in stmt.query_map([pid.as_str()], row_to_workspace)? {
                    workspaces.push(row?);
                }
            }
            None => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, project_id, name, name_pinned, branch, path, is_main, missing, unread
                     FROM workspaces ORDER BY is_main DESC, rowid ASC",
                )?;
                for row in stmt.query_map([], row_to_workspace)? {
                    workspaces.push(row?);
                }
            }
        }
        Ok(workspaces)
    }

    /// Returns a workspace by id, or `None` if it does not exist.
    pub fn get_workspace(&self, id: &WorkspaceId) -> Result<Option<Workspace>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project_id, name, name_pinned, branch, path, is_main, missing, unread
             FROM workspaces WHERE id = ?1",
        )?;
        stmt.query_row([id.as_str()], row_to_workspace)
            .optional()
            .map_err(CoreError::from)
    }

    /// Removes a workspace by id. Clears active workspace if it was active.
    pub fn remove_workspace(&self, id: &WorkspaceId) -> Result<bool> {
        if let Some(active_id) = self.get_active_workspace_id()?
            && active_id == *id
        {
            self.set_active_workspace(None)?;
        }
        let changed = self
            .conn
            .execute("DELETE FROM workspaces WHERE id = ?1", [id.as_str()])?;
        Ok(changed > 0)
    }

    /// Renames a workspace to `new_name` and pins the display name (`name_pinned = true`) (WS-011).
    ///
    /// Trims/sanitises `new_name`. Rejects empty/blank input with [`ErrorCode::InvalidArgument`]
    /// without altering the database.
    pub fn rename_workspace(&self, id: &WorkspaceId, new_name: &str) -> Result<Workspace> {
        let Some(clean) = naming::sanitize_display_name(new_name) else {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "workspace name must not be empty",
            ));
        };
        let changed = self.conn.execute(
            "UPDATE workspaces SET name = ?1, name_pinned = 1 WHERE id = ?2",
            params![clean, id.as_str()],
        )?;
        if changed == 0 {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!("workspace '{}' not found", id.as_str()),
            ));
        }
        self.get_workspace(id)?.ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("workspace '{}' not found", id.as_str()),
            )
        })
    }

    /// Clears `name_pinned` so the workspace display name follows its checked-out branch again (WS-011).
    pub fn clear_workspace_name_pin(&self, id: &WorkspaceId) -> Result<Workspace> {
        let ws = self.get_workspace(id)?.ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("workspace '{}' not found", id.as_str()),
            )
        })?;
        let unpinned_name = ws
            .branch
            .as_deref()
            .and_then(naming::sanitize_display_name)
            .or_else(|| {
                ws.path
                    .file_name()
                    .and_then(|n| naming::sanitize_display_name(&n.to_string_lossy()))
            })
            .unwrap_or_else(|| "workspace".to_owned());
        self.conn.execute(
            "UPDATE workspaces SET name = ?1, name_pinned = 0 WHERE id = ?2",
            params![unpinned_name, id.as_str()],
        )?;
        self.get_workspace(id)?.ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("workspace '{}' not found", id.as_str()),
            )
        })
    }

    /// Sets or clears the unread marker on a workspace (WS-021).
    pub fn set_unread(&self, id: &WorkspaceId, unread: bool) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE workspaces SET unread = ?1 WHERE id = ?2",
            params![i32::from(unread), id.as_str()],
        )?;
        if changed == 0 {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!("workspace '{}' not found", id.as_str()),
            ));
        }
        Ok(())
    }

    /// Sets (or clears with `None`) the active workspace id in `app_state`.
    pub fn set_active_workspace(&self, id: Option<&WorkspaceId>) -> Result<()> {
        match id {
            Some(ws_id) => {
                if self.get_workspace(ws_id)?.is_none() {
                    return Err(CoreError::new(
                        ErrorCode::NotFound,
                        format!("workspace '{}' not found", ws_id.as_str()),
                    ));
                }
                self.set_app_state(ACTIVE_WORKSPACE_KEY, ws_id.as_str())
            }
            None => {
                self.remove_app_state(ACTIVE_WORKSPACE_KEY)?;
                Ok(())
            }
        }
    }

    /// Returns the active workspace id if set and still present in `workspaces`.
    pub fn get_active_workspace_id(&self) -> Result<Option<WorkspaceId>> {
        let Some(raw) = self.get_app_state(ACTIVE_WORKSPACE_KEY)? else {
            return Ok(None);
        };
        let id = WorkspaceId(raw);
        if self.get_workspace(&id)?.is_some() {
            Ok(Some(id))
        } else {
            Ok(None)
        }
    }

    /// Returns the active workspace if set.
    pub fn get_active_workspace(&self) -> Result<Option<Workspace>> {
        let Some(id) = self.get_active_workspace_id()? else {
            return Ok(None);
        };
        self.get_workspace(&id)
    }

    /// Reads a raw string value from `app_state`.
    pub fn get_app_state(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT value FROM app_state WHERE key = ?1", [key], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .map_err(CoreError::from)
    }

    /// Inserts or updates a raw string value in `app_state`.
    pub fn set_app_state(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO app_state (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Deletes a key from `app_state`. Returns `true` if a row was removed.
    pub fn remove_app_state(&self, key: &str) -> Result<bool> {
        let changed = self
            .conn
            .execute("DELETE FROM app_state WHERE key = ?1", [key])?;
        Ok(changed > 0)
    }

    /// Reads and deserialises a JSON value from `app_state`.
    pub fn get_app_state_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let Some(raw) = self.get_app_state(key)? else {
            return Ok(None);
        };
        serde_json::from_str(&raw).map(Some).map_err(|e| {
            CoreError::new(ErrorCode::Store, format!("corrupt app_state '{key}': {e}"))
        })
    }

    /// Serialises and stores a JSON value in `app_state`.
    pub fn set_app_state_json<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let json = serde_json::to_string(value).map_err(|e| {
            CoreError::new(
                ErrorCode::Store,
                format!("serialize app_state '{key}': {e}"),
            )
        })?;
        self.set_app_state(key, &json)
    }

    /// Resolves a project selector by exact id, absolute root path, or exact name (WS-010).
    pub fn resolve_project(&self, raw: &str) -> Result<Project> {
        selectors::resolve_project(self, raw)
    }

    /// Parses and resolves a workspace selector string (WS-010).
    pub fn resolve_workspace(&self, selector: &str, cwd: Option<&Path>) -> Result<Workspace> {
        selectors::resolve(self, selector, cwd)
    }

    /// Resolves a pre-parsed [`WorkspaceSelector`] (WS-010).
    pub fn resolve_workspace_selector(
        &self,
        selector: &WorkspaceSelector,
        cwd: Option<&Path>,
    ) -> Result<Workspace> {
        selectors::resolve_parsed(self, selector, cwd)
    }
}

fn sanitize_stored_workspace_name(name: &str, branch: Option<&str>) -> Result<String> {
    if let Some(clean) = naming::sanitize_display_name(name) {
        return Ok(clean);
    }
    if let Some(b) = branch.and_then(naming::sanitize_display_name) {
        return Ok(b);
    }
    Err(CoreError::new(
        ErrorCode::InvalidArgument,
        "workspace name must not be empty",
    ))
}

fn row_to_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let root: String = row.get(2)?;
    let kind_raw: String = row.get(3)?;
    let default_base: Option<String> = row.get(4)?;
    let kind = ProjectKind::parse(&kind_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(Project {
        id: ProjectId(id),
        name,
        root: PathBuf::from(root),
        kind,
        default_base,
    })
}

fn row_to_workspace(row: &rusqlite::Row<'_>) -> rusqlite::Result<Workspace> {
    let id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let name: String = row.get(2)?;
    let name_pinned: i32 = row.get(3)?;
    let branch: Option<String> = row.get(4)?;
    let path: String = row.get(5)?;
    let is_main: i32 = row.get(6)?;
    let missing: i32 = row.get(7)?;
    let unread: i32 = row.get(8)?;
    Ok(Workspace {
        id: WorkspaceId(id),
        project_id: ProjectId(project_id),
        name,
        name_pinned: name_pinned != 0,
        branch,
        path: PathBuf::from(path),
        is_main: is_main != 0,
        missing: missing != 0,
        unread: unread != 0,
        so_owner: None,
    })
}

/// SO runs dispatched from this profile, including completed Board workers.
/// Reading the worker list must never create or migrate an absent Board store.
pub fn dispatch_run_ids(db: &Path) -> Result<Vec<String>> {
    if !db.try_exists()? {
        return Ok(Vec::new());
    }
    let conn = Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stmt =
        conn.prepare("SELECT DISTINCT so_run_id FROM orch_dispatches WHERE so_run_id IS NOT NULL")?;
    Ok(stmt
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}
