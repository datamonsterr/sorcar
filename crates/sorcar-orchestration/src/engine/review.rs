//! Review gate: `review`, `accept`, `reject` (ORCH-019/020/021).

use rusqlite::Connection;

use crate::backend::{SoBackend, SoSession};
use crate::engine::state::{complete_dispatch, get_dispatch, latest_dispatch};
use crate::engine::types::{
    AcceptInput, AcceptView, DispatchSelector, FileDiff, RejectInput, ReviewView,
};
use crate::engine::{Orchestrator, so_error};
use crate::error::{OrchError, Result, codes};
use crate::model::{Dispatch, TaskStatus, now_ms};
use crate::store::OrchStore;

/// Notice shown when SO cut the patch (ORCH-019).
pub(super) const TRUNCATED_NOTICE: &str = "diff truncated at 64 KiB";
/// Action offered when the patch was cut.
pub(super) const OPEN_WORKTREE_ACTION: &str = "open worktree";

fn select_dispatch(conn: &Connection, sel: &DispatchSelector) -> Result<Dispatch> {
    let pick = |s: &Option<String>| {
        s.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let d = match (pick(&sel.dispatch), pick(&sel.task)) {
        (Some(id), _) => get_dispatch(conn, &id)?,
        (None, Some(task)) => latest_dispatch(conn, &task)?
            .ok_or_else(|| OrchError::not_found(format!("Task {task} has no dispatch")))?,
        (None, None) => return Err(OrchError::invalid("--dispatch or --task is required")),
    };
    if let Some(run) = pick(&sel.run)
        && run != d.run_id
    {
        return Err(OrchError::invalid(format!(
            "Dispatch {} does not belong to run {run}",
            d.id
        )));
    }
    Ok(d)
}

fn require_live(d: &Dispatch) -> Result<()> {
    if d.status.is_live() {
        Ok(())
    } else {
        Err(OrchError::new(
            codes::CONFLICT,
            format!("Dispatch {} is already settled as {}", d.id, d.status),
        ))
    }
}

/// Splits a unified patch into per-file patches on `diff --git` headers.
pub(super) fn split_patch(patch: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    for line in patch.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let path = rest
                .trim_end()
                .rsplit_once(" b/")
                .map(|(_, b)| b.to_string())
                .unwrap_or_else(|| rest.trim_end().to_string());
            files.push(FileDiff {
                path,
                patch: String::new(),
            });
        }
        match files.last_mut() {
            Some(f) => f.patch.push_str(line),
            None if !line.trim().is_empty() => files.push(FileDiff {
                path: String::new(),
                patch: line.to_string(),
            }),
            None => {}
        }
    }
    files
}

impl<B: SoBackend> Orchestrator<B> {
    /// The diff of a dispatch's run from SO `get_run(diff: true)` (ORCH-019).
    pub async fn review(&self, sel: DispatchSelector) -> Result<ReviewView> {
        let d = self.with_store(|conn| select_dispatch(conn, &sel)).await?;
        let session = self
            .session_for(&d.run_id, d.so_session_id.as_deref())
            .await?;
        let info = session
            .get_run(&d.so_run_id, true)
            .await
            .map_err(so_error)?;
        let d = self
            .with_store(|conn| {
                let mut d = get_dispatch(conn, &d.id)?;
                let mut changed = false;
                if info.worktree.is_some() && d.worktree != info.worktree {
                    d.worktree.clone_from(&info.worktree);
                    changed = true;
                }
                if info.branch.is_some() && d.branch != info.branch {
                    d.branch.clone_from(&info.branch);
                    changed = true;
                }
                if changed {
                    OrchStore::new(conn).update_dispatch(&d)?;
                }
                Ok(d)
            })
            .await?;
        let diff = info.diff.unwrap_or_default();
        let truncated = diff.truncated;
        Ok(ReviewView {
            dispatch_id: d.id.clone(),
            task_id: d.task_id.clone(),
            so_run_id: d.so_run_id.clone(),
            state: info.state.as_str().to_string(),
            base: diff.base,
            branch: if diff.branch.is_empty() {
                d.branch.clone().unwrap_or_default()
            } else {
                diff.branch
            },
            stat: diff.stat,
            files: split_patch(&diff.patch),
            truncated,
            notice: truncated.then(|| TRUNCATED_NOTICE.to_string()),
            actions: if truncated {
                vec![OPEN_WORKTREE_ACTION.to_string()]
            } else {
                Vec::new()
            },
            worktree: d.worktree.clone(),
            checks: d.check_results.clone(),
            failed_checks: d.failed_checks.clone(),
            error: diff.error,
        })
    }

    /// Accepts a reviewed run through SO (merging when asked). On success the dispatch and task
    /// complete; on SO failure (e.g. a merge conflict naming files) nothing changes (ORCH-020).
    pub async fn accept(&self, input: AcceptInput) -> Result<AcceptView> {
        let d = self
            .with_store(|conn| {
                let d = select_dispatch(conn, &input.target)?;
                require_live(&d)?;
                Ok(d)
            })
            .await?;
        let session = self
            .session_for(&d.run_id, d.so_session_id.as_deref())
            .await?;
        let out = session
            .accept(&d.so_run_id, input.merge)
            .await
            .map_err(so_error)?;
        self.with_store(|conn| {
            let mut d = get_dispatch(conn, &d.id)?;
            d.so_state = "succeeded".to_string();
            if d.status.is_live() {
                complete_dispatch(conn, &mut d, None)?;
            } else {
                OrchStore::new(conn).update_dispatch(&d)?;
            }
            Ok(())
        })
        .await?;
        Ok(AcceptView {
            dispatch_id: d.id,
            task_id: d.task_id,
            merged: out.merged,
            branch: out.branch.or(d.branch),
            merge_command: out.merge_command,
            note: out.note,
        })
    }

    /// Rejects a reviewed run with feedback; SO resumes the same session and the task is back
    /// to dispatched (ORCH-021). Blank feedback is refused before calling SO.
    pub async fn reject(&self, input: RejectInput) -> Result<Dispatch> {
        if input.feedback.trim().is_empty() {
            return Err(OrchError::invalid("--feedback must not be blank"));
        }
        let d = self
            .with_store(|conn| {
                let d = select_dispatch(conn, &input.target)?;
                require_live(&d)?;
                Ok(d)
            })
            .await?;
        let session = self
            .session_for(&d.run_id, d.so_session_id.as_deref())
            .await?;
        session
            .reject(&d.so_run_id, &input.feedback)
            .await
            .map_err(so_error)?;
        self.with_store(|conn| {
            let store = OrchStore::new(conn);
            let mut d = get_dispatch(conn, &d.id)?;
            d.so_state = "running".to_string();
            d.review_blocked = false;
            d.failed_checks.clear();
            d.check_results.clear();
            store.update_dispatch(&d)?;
            if let Some(mut task) = store.get_task(&d.task_id)?
                && task.status != TaskStatus::Dispatched
            {
                task.status = TaskStatus::Dispatched;
                task.updated_at = now_ms();
                store.update_task(&task)?;
            }
            Ok(d)
        })
        .await
    }
}
