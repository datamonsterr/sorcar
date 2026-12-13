//! Run-scoped and operator connections to the SO supervisor.

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::Value;
use so_core::proto::{
    AcceptParams, AcceptResult, AckResult, GetRunParams, HelloParams, HelloResult,
    METHOD_ACCEPT_RUN, METHOD_CANCEL_AGENT, METHOD_GET_RUN, METHOD_HELLO, METHOD_REJECT_RUN,
    METHOD_SEND_MESSAGE, METHOD_SPAWN_AGENT, NOTIFICATION_SUBSCRIPTION_EVENT,
    NOTIFICATION_SUBSCRIPTION_LAGGED, RejectParams, RunDiff, RunRef, RunView, SendMessageParams,
    SpawnParams, SpawnResult, SubscribeParams, SubscriptionEvent,
};
use so_core::{Event, Isolation, MessageKind, Paths, ReportStatus, RunState};
use so_supervisor::SupervisorClient;
use so_supervisor::transport::Endpoint;
use tokio::sync::mpsc;

use crate::runs::{
    RunEvent, SoAcceptOutcome, SoDiff, SoEventKind, SoIsolation, SoMessageKind, SoRunInfo,
    SoRunState, SoSendOutcome, SpawnReceipt, SpawnSpec,
};
use crate::{DEFAULT_CLIENT_NAME, SoConfig, SoError};

const SUMMARY_MAX_CHARS: usize = 200;

/// Connects to an SO supervisor over its local socket/pipe.
#[derive(Debug, Clone)]
pub struct SupervisorBackend {
    endpoint: Endpoint,
    so_paths: Paths,
}

impl SupervisorBackend {
    /// Creates a backend targeting an explicit supervisor endpoint and SO configuration directory.
    pub fn new(endpoint: Endpoint, so_paths: Paths) -> Self {
        Self { endpoint, so_paths }
    }

    /// Uses the endpoint and configuration paths of an SO client config.
    pub fn from_config(config: &SoConfig) -> Self {
        Self::new(config.endpoint.clone(), config.paths.clone())
    }

    /// Resolves the supervisor endpoint and SO paths from the process environment.
    pub fn from_env() -> Result<Self, SoError> {
        let config = SoConfig::from_env()?;
        Ok(Self::new(config.endpoint, config.paths))
    }

    /// Opens a session authenticated as an existing SO run (used to act on behalf of a run).
    pub async fn open_run_session(
        &self,
        cwd: &Path,
        run_id: &str,
        run_token: &str,
    ) -> Result<SupervisorSession, SoError> {
        let client = SupervisorClient::connect_endpoint(&self.endpoint)
            .await
            .map_err(SoError::from)?;
        let hello: HelloResult = client
            .call(
                METHOD_HELLO,
                HelloParams {
                    client: DEFAULT_CLIENT_NAME.to_string(),
                    cwd: cwd.to_string_lossy().into_owned(),
                    run_id: Some(run_id.to_string()),
                    run_token: Some(run_token.to_string()),
                    operator_token: None,
                    pid: Some(std::process::id()),
                    inspect: false,
                },
            )
            .await
            .map_err(SoError::from)?;
        Self::init_session(client, hello).await
    }

    async fn init_session(
        client: SupervisorClient,
        hello: HelloResult,
    ) -> Result<SupervisorSession, SoError> {
        client
            .subscribe(&SubscribeParams::default())
            .await
            .map_err(SoError::from)?;
        let mut notes = client
            .notifications()
            .ok_or_else(|| SoError::Other("supervisor notification stream unavailable".into()))?;
        let (tx, rx) = mpsc::unbounded_channel();
        let pump = tokio::spawn(async move {
            while let Some(note) = notes.recv().await {
                if note.method == NOTIFICATION_SUBSCRIPTION_EVENT {
                    if let Ok(sub_ev) = serde_json::from_value::<SubscriptionEvent>(note.params)
                        && tx.send(map_event(sub_ev.event)).is_err()
                    {
                        break;
                    }
                } else if note.method == NOTIFICATION_SUBSCRIPTION_LAGGED {
                    // Subscription lag notices are ignored without logging; continue pumping.
                }
            }
        });
        Ok(SupervisorSession {
            inner: Arc::new(SessionInner {
                session_id: hello.session_id,
                client,
                events: Mutex::new(Some(rx)),
                pump,
            }),
        })
    }

    /// Opens a new SO session connection for one sorcar Run, rooted at `cwd`.
    pub async fn open_session(&self, cwd: &Path) -> Result<SupervisorSession, SoError> {
        let client = SupervisorClient::connect_endpoint(&self.endpoint)
            .await
            .map_err(SoError::from)?;
        let cwd_str = cwd.to_string_lossy();
        let hello = client
            .hello(
                DEFAULT_CLIENT_NAME,
                &cwd_str,
                None,
                Some(std::process::id()),
            )
            .await
            .map_err(SoError::from)?;
        Self::init_session(client, hello).await
    }

    /// Opens the operator connection for cross-session operations.
    pub async fn operator(&self) -> Result<SupervisorSession, SoError> {
        let client = SupervisorClient::connect_endpoint(&self.endpoint)
            .await
            .map_err(SoError::from)?;
        let cwd = std::env::current_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| ".".to_string());
        let hello = client
            .hello_operator_with_paths(&self.so_paths, DEFAULT_CLIENT_NAME, &cwd)
            .await
            .map_err(SoError::from)?;
        Self::init_session(client, hello).await
    }
}

struct SessionInner {
    session_id: String,
    client: SupervisorClient,
    events: Mutex<Option<mpsc::UnboundedReceiver<RunEvent>>>,
    pump: tokio::task::JoinHandle<()>,
}

impl Drop for SessionInner {
    fn drop(&mut self) {
        self.pump.abort();
    }
}

/// Cheaply clonable session backed by a live `SupervisorClient` connection.
#[derive(Clone)]
pub struct SupervisorSession {
    inner: Arc<SessionInner>,
}

impl std::fmt::Debug for SupervisorSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SupervisorSession")
            .field("session_id", &self.inner.session_id)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct SendMessageWire {
    #[serde(default, rename = "ok")]
    _ok: bool,
    #[serde(default)]
    message_id: Option<String>,
    #[serde(default)]
    resumed: Option<bool>,
}

impl SupervisorSession {
    async fn fetch_run_view(&self, run_id: &str, diff: bool) -> Result<RunView, SoError> {
        self.inner
            .client
            .call(
                METHOD_GET_RUN,
                GetRunParams {
                    run: run_id.to_string(),
                    diff,
                    diff_stat: false,
                    verbose: false,
                },
            )
            .await
            .map_err(SoError::from)
    }

    /// SO session id (empty for the operator connection).
    pub fn session_id(&self) -> String {
        self.inner.session_id.clone()
    }

    /// `spawn_agent` (never waits).
    pub async fn spawn(&self, spec: SpawnSpec) -> Result<SpawnReceipt, SoError> {
        let params = SpawnParams {
            prompt: Some(spec.prompt),
            harness: spec.harness,
            account: spec.account,
            machine: spec.machine,
            model: spec.model,
            effort: spec.effort,
            cwd: spec.cwd.map(|p| p.to_string_lossy().into_owned()),
            isolation: Some(map_isolation(spec.isolation)),
            review: spec.review,
            checks: spec.checks,
            check_attempts: spec.check_attempts,
            wait: false,
            name: spec.name,
            ..SpawnParams::default()
        };
        let res: SpawnResult = self
            .inner
            .client
            .call(METHOD_SPAWN_AGENT, params)
            .await
            .map_err(SoError::from)?;
        Ok(SpawnReceipt {
            run_id: res.run_id.into(),
            state: map_run_state(res.state),
            warnings: res.warnings,
        })
    }

    /// `get_run`, optionally with the diff.
    pub async fn get_run(&self, run_id: &str, diff: bool) -> Result<SoRunInfo, SoError> {
        let view = self.fetch_run_view(run_id, diff).await?;
        Ok(map_run_view(view))
    }

    /// `send_message`.
    pub async fn send_message(
        &self,
        run_id: &str,
        text: &str,
        kind: SoMessageKind,
    ) -> Result<SoSendOutcome, SoError> {
        // SO's send_message RPC currently returns AckResult { ok: true }. Check the run state
        // beforehand so we can report `resumed` when delivering to a finished or gated run.
        let pre_resumable = self
            .fetch_run_view(run_id, false)
            .await
            .ok()
            .is_some_and(|v| {
                matches!(
                    v.state,
                    RunState::Succeeded | RunState::Failed | RunState::PendingReview
                )
            });
        let wire: SendMessageWire = self
            .inner
            .client
            .call(
                METHOD_SEND_MESSAGE,
                SendMessageParams {
                    run: run_id.to_string(),
                    text: text.to_string(),
                    kind: Some(map_message_kind(kind)),
                },
            )
            .await
            .map_err(SoError::from)?;
        Ok(SoSendOutcome {
            message_id: wire.message_id.map(Into::into),
            resumed: wire.resumed.unwrap_or(pre_resumable),
        })
    }

    /// `cancel_agent` (cancels the run's subtree).
    pub async fn cancel(&self, run_id: &str) -> Result<(), SoError> {
        let _: Value = self
            .inner
            .client
            .call(
                METHOD_CANCEL_AGENT,
                RunRef {
                    run: run_id.to_string(),
                },
            )
            .await
            .map_err(SoError::from)?;
        Ok(())
    }

    /// `accept_run`.
    pub async fn accept(&self, run_id: &str, merge: bool) -> Result<SoAcceptOutcome, SoError> {
        let res: AcceptResult = self
            .inner
            .client
            .call(
                METHOD_ACCEPT_RUN,
                AcceptParams {
                    run: run_id.to_string(),
                    merge,
                },
            )
            .await
            .map_err(SoError::from)?;
        Ok(SoAcceptOutcome {
            merged: res.merged,
            branch: res.branch,
            merge_command: res.merge_command,
            note: res.note,
        })
    }

    /// `reject_run`.
    pub async fn reject(&self, run_id: &str, feedback: &str) -> Result<(), SoError> {
        let _: AckResult = self
            .inner
            .client
            .call(
                METHOD_REJECT_RUN,
                RejectParams {
                    run: run_id.to_string(),
                    feedback: feedback.to_string(),
                },
            )
            .await
            .map_err(SoError::from)?;
        Ok(())
    }

    /// Takes the stream of live events for runs visible to this connection (once).
    pub fn take_events(&self) -> Option<mpsc::UnboundedReceiver<RunEvent>> {
        self.inner
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

fn map_isolation(iso: SoIsolation) -> Isolation {
    match iso {
        SoIsolation::Worktree => Isolation::Worktree,
        SoIsolation::None => Isolation::None,
    }
}

fn map_message_kind(kind: SoMessageKind) -> MessageKind {
    match kind {
        SoMessageKind::Message => MessageKind::Message,
        SoMessageKind::Answer => MessageKind::Answer,
    }
}

fn map_run_state(state: RunState) -> SoRunState {
    match state {
        RunState::Queued => SoRunState::Queued,
        RunState::Starting => SoRunState::Starting,
        RunState::Running => SoRunState::Running,
        RunState::Waiting => SoRunState::Waiting,
        RunState::Stalled => SoRunState::Stalled,
        RunState::Escalated => SoRunState::Escalated,
        RunState::PendingReview => SoRunState::PendingReview,
        RunState::Succeeded => SoRunState::Succeeded,
        RunState::Failed => SoRunState::Failed,
        RunState::Cancelled => SoRunState::Cancelled,
    }
}

fn map_diff(diff: RunDiff) -> SoDiff {
    SoDiff {
        base: diff.base,
        branch: diff.branch,
        stat: diff.stat,
        patch: diff.patch,
        truncated: diff.truncated,
        error: diff.error,
    }
}

fn map_event(ev: Event) -> RunEvent {
    RunEvent {
        id: ev.id.into(),
        session_id: ev.session_id.into(),
        run_id: ev.run_id.map(Into::into),
        ts_ms: ev.ts.timestamp_millis(),
        kind: SoEventKind::from_wire(ev.event_type.as_str()),
        data: ev.data,
    }
}

fn map_run_view(view: RunView) -> SoRunInfo {
    let summary = summarize_run_view(&view);
    SoRunInfo {
        run_id: view.run_id.into(),
        session_id: view.session_id.into(),
        state: map_run_state(view.state),
        harness: view.harness.map(|h| h.as_str().to_string()),
        account: view.account,
        model: view.model,
        worktree: view.worktree,
        branch: view.branch,
        cwd: view.cwd,
        result: view.result,
        summary,
        error_kind: view.error_kind.map(|k| k.as_str().to_string()),
        diff: view.diff.map(map_diff),
        depth: view.depth,
    }
}

fn summarize_run_view(view: &RunView) -> Option<String> {
    if let Some(report) = &view.report {
        if let Some(notes) = report
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(one_line_summary(notes));
        }
        if !report.blockers.is_empty() {
            return Some(one_line_summary(&report.blockers.join("; ")));
        }
        if let Some(next) = report
            .next
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(one_line_summary(next));
        }
        if report.status != ReportStatus::Unknown {
            if !report.changed_files.is_empty() {
                return Some(one_line_summary(&format!(
                    "{}: {}",
                    report.status,
                    report.changed_files.join(", ")
                )));
            }
            if let Some(tests) = &report.tests {
                return Some(format!(
                    "{}: {} passed, {} failed",
                    report.status, tests.passed, tests.failed
                ));
            }
            return Some(report.status.to_string());
        }
    }

    match &view.result {
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| one_line_summary(trimmed))
        }
        Some(Value::Null) | None => None,
        Some(other) => {
            let serialized = serde_json::to_string(other).ok()?;
            Some(one_line_summary(&serialized))
        }
    }
}

fn one_line_summary(text: &str) -> String {
    let single_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single_line.char_indices();
    if let Some((cutoff, _)) = chars.nth(SUMMARY_MAX_CHARS - 1)
        && chars.next().is_some()
    {
        let mut out = single_line[..cutoff].to_string();
        out.push('…');
        return out;
    }
    single_line
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use so_core::proto::{DEPTH_LIMIT, RpcError, RunView};
    use so_core::{ReportSource, ReportStatus, RunReport, RunState};
    use so_supervisor::ClientError;

    use super::*;

    fn base_view() -> RunView {
        RunView {
            machine: None,
            machine_attempts: Vec::new(),
            run_id: "r1".into(),
            session_id: "s1".into(),
            state: RunState::Succeeded,
            harness: None,
            account: None,
            model: None,
            recent_events: Vec::new(),
            result: None,
            checkpoints: Vec::new(),
            report: None,
            usage: Default::default(),
            worktree: None,
            branch: None,
            join_command: None,
            diff: None,
            join_cwd: None,
            join_env: Vec::new(),
            name: None,
            depth: 1,
            parent_run: None,
            error_kind: None,
            cwd: None,
            created_at: None,
            finished_at: None,
            messages: Vec::new(),
        }
    }

    #[test]
    fn map_client_error_distinguishes_rpc_and_transport() {
        let rpc_err = SoError::from(ClientError::Rpc(RpcError::new(DEPTH_LIMIT, "too deep")));
        assert_eq!(rpc_err.rpc_code(), Some(DEPTH_LIMIT));
        assert!(matches!(rpc_err, SoError::Rpc { message, .. } if message == "too deep"));

        let conn_err = SoError::from(ClientError::Disconnected);
        assert_eq!(conn_err.rpc_code(), None);
        assert!(matches!(conn_err, SoError::Disconnected));
    }

    #[test]
    fn summarize_run_view_prefers_report_over_result() {
        let mut view = base_view();
        view.result = Some(json!("raw result"));
        view.report = Some(RunReport {
            status: ReportStatus::Done,
            checkpoints: Vec::new(),
            blockers: Vec::new(),
            pr_url: None,
            tests: None,
            changed_files: vec!["src/lib.rs".into()],
            next: Some("next step".into()),
            notes: Some("line one\n  line two".into()),
            source: ReportSource::Child,
        });
        assert_eq!(
            summarize_run_view(&view).as_deref(),
            Some("line one line two")
        );

        let mut blocked = base_view();
        blocked.report = Some(RunReport::blocked(
            vec!["lint failed".into(), "tests failed".into()],
            ReportSource::Gate,
        ));
        assert_eq!(
            summarize_run_view(&blocked).as_deref(),
            Some("lint failed; tests failed")
        );

        let mut unknown_report = base_view();
        unknown_report.result = Some(json!({"ok": true}));
        unknown_report.report = Some(RunReport {
            status: ReportStatus::Unknown,
            checkpoints: Vec::new(),
            blockers: Vec::new(),
            pr_url: None,
            tests: None,
            changed_files: Vec::new(),
            next: None,
            notes: None,
            source: ReportSource::None,
        });
        assert_eq!(
            summarize_run_view(&unknown_report).as_deref(),
            Some("{\"ok\":true}")
        );
    }

    #[test]
    fn one_line_summary_truncates_on_char_boundary() {
        let long = "é".repeat(SUMMARY_MAX_CHARS + 10);
        let s = one_line_summary(&long);
        assert_eq!(s.chars().count(), SUMMARY_MAX_CHARS);
        assert!(s.ends_with('…'));
    }
}
