//! SO events and start-up reconciliation (ORCH-010/011/013/015/018/028).

use rusqlite::Connection;
use serde_json::{Value, json};

use sorcar_core::DispatchId;

use crate::backend::{SoBackend, SoEvent, SoEventKind, SoRunInfo, SoRunState, SoSession};
use crate::engine::state::{
    complete_dispatch, escalate, get_task, insert_message, new_message, settle_terminal,
};
use crate::engine::types::ReconcileReport;
use crate::engine::{COORDINATOR, Orchestrator};
use crate::error::Result;
use crate::model::{Dispatch, DispatchStatus, MessageType, TaskStatus, now_ms};
use crate::store::OrchStore;

/// Follow-up an event needs outside the store lock.
enum Followup {
    None,
    /// The run finished (or may have); settle it, asking SO for what the event lacked.
    Terminal {
        dispatch: Box<Dispatch>,
        state: Option<SoRunState>,
        summary: Option<String>,
        error_kind: Option<String>,
    },
}

fn str_field(data: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| data.get(*k).and_then(Value::as_str))
        .map(str::to_string)
}

fn info_summary(info: &SoRunInfo) -> Option<String> {
    info.summary.clone().or_else(|| {
        info.result.as_ref().map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
    })
}

/// Records an escalation once per escalation episode of a dispatch (ORCH-015): only on the
/// transition into `escalated`, whichever of `escalated` / `state_changed` reports it first.
fn escalate_once(conn: &Connection, d: &mut Dispatch) -> Result<bool> {
    if !d.status.is_live() || d.so_state == SoRunState::Escalated.as_str() {
        return Ok(false);
    }
    d.so_state = SoRunState::Escalated.as_str().to_string();
    OrchStore::new(conn).update_dispatch(d)?;
    let task = get_task(conn, &d.task_id)?;
    escalate(
        conn,
        d,
        format!("Worker escalated: {}", task.title),
        format!(
            "SO escalated run {} (task {}) after repeated stall nudges without progress.",
            d.so_run_id, d.task_id
        ),
    )?;
    Ok(true)
}

/// Applies the store side of one event. Returns the follow-up and whether the inbox changed.
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
fn apply_event(conn: &Connection, event: &SoEvent) -> Result<(Followup, bool)> {
    let store = OrchStore::new(conn);
    if !store.mark_event_seen(&event.id, event.ts_ms)? {
        return Ok((Followup::None, false));
    }
    let Some(so_run) = event.run_id.as_ref() else {
        return Ok((Followup::None, false));
    };
    let Some(mut d) = store.find_dispatch_by_so_run_id(so_run)? else {
        return Ok((Followup::None, false));
    };
    let data = &event.data;
    match &event.kind {
        SoEventKind::StateChanged | SoEventKind::RunFinished => {
            let state = str_field(data, &["to", "state"]).and_then(|s| SoRunState::parse(&s));
            match state {
                Some(s) if s.is_terminal() => {}
                None if event.kind == SoEventKind::RunFinished => {}
                None => return Ok((Followup::None, false)),
                Some(SoRunState::Escalated) => {
                    return Ok((Followup::None, escalate_once(conn, &mut d)?));
                }
                Some(s) => {
                    if !d.status.is_live() || d.so_state == s.as_str() {
                        return Ok((Followup::None, false));
                    }
                    d.so_state = s.as_str().to_string();
                    store.update_dispatch(&d)?;
                    if s != SoRunState::PendingReview {
                        return Ok((Followup::None, false));
                    }
                    let task = get_task(conn, &d.task_id)?;
                    let mut msg = new_message(
                        &d.run_id,
                        &format!("dispatch:{}", d.id),
                        COORDINATOR,
                        MessageType::Review,
                        format!("Ready for review: {}", task.title),
                        format!("SO run {} is waiting at the review gate.", d.so_run_id),
                    );
                    msg.task_id = Some(d.task_id.clone());
                    msg.dispatch_id = Some(d.id.clone());
                    msg.so_run_id = Some(d.so_run_id.clone());
                    msg.payload = json!({
                        "reviewBlocked": d.review_blocked,
                        "failedChecks": d.failed_checks,
                    });
                    insert_message(conn, msg)?;
                    return Ok((Followup::None, true));
                }
            }
            Ok((
                Followup::Terminal {
                    state,
                    summary: str_field(data, &["summary", "report"]),
                    error_kind: str_field(data, &["error_kind", "errorKind"]),
                    dispatch: Box::new(d),
                },
                false,
            ))
        }
        SoEventKind::QuestionAsked => {
            if !d.status.is_live() {
                return Ok((Followup::None, false));
            }
            d.so_state = SoRunState::Waiting.as_str().to_string();
            store.update_dispatch(&d)?;
            let options = data
                .get("options")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let mut msg = new_message(
                &d.run_id,
                &format!("dispatch:{}", d.id),
                COORDINATOR,
                MessageType::Question,
                "Question",
                str_field(data, &["question", "text"]).unwrap_or_default(),
            );
            msg.task_id = Some(d.task_id.clone());
            msg.dispatch_id = Some(d.id.clone());
            msg.so_run_id = Some(d.so_run_id.clone());
            msg.options = options;
            msg.payload = json!({ "via": "so", "soEventId": event.id });
            insert_message(conn, msg)?;
            Ok((Followup::None, true))
        }
        SoEventKind::QuestionAnswered => {
            for q in store.list_messages_for_run(&d.run_id, COORDINATOR, false)? {
                if q.msg_type == MessageType::Question
                    && !q.answered
                    && q.so_run_id.as_ref() == Some(so_run)
                {
                    store.mark_message_answered(&q.id)?;
                }
            }
            if d.status.is_live() && d.so_state == SoRunState::Waiting.as_str() {
                d.so_state = SoRunState::Running.as_str().to_string();
                store.update_dispatch(&d)?;
            }
            Ok((Followup::None, false))
        }
        SoEventKind::Escalated => Ok((Followup::None, escalate_once(conn, &mut d)?)),
        SoEventKind::WorktreeCreated => {
            if let Some(path) = str_field(data, &["path", "worktree"]) {
                d.worktree = Some(path);
            }
            if let Some(branch) = str_field(data, &["branch"]) {
                d.branch = Some(branch);
            }
            store.update_dispatch(&d)?;
            Ok((Followup::None, false))
        }
        SoEventKind::WorktreeRemoved => {
            d.worktree = None;
            store.update_dispatch(&d)?;
            Ok((Followup::None, false))
        }
        SoEventKind::CheckResult => {
            let Some(name) = str_field(data, &["name"]) else {
                return Ok((Followup::None, false));
            };
            let ok = data.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let entry = json!({
                "name": name,
                "ok": ok,
                "detail": data.get("detail").cloned().unwrap_or(Value::Null),
            });
            // The latest result per check name wins (a retried check may pass).
            match d
                .check_results
                .iter_mut()
                .find(|c| c.get("name").and_then(Value::as_str) == Some(name.as_str()))
            {
                Some(existing) => *existing = entry,
                None => d.check_results.push(entry),
            }
            d.failed_checks = d
                .check_results
                .iter()
                .filter(|c| c.get("ok").and_then(Value::as_bool) != Some(true))
                .filter_map(|c| c.get("name").and_then(Value::as_str).map(str::to_string))
                .collect();
            d.review_blocked = !d.failed_checks.is_empty();
            store.update_dispatch(&d)?;
            Ok((Followup::None, false))
        }
        SoEventKind::ReviewAccepted => {
            if d.status.is_live() {
                d.so_state = SoRunState::Succeeded.as_str().to_string();
                complete_dispatch(conn, &mut d, None)?;
            }
            Ok((Followup::None, false))
        }
        SoEventKind::ReviewRejected => {
            if d.status.is_live() {
                d.so_state = SoRunState::Running.as_str().to_string();
                d.review_blocked = false;
                store.update_dispatch(&d)?;
            }
            Ok((Followup::None, false))
        }
        SoEventKind::Failover | SoEventKind::Other(_) => Ok((Followup::None, false)),
    }
}

/// Marks a dispatch whose SO run is unknown as lost, returns its task to ready and escalates
/// (ORCH-028).
fn mark_lost(conn: &Connection, dispatch_id: &DispatchId, detail: &str) -> Result<bool> {
    let store = OrchStore::new(conn);
    let Some(mut d) = store.get_dispatch(dispatch_id)? else {
        return Ok(false);
    };
    if !d.status.is_live() {
        return Ok(false);
    }
    d.status = DispatchStatus::Lost;
    d.finished_at = Some(now_ms());
    store.update_dispatch(&d)?;
    let mut task = get_task(conn, &d.task_id)?;
    if task.status == TaskStatus::Dispatched {
        task.status = TaskStatus::Ready;
        task.updated_at = now_ms();
        store.update_task(&task)?;
    }
    escalate(
        conn,
        &d,
        format!("Worker run lost: {}", task.title),
        format!(
            "SO does not know run {} of task {} ({detail}). The dispatch is lost and the task is back to ready.",
            d.so_run_id, d.task_id
        ),
    )?;
    Ok(true)
}

impl<B: SoBackend> Orchestrator<B> {
    /// Applies one SO event (deduplicated by event id). See DESIGN.md "SO mapping".
    pub async fn handle_event(&self, event: SoEvent) -> Result<()> {
        let (followup, woke) = self.with_store(|conn| apply_event(conn, &event)).await?;
        if woke {
            self.wake_inbox();
        }
        let Followup::Terminal {
            dispatch,
            state,
            mut summary,
            mut error_kind,
        } = followup
        else {
            return Ok(());
        };
        let mut state = state;
        if state.is_none() || (state == Some(SoRunState::Succeeded) && summary.is_none()) {
            let session = self
                .session_for(&dispatch.run_id, dispatch.so_session_id.as_ref())
                .await?;
            if let Ok(info) = session.get_run(&dispatch.so_run_id, false).await {
                state = state.or(Some(info.state));
                summary = summary.or_else(|| info_summary(&info));
                error_kind = error_kind.or(info.error_kind);
            }
        }
        let Some(state) = state.filter(|s| s.is_terminal()) else {
            return Ok(());
        };
        let changed = self
            .with_store(|conn| settle_terminal(conn, &dispatch.id, state, summary, error_kind))
            .await?;
        if changed {
            self.wake_inbox();
        }
        Ok(())
    }

    /// Settles every live dispatch against SO through the operator connection: finished runs
    /// are settled from their final state, unknown runs are marked lost and escalated
    /// (ORCH-028). A run SO could not report on stays live.
    pub async fn reconcile(&self) -> Result<ReconcileReport> {
        let live = self
            .with_store(|conn| OrchStore::new(conn).list_live_dispatches())
            .await?;
        let mut report = ReconcileReport::default();
        if live.is_empty() {
            return Ok(report);
        }
        let operator = self.operator_session().await?;
        for d in live {
            match operator.get_run(&d.so_run_id, false).await {
                Ok(info) if info.state.is_terminal() => {
                    let summary = info_summary(&info);
                    let changed = self
                        .with_store(|conn| {
                            settle_terminal(conn, &d.id, info.state, summary, info.error_kind)
                        })
                        .await?;
                    if changed {
                        self.wake_inbox();
                        report.settled.push(d.id);
                    }
                }
                Ok(info) => {
                    self.with_store(|conn| {
                        let store = OrchStore::new(conn);
                        if let Some(mut cur) = store.get_dispatch(&d.id)? {
                            cur.so_state = info.state.as_str().to_string();
                            if info.worktree.is_some() {
                                cur.worktree.clone_from(&info.worktree);
                            }
                            if info.branch.is_some() {
                                cur.branch.clone_from(&info.branch);
                            }
                            store.update_dispatch(&cur)?;
                        }
                        Ok(())
                    })
                    .await?;
                    report.live.push(d.id);
                }
                Err(e) if e.is_not_found() => {
                    let changed = self
                        .with_store(|conn| mark_lost(conn, &d.id, &e.into_message()))
                        .await?;
                    if changed {
                        self.wake_inbox();
                        report.lost.push(d.id);
                    }
                }
                Err(_) => report.live.push(d.id),
            }
        }
        Ok(report)
    }
}
