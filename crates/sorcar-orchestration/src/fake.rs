//! In-memory [`SoBackend`] for tests: records every call and answers from scripted results.
//!
//! Cheap to clone; clones share state. Unscripted calls succeed with plausible defaults:
//! `spawn` returns `so_run_<n>` in state `running` (and registers it for `get_run`), `get_run`
//! of an unknown run fails with SO's not-found code, `send_message` reports `resumed` for runs
//! marked with [`FakeBackend::set_resumed`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::backend::{
    SO_NOT_FOUND, SoAcceptOutcome, SoBackend, SoError, SoEvent, SoMessageKind, SoResult, SoRunInfo,
    SoRunState, SoSendOutcome, SoSession, SpawnReceipt, SpawnSpec,
};

/// One recorded `send_message` call.
#[derive(Debug, Clone, PartialEq)]
pub struct SentMessage {
    /// Session id of the connection used (empty for the operator).
    pub session_id: String,
    /// Target SO run.
    pub run_id: String,
    /// Text.
    pub text: String,
    /// Kind.
    pub kind: SoMessageKind,
}

/// One recorded `spawn` call.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnCall {
    /// Session id of the connection used.
    pub session_id: String,
    /// What was asked for.
    pub spec: SpawnSpec,
}

#[derive(Default)]
struct FakeData {
    next_run: u64,
    next_session: u64,
    sessions_opened: Vec<PathBuf>,
    operator_opened: u32,
    spawns: Vec<SpawnCall>,
    get_runs: Vec<(String, bool)>,
    messages: Vec<SentMessage>,
    cancels: Vec<String>,
    accepts: Vec<(String, bool)>,
    rejects: Vec<(String, String)>,
    spawn_results: VecDeque<SoResult<SpawnReceipt>>,
    runs: HashMap<String, SoResult<SoRunInfo>>,
    accept_results: VecDeque<SoResult<SoAcceptOutcome>>,
    reject_results: VecDeque<SoResult<()>>,
    cancel_results: VecDeque<SoResult<()>>,
    send_results: VecDeque<SoResult<SoSendOutcome>>,
    resumed: HashSet<String>,
    event_senders: Vec<UnboundedSender<SoEvent>>,
}

#[derive(Default)]
struct Shared {
    data: Mutex<FakeData>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, FakeData> {
        match self.data.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// Fake SO backend. See the module docs.
#[derive(Clone, Default)]
pub struct FakeBackend {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for FakeBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeBackend").finish_non_exhaustive()
    }
}

/// Builds a minimal [`SoRunInfo`] for scripting `get_run`.
pub fn run_info(run_id: &str, state: SoRunState) -> SoRunInfo {
    SoRunInfo {
        run_id: run_id.to_string(),
        session_id: String::new(),
        state,
        harness: None,
        account: None,
        model: None,
        worktree: None,
        branch: None,
        cwd: None,
        result: None,
        summary: None,
        error_kind: None,
        diff: None,
        depth: 1,
    }
}

impl FakeBackend {
    /// New fake with no scripted results.
    pub fn new() -> Self {
        Self::default()
    }

    /// Scripts the next `spawn` result (FIFO).
    pub fn push_spawn_result(&self, result: SoResult<SpawnReceipt>) {
        self.shared.lock().spawn_results.push_back(result);
    }

    /// Scripts the next `spawn` to fail with `code` and `message`.
    pub fn push_spawn_error(&self, code: Option<i64>, message: &str) {
        let error = match code {
            Some(code) => SoError::rpc(code, message),
            None => SoError::Other(message.into()),
        };
        self.push_spawn_result(Err(error));
    }

    /// Sets what `get_run(run_id)` returns.
    pub fn set_run(&self, info: SoRunInfo) {
        let id = info.run_id.clone();
        self.shared.lock().runs.insert(id, Ok(info));
    }

    /// Makes `get_run(run_id)` fail with `err`.
    pub fn set_run_error(&self, run_id: &str, err: SoError) {
        self.shared.lock().runs.insert(run_id.to_string(), Err(err));
    }

    /// Makes `get_run(run_id)` fail with SO's not-found code.
    pub fn forget_run(&self, run_id: &str) {
        self.set_run_error(
            run_id,
            SoError::rpc(SO_NOT_FOUND, format!("run {run_id} not found")),
        );
    }

    /// The scripted `get_run` answer for `run_id`, if any.
    pub fn run(&self, run_id: &str) -> Option<SoRunInfo> {
        match self.shared.lock().runs.get(run_id) {
            Some(Ok(info)) => Some(info.clone()),
            _ => None,
        }
    }

    /// Scripts the next `accept` result (FIFO).
    pub fn push_accept_result(&self, result: SoResult<SoAcceptOutcome>) {
        self.shared.lock().accept_results.push_back(result);
    }

    /// Scripts the next `reject` result (FIFO).
    pub fn push_reject_result(&self, result: SoResult<()>) {
        self.shared.lock().reject_results.push_back(result);
    }

    /// Scripts the next `cancel` result (FIFO).
    pub fn push_cancel_result(&self, result: SoResult<()>) {
        self.shared.lock().cancel_results.push_back(result);
    }

    /// Scripts the next `send_message` result (FIFO).
    pub fn push_send_result(&self, result: SoResult<SoSendOutcome>) {
        self.shared.lock().send_results.push_back(result);
    }

    /// Messages to `run_id` report `resumed: true` (the run had finished).
    pub fn set_resumed(&self, run_id: &str) {
        self.shared.lock().resumed.insert(run_id.to_string());
    }

    /// Delivers `event` to every open connection's event stream.
    pub fn push_event(&self, event: SoEvent) {
        let mut data = self.shared.lock();
        data.event_senders
            .retain(|tx| tx.send(event.clone()).is_ok());
    }

    /// Directories `open_session` was called with.
    pub fn sessions_opened(&self) -> Vec<PathBuf> {
        self.shared.lock().sessions_opened.clone()
    }

    /// How many times the operator connection was opened.
    pub fn operator_opened(&self) -> u32 {
        self.shared.lock().operator_opened
    }

    /// Recorded spawns.
    pub fn spawns(&self) -> Vec<SpawnCall> {
        self.shared.lock().spawns.clone()
    }

    /// Recorded `get_run(run_id, diff)` calls.
    pub fn get_runs(&self) -> Vec<(String, bool)> {
        self.shared.lock().get_runs.clone()
    }

    /// Recorded messages.
    pub fn messages(&self) -> Vec<SentMessage> {
        self.shared.lock().messages.clone()
    }

    /// Recorded cancels (run ids).
    pub fn cancels(&self) -> Vec<String> {
        self.shared.lock().cancels.clone()
    }

    /// Recorded accepts (run id, merge).
    pub fn accepts(&self) -> Vec<(String, bool)> {
        self.shared.lock().accepts.clone()
    }

    /// Recorded rejects (run id, feedback).
    pub fn rejects(&self) -> Vec<(String, String)> {
        self.shared.lock().rejects.clone()
    }

    fn new_connection(&self, session_id: String) -> FakeSession {
        let (tx, rx) = unbounded_channel();
        self.shared.lock().event_senders.push(tx);
        FakeSession {
            shared: Arc::clone(&self.shared),
            session_id,
            events: Mutex::new(Some(rx)),
        }
    }
}

impl SoBackend for FakeBackend {
    type Session = FakeSession;

    async fn open_session(&self, cwd: &Path) -> SoResult<FakeSession> {
        let id = {
            let mut data = self.shared.lock();
            data.sessions_opened.push(cwd.to_path_buf());
            data.next_session += 1;
            format!("so_sess_{}", data.next_session)
        };
        Ok(self.new_connection(id))
    }

    async fn operator(&self) -> SoResult<FakeSession> {
        self.shared.lock().operator_opened += 1;
        Ok(self.new_connection(String::new()))
    }
}

/// A fake SO connection created by [`FakeBackend`].
pub struct FakeSession {
    shared: Arc<Shared>,
    session_id: String,
    events: Mutex<Option<UnboundedReceiver<SoEvent>>>,
}

impl std::fmt::Debug for FakeSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeSession")
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

impl SoSession for FakeSession {
    fn session_id(&self) -> String {
        self.session_id.clone()
    }

    async fn spawn(&self, spec: SpawnSpec) -> SoResult<SpawnReceipt> {
        let mut data = self.shared.lock();
        data.spawns.push(SpawnCall {
            session_id: self.session_id.clone(),
            spec: spec.clone(),
        });
        let receipt = match data.spawn_results.pop_front() {
            Some(result) => result?,
            None => {
                data.next_run += 1;
                SpawnReceipt {
                    run_id: format!("so_run_{}", data.next_run),
                    state: SoRunState::Running,
                    warnings: Vec::new(),
                }
            }
        };
        if !data.runs.contains_key(&receipt.run_id) {
            let mut info = run_info(&receipt.run_id, receipt.state);
            info.session_id = self.session_id.clone();
            info.cwd = spec.cwd.map(|p| p.display().to_string());
            data.runs.insert(receipt.run_id.clone(), Ok(info));
        }
        Ok(receipt)
    }

    async fn get_run(&self, run_id: &str, diff: bool) -> SoResult<SoRunInfo> {
        let mut data = self.shared.lock();
        data.get_runs.push((run_id.to_string(), diff));
        match data.runs.get(run_id) {
            Some(result) => result.clone(),
            None => Err(SoError::rpc(
                SO_NOT_FOUND,
                format!("run {run_id} not found"),
            )),
        }
    }

    async fn send_message(
        &self,
        run_id: &str,
        text: &str,
        kind: SoMessageKind,
    ) -> SoResult<SoSendOutcome> {
        let mut data = self.shared.lock();
        data.messages.push(SentMessage {
            session_id: self.session_id.clone(),
            run_id: run_id.to_string(),
            text: text.to_string(),
            kind,
        });
        if let Some(result) = data.send_results.pop_front() {
            return result;
        }
        let n = data.messages.len();
        Ok(SoSendOutcome {
            message_id: Some(format!("so_msg_{n}")),
            resumed: data.resumed.contains(run_id),
        })
    }

    async fn cancel(&self, run_id: &str) -> SoResult<()> {
        let mut data = self.shared.lock();
        data.cancels.push(run_id.to_string());
        data.cancel_results.pop_front().unwrap_or(Ok(()))
    }

    async fn accept(&self, run_id: &str, merge: bool) -> SoResult<SoAcceptOutcome> {
        let mut data = self.shared.lock();
        data.accepts.push((run_id.to_string(), merge));
        data.accept_results
            .pop_front()
            .unwrap_or_else(|| Ok(SoAcceptOutcome::default()))
    }

    async fn reject(&self, run_id: &str, feedback: &str) -> SoResult<()> {
        let mut data = self.shared.lock();
        data.rejects
            .push((run_id.to_string(), feedback.to_string()));
        data.reject_results.pop_front().unwrap_or(Ok(()))
    }

    fn take_events(&self) -> Option<UnboundedReceiver<SoEvent>> {
        match self.events.lock() {
            Ok(mut g) => g.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        }
    }
}
