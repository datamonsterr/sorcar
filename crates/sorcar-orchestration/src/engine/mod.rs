//! The orchestration engine: one method per command, SO event handling and reconciliation.
//!
//! `Orchestrator` is the single writer of the orchestration tables. Every mutation goes through
//! the one async store mutex; store work happens in synchronous closures so no `&Connection`
//! (which is `!Sync`) is ever held across an `.await`. Operations that must be atomic with an SO
//! call (`worker-start`) hold the store guard across that call, which is allowed by DESIGN.md
//! ("unless the whole operation is one serialised mutation").
//!
//! Lock order: store, then sessions, then operator. Never take the store lock while holding a
//! session lock. `OrderedMutex` checks this order for Tokio tasks in debug builds.

mod board;
mod events;
mod mail;
mod ordered;
mod review;
mod state;
mod tasks;
pub mod types;
mod workers;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use rusqlite::Connection;
use sorcar_core::store::Store;
use sorcar_core::{DispatchId, RunId, SoSessionId};
use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::backend::{SoBackend, SoError, SoEvent, SoSession};
use crate::error::{OrchError, Result};
use crate::model::Run;
use crate::store::OrchStore;

use self::ordered::{Level, OrderedMutex};

pub use types::*;

/// Inbox handle of a run's coordinator.
pub const COORDINATOR: &str = "coordinator";
/// Max characters of a passive progress note (ORCH-017).
pub const NOTE_MAX_CHARS: usize = 500;
/// Upper bound of `ask` / `check --wait` timeouts in ms (ORCH-013).
pub const WAIT_MAX_MS: u64 = 1_800_000;
/// Default `ask` / `check --wait` timeout in ms.
pub const WAIT_DEFAULT_MS: u64 = 600_000;

/// Coordinator/worker orchestration over an SO backend. See the module docs.
pub struct Orchestrator<B: SoBackend> {
    backend: B,
    store: OrderedMutex<Store>,
    sessions: OrderedMutex<HashMap<RunId, Arc<B::Session>>>,
    operator: OrderedMutex<Option<Arc<B::Session>>>,
    inbox: Notify,
    answers: Notify,
    inbox_wakes: AtomicU64,
    me: Weak<Self>,
}

impl<B: SoBackend> std::fmt::Debug for Orchestrator<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Orchestrator").finish_non_exhaustive()
    }
}

impl<B: SoBackend> Orchestrator<B> {
    /// Creates the engine over `backend` and the sorcar store (which owns the orchestration
    /// tables).
    pub fn new(backend: B, store: Store) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            backend,
            store: OrderedMutex::new(Level::Store, store),
            sessions: OrderedMutex::new(Level::Sessions, HashMap::new()),
            operator: OrderedMutex::new(Level::Operator, None),
            inbox: Notify::new(),
            answers: Notify::new(),
            inbox_wakes: AtomicU64::new(0),
            me: me.clone(),
        })
    }

    /// Feeds an SO event stream into [`Orchestrator::handle_event`] on a background task.
    /// Events are deduplicated by id, so the same event arriving on two connections is applied
    /// once. Must be called inside a tokio runtime.
    pub fn attach_events(self: &Arc<Self>, rx: UnboundedReceiver<SoEvent>) {
        self.attach(rx);
    }

    /// How many times the coordinator inbox was woken (a note must not wake it: ORCH-017).
    pub fn inbox_wake_count(&self) -> u64 {
        self.inbox_wakes.load(Ordering::SeqCst)
    }

    fn attach(&self, mut rx: UnboundedReceiver<SoEvent>) {
        let me = self.me.clone();
        tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                let Some(this) = me.upgrade() else { break };
                // A failed event is dropped; reconcile() settles anything it left behind.
                let _ = this.handle_event(event).await;
            }
        });
    }

    /// Runs `f` against the store connection under the single-writer lock.
    async fn with_store<R>(&self, f: impl FnOnce(&Connection) -> Result<R>) -> Result<R> {
        let guard = self.store.lock().await;
        f(guard.conn())
    }

    fn wake_inbox(&self) {
        self.inbox_wakes.fetch_add(1, Ordering::SeqCst);
        self.inbox.notify_waiters();
    }

    /// The Run's session connection, opening it (rooted at the Run's cwd) on first use.
    /// Returns the session and whether it was opened now.
    async fn run_session(&self, run: &Run) -> Result<(Arc<B::Session>, bool)> {
        let mut sessions = self.sessions.lock().await;
        if let Some(s) = sessions.get(&run.id) {
            return Ok((Arc::clone(s), false));
        }
        let cwd = run
            .cwd
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let session = Arc::new(self.backend.open_session(&cwd).await.map_err(so_error)?);
        if let Some(rx) = session.take_events() {
            self.attach(rx);
        }
        sessions.insert(run.id.clone(), Arc::clone(&session));
        Ok((session, true))
    }

    /// The connection that can act on a run spawned by `so_session_id` for sorcar run `run_id`:
    /// the Run's live session when it spawned it, else the operator connection.
    async fn session_for(
        &self,
        run_id: &RunId,
        so_session_id: Option<&SoSessionId>,
    ) -> Result<Arc<B::Session>> {
        {
            let sessions = self.sessions.lock().await;
            if let Some(s) = sessions.get(run_id)
                && so_session_id == Some(&s.session_id())
            {
                return Ok(Arc::clone(s));
            }
        }
        self.operator_session().await
    }

    /// The operator connection, opened lazily.
    async fn operator_session(&self) -> Result<Arc<B::Session>> {
        let mut op = self.operator.lock().await;
        if let Some(s) = op.as_ref() {
            return Ok(Arc::clone(s));
        }
        let session = Arc::new(self.backend.operator().await.map_err(so_error)?);
        if let Some(rx) = session.take_events() {
            self.attach(rx);
        }
        *op = Some(Arc::clone(&session));
        Ok(session)
    }
}

/// Maps an SO failure to `so_error`, keeping SO's message unchanged (ORCH-030) and its numeric
/// code in `data.soCode`.
pub(crate) fn so_error(e: SoError) -> OrchError {
    e.into()
}

/// Trims an optional ID supplied by a caller and treats blank values as omitted.
fn non_blank_id<T>(id: Option<&T>) -> Option<T>
where
    T: AsRef<str> + for<'a> From<&'a str>,
{
    id.map(AsRef::as_ref)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(T::from)
}

/// Resolves `--run`, defaulting to the newest run (ORCH-001).
pub(crate) fn resolve_run(conn: &Connection, run: Option<&RunId>) -> Result<Run> {
    let store = OrchStore::new(conn);
    match non_blank_id(run) {
        Some(id) => store
            .get_run(&id)?
            .ok_or_else(|| OrchError::not_found(format!("Run {id} not found"))),
        None => store
            .list_runs()?
            .into_iter()
            .next()
            .ok_or_else(|| OrchError::invalid("Run is required")),
    }
}

/// Validates a wait bound (1..=1_800_000 ms).
pub(crate) fn wait_bound(timeout_ms: Option<u64>) -> Result<std::time::Duration> {
    let ms = timeout_ms.unwrap_or(WAIT_DEFAULT_MS);
    if !(1..=WAIT_MAX_MS).contains(&ms) {
        return Err(OrchError::invalid(format!(
            "Invalid --timeout-ms {ms}: must be between 1 and {WAIT_MAX_MS}"
        )));
    }
    Ok(std::time::Duration::from_millis(ms))
}

/// Parses a `dispatch:<id>` handle.
pub(crate) fn dispatch_handle(handle: &str) -> Option<DispatchId> {
    handle
        .strip_prefix("dispatch:")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(DispatchId::from)
}
