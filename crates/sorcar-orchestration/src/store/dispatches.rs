use rusqlite::{OptionalExtension, Row, params};
use sorcar_core::{DispatchId, RunId, SoRunId, TaskId};

use crate::error::Result;
use crate::model::{Dispatch, DispatchStatus, WorktreeMode};

use super::{OrchStore, map_insert_err, parse_enum, parse_json, to_u32};

const DISPATCH_COLS: &str =
    "id, task_id, run_id, so_run_id, so_session_id, status, so_state, attempt,
    harness, account, model, worktree_mode, cwd, worktree, branch, warnings, review, checks,
    review_blocked, failed_checks, check_results, result, created_at, finished_at";

impl<'c> OrchStore<'c> {
    /// Inserts a new dispatch record.
    pub fn insert_dispatch(&self, d: &Dispatch) -> Result<()> {
        let warnings = serde_json::to_string(&d.warnings)?;
        let checks = serde_json::to_string(&d.checks)?;
        let failed_checks = serde_json::to_string(&d.failed_checks)?;
        let check_results = serde_json::to_string(&d.check_results)?;
        self.conn
            .execute(
                "INSERT INTO orch_dispatches (
                    id, task_id, run_id, so_run_id, so_session_id, status, so_state, attempt,
                    harness, account, model, worktree_mode, cwd, worktree, branch, warnings,
                    review, checks, review_blocked, failed_checks, check_results, result,
                    created_at, finished_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
                params![
                    d.id,
                    d.task_id,
                    d.run_id,
                    d.so_run_id,
                    d.so_session_id,
                    d.status.as_str(),
                    d.so_state,
                    i64::from(d.attempt),
                    d.harness,
                    d.account,
                    d.model,
                    d.worktree_mode.as_str(),
                    d.cwd,
                    d.worktree,
                    d.branch,
                    warnings,
                    i64::from(d.review),
                    checks,
                    i64::from(d.review_blocked),
                    failed_checks,
                    check_results,
                    d.result,
                    d.created_at,
                    d.finished_at,
                ],
            )
            .map_err(|e| map_insert_err(e, || format!("dispatch {} already exists", d.id)))?;
        Ok(())
    }

    /// Fetches a dispatch by id.
    pub fn get_dispatch(&self, id: &DispatchId) -> Result<Option<Dispatch>> {
        let sql = format!("SELECT {DISPATCH_COLS} FROM orch_dispatches WHERE id = ?1");
        Ok(self
            .conn
            .query_row(&sql, [id], row_to_dispatch)
            .optional()?)
    }

    /// Updates a dispatch's mutable fields.
    pub fn update_dispatch(&self, d: &Dispatch) -> Result<()> {
        let warnings = serde_json::to_string(&d.warnings)?;
        let checks = serde_json::to_string(&d.checks)?;
        let failed_checks = serde_json::to_string(&d.failed_checks)?;
        let check_results = serde_json::to_string(&d.check_results)?;
        self.conn.execute(
            "UPDATE orch_dispatches
             SET so_run_id = ?1, so_session_id = ?2, status = ?3, so_state = ?4,
                 worktree = ?5, branch = ?6, warnings = ?7, review = ?8, checks = ?9,
                 review_blocked = ?10, failed_checks = ?11, check_results = ?12,
                 result = ?13, finished_at = ?14
             WHERE id = ?15",
            params![
                d.so_run_id,
                d.so_session_id,
                d.status.as_str(),
                d.so_state,
                d.worktree,
                d.branch,
                warnings,
                i64::from(d.review),
                checks,
                i64::from(d.review_blocked),
                failed_checks,
                check_results,
                d.result,
                d.finished_at,
                d.id,
            ],
        )?;
        Ok(())
    }

    /// Lists all dispatches for a task in attempt order.
    pub fn list_dispatches_for_task(&self, task_id: &TaskId) -> Result<Vec<Dispatch>> {
        let sql = format!(
            "SELECT {DISPATCH_COLS} FROM orch_dispatches WHERE task_id = ?1 ORDER BY attempt ASC, rowid ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([task_id], row_to_dispatch)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Lists all dispatches for a run in creation order.
    pub fn list_dispatches_for_run(&self, run_id: &RunId) -> Result<Vec<Dispatch>> {
        let sql = format!(
            "SELECT {DISPATCH_COLS} FROM orch_dispatches WHERE run_id = ?1 ORDER BY created_at ASC, rowid ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([run_id], row_to_dispatch)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Lists all live dispatches (`status = 'dispatched'`) across all runs.
    pub fn list_live_dispatches(&self) -> Result<Vec<Dispatch>> {
        let sql = format!(
            "SELECT {DISPATCH_COLS} FROM orch_dispatches WHERE status = 'dispatched' ORDER BY created_at ASC, rowid ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_dispatch)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Finds a dispatch by its SO run id.
    pub fn find_dispatch_by_so_run_id(&self, so_run_id: &SoRunId) -> Result<Option<Dispatch>> {
        let sql = format!("SELECT {DISPATCH_COLS} FROM orch_dispatches WHERE so_run_id = ?1");
        Ok(self
            .conn
            .query_row(&sql, [so_run_id], row_to_dispatch)
            .optional()?)
    }
}

fn row_to_dispatch(row: &Row<'_>) -> rusqlite::Result<Dispatch> {
    let status_str: String = row.get(5)?;
    let status = parse_enum(&status_str, DispatchStatus::parse, "DispatchStatus")
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let attempt = to_u32(row.get::<_, i64>(7)?, "attempt")
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let wt_str: String = row.get(11)?;
    let worktree_mode = parse_enum(&wt_str, WorktreeMode::parse, "WorktreeMode")
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let warnings = parse_json(&row.get::<_, String>(15)?)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let checks = parse_json(&row.get::<_, String>(17)?)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let failed_checks = parse_json(&row.get::<_, String>(19)?)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let check_results = parse_json(&row.get::<_, String>(20)?)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;

    Ok(Dispatch {
        id: row.get(0)?,
        task_id: row.get(1)?,
        run_id: row.get(2)?,
        so_run_id: row.get(3)?,
        so_session_id: row.get(4)?,
        status,
        so_state: row.get(6)?,
        attempt,
        harness: row.get(8)?,
        account: row.get(9)?,
        model: row.get(10)?,
        worktree_mode,
        cwd: row.get(12)?,
        worktree: row.get(13)?,
        branch: row.get(14)?,
        warnings,
        review: row.get::<_, i64>(16)? != 0,
        checks,
        review_blocked: row.get::<_, i64>(18)? != 0,
        failed_checks,
        check_results,
        result: row.get(21)?,
        created_at: row.get(22)?,
        finished_at: row.get(23)?,
    })
}
