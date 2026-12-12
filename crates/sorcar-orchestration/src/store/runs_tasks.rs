use rusqlite::{OptionalExtension, Row, params};
use sorcar_core::{RunId, TaskId};

use crate::error::Result;
use crate::model::{Run, RunStatus, Task, TaskStatus};

use super::{OrchStore, map_insert_err, parse_enum, parse_json, to_u32};

const RUN_COLS: &str = "id, objective, coordinator, status, so_session_id, cwd, created_at";
const TASK_COLS: &str = "id, run_id, title, spec, display_name, status, deps, parent, result, note, attempt_series, created_at, updated_at";

impl<'c> OrchStore<'c> {
    /// Inserts a new orchestration run.
    pub fn insert_run(&self, run: &Run) -> Result<()> {
        let sql = "INSERT INTO orch_runs (id, objective, coordinator, status, so_session_id, cwd, created_at)
                   VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
        self.conn
            .execute(
                sql,
                params![
                    run.id,
                    run.objective,
                    run.coordinator,
                    run.status.as_str(),
                    run.so_session_id,
                    run.cwd,
                    run.created_at,
                ],
            )
            .map_err(|e| map_insert_err(e, || format!("run {} already exists", run.id)))?;
        Ok(())
    }

    /// Fetches a run by id.
    pub fn get_run(&self, id: &RunId) -> Result<Option<Run>> {
        let sql = format!("SELECT {RUN_COLS} FROM orch_runs WHERE id = ?1");
        Ok(self.conn.query_row(&sql, [id], row_to_run).optional()?)
    }

    /// Lists all runs, newest first.
    pub fn list_runs(&self) -> Result<Vec<Run>> {
        let sql = format!("SELECT {RUN_COLS} FROM orch_runs ORDER BY created_at DESC, rowid DESC");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_run)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Updates an existing run's mutable fields (`status`, `so_session_id`, `cwd`, `objective`).
    pub fn update_run(&self, run: &Run) -> Result<()> {
        self.conn.execute(
            "UPDATE orch_runs SET objective = ?1, status = ?2, so_session_id = ?3, cwd = ?4 WHERE id = ?5",
            params![
                run.objective,
                run.status.as_str(),
                run.so_session_id,
                run.cwd,
                run.id,
            ],
        )?;
        Ok(())
    }

    /// Inserts a task and its dependency edges.
    pub fn insert_task(&self, task: &Task) -> Result<()> {
        let deps_json = serde_json::to_string(&task.deps)?;
        self.conn
            .execute(
                "INSERT INTO orch_tasks (id, run_id, title, spec, display_name, status, deps, parent, result, note, attempt_series, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    task.id,
                    task.run_id,
                    task.title,
                    task.spec,
                    task.display_name,
                    task.status.as_str(),
                    deps_json,
                    task.parent,
                    task.result,
                    task.note,
                    i64::from(task.attempt_series),
                    task.created_at,
                    task.updated_at,
                ],
            )
            .map_err(|e| map_insert_err(e, || format!("task {} already exists", task.id)))?;
        self.sync_task_deps_table(&task.id, &task.deps)?;
        Ok(())
    }

    /// Fetches a task by id.
    pub fn get_task(&self, id: &TaskId) -> Result<Option<Task>> {
        let sql = format!("SELECT {TASK_COLS} FROM orch_tasks WHERE id = ?1");
        Ok(self.conn.query_row(&sql, [id], row_to_task).optional()?)
    }

    /// Updates a task's fields (excluding dependency edges; use [`OrchStore::replace_deps`]).
    pub fn update_task(&self, task: &Task) -> Result<()> {
        self.conn.execute(
            "UPDATE orch_tasks
             SET title = ?1, spec = ?2, display_name = ?3, status = ?4, parent = ?5,
                 result = ?6, note = ?7, attempt_series = ?8, updated_at = ?9
             WHERE id = ?10",
            params![
                task.title,
                task.spec,
                task.display_name,
                task.status.as_str(),
                task.parent,
                task.result,
                task.note,
                i64::from(task.attempt_series),
                task.updated_at,
                task.id,
            ],
        )?;
        Ok(())
    }

    /// Lists tasks filtered by optional `run_id` and/or `status`, ordered oldest first.
    pub fn list_tasks(
        &self,
        run_id: Option<&RunId>,
        status: Option<TaskStatus>,
    ) -> Result<Vec<Task>> {
        match (run_id, status) {
            (Some(r), Some(s)) => {
                let sql = format!(
                    "SELECT {TASK_COLS} FROM orch_tasks WHERE run_id = ?1 AND status = ?2 ORDER BY created_at ASC, rowid ASC"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(params![r, s.as_str()], row_to_task)?;
                rows.collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(Into::into)
            }
            (Some(r), None) => {
                let sql = format!(
                    "SELECT {TASK_COLS} FROM orch_tasks WHERE run_id = ?1 ORDER BY created_at ASC, rowid ASC"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map([r], row_to_task)?;
                rows.collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(Into::into)
            }
            (None, Some(s)) => {
                let sql = format!(
                    "SELECT {TASK_COLS} FROM orch_tasks WHERE status = ?1 ORDER BY created_at ASC, rowid ASC"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map([s.as_str()], row_to_task)?;
                rows.collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(Into::into)
            }
            (None, None) => {
                let sql = format!(
                    "SELECT {TASK_COLS} FROM orch_tasks ORDER BY created_at ASC, rowid ASC"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map([], row_to_task)?;
                rows.collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(Into::into)
            }
        }
    }

    /// Reads dependency task ids for `task_id` from `orch_task_deps`.
    pub fn get_deps(&self, task_id: &TaskId) -> Result<Vec<TaskId>> {
        let mut stmt = self
            .conn
            .prepare("SELECT dep_id FROM orch_task_deps WHERE task_id = ?1 ORDER BY rowid ASC")?;
        let rows = stmt.query_map([task_id], |row| row.get::<_, TaskId>(0))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Replaces the dependency list for `task_id` in both `orch_tasks` and `orch_task_deps`.
    pub fn replace_deps(&self, task_id: &TaskId, deps: &[TaskId]) -> Result<()> {
        let deps_json = serde_json::to_string(deps)?;
        self.conn.execute(
            "UPDATE orch_tasks SET deps = ?1 WHERE id = ?2",
            params![deps_json, task_id],
        )?;
        self.sync_task_deps_table(task_id, deps)
    }

    fn sync_task_deps_table(&self, task_id: &TaskId, deps: &[TaskId]) -> Result<()> {
        self.conn
            .execute("DELETE FROM orch_task_deps WHERE task_id = ?1", [task_id])?;
        let mut stmt = self
            .conn
            .prepare("INSERT INTO orch_task_deps (task_id, dep_id) VALUES (?1, ?2)")?;
        for dep_id in deps {
            stmt.execute(params![task_id, dep_id])?;
        }
        Ok(())
    }
}

fn row_to_run(row: &Row<'_>) -> rusqlite::Result<Run> {
    let status_str: String = row.get(3)?;
    let status = parse_enum(&status_str, RunStatus::parse, "RunStatus")
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    Ok(Run {
        id: row.get(0)?,
        objective: row.get(1)?,
        coordinator: row.get(2)?,
        status,
        so_session_id: row.get(4)?,
        cwd: row.get(5)?,
        created_at: row.get(6)?,
    })
}

fn row_to_task(row: &Row<'_>) -> rusqlite::Result<Task> {
    let status_str: String = row.get(5)?;
    let status = parse_enum(&status_str, TaskStatus::parse, "TaskStatus")
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let deps_json: String = row.get(6)?;
    let deps: Vec<TaskId> =
        parse_json(&deps_json).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let series_raw: i64 = row.get(10)?;
    let attempt_series = to_u32(series_raw, "attempt_series")
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    Ok(Task {
        id: row.get(0)?,
        run_id: row.get(1)?,
        title: row.get(2)?,
        spec: row.get(3)?,
        display_name: row.get(4)?,
        status,
        deps,
        parent: row.get(7)?,
        result: row.get(8)?,
        note: row.get(9)?,
        attempt_series,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}
