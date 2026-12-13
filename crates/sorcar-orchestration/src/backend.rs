//! The SO calls orchestration uses. The engine runs against these traits in tests and production.

use std::future::Future;

use sorcar_core::{SoRunId, SoSessionId};

pub use sorcar_so::SoError;
/// Compatibility name for the orchestration event type.
pub use sorcar_so::runs::RunEvent as SoEvent;
pub use sorcar_so::runs::{
    RunEvent, SO_DEPTH_LIMIT, SO_NOT_FOUND, SoAcceptOutcome, SoDiff, SoEventKind, SoIsolation,
    SoMessageKind, SoRunInfo, SoRunState, SoSendOutcome, SpawnReceipt, SpawnSpec,
};

/// Result alias for SO calls.
pub type SoResult<T> = std::result::Result<T, SoError>;

/// One SO connection: a session connection (owns a sorcar Run's spawns) or the operator
/// connection (cross-session review/message/cancel; `spawn` is refused).
pub trait SoSession: Send + Sync + 'static {
    /// SO session id (empty for the operator connection).
    fn session_id(&self) -> SoSessionId;

    /// `spawn_agent` (never waits).
    fn spawn(&self, spec: SpawnSpec) -> impl Future<Output = SoResult<SpawnReceipt>> + Send;

    /// `get_run`, optionally with the diff.
    fn get_run(
        &self,
        run_id: &SoRunId,
        diff: bool,
    ) -> impl Future<Output = SoResult<SoRunInfo>> + Send;

    /// `send_message`.
    fn send_message(
        &self,
        run_id: &SoRunId,
        text: &str,
        kind: SoMessageKind,
    ) -> impl Future<Output = SoResult<SoSendOutcome>> + Send;

    /// `cancel_agent` (cancels the run's subtree).
    fn cancel(&self, run_id: &SoRunId) -> impl Future<Output = SoResult<()>> + Send;

    /// `accept_run`.
    fn accept(
        &self,
        run_id: &SoRunId,
        merge: bool,
    ) -> impl Future<Output = SoResult<SoAcceptOutcome>> + Send;

    /// `reject_run`.
    fn reject(&self, run_id: &SoRunId, feedback: &str)
    -> impl Future<Output = SoResult<()>> + Send;

    /// Takes the stream of live events for runs visible to this connection (once).
    fn take_events(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<SoEvent>>;
}

/// Opens SO connections.
pub trait SoBackend: Send + Sync + 'static {
    /// Connection type.
    type Session: SoSession;

    /// Opens a new SO session connection for one sorcar Run, rooted at `cwd`.
    fn open_session(
        &self,
        cwd: &std::path::Path,
    ) -> impl Future<Output = SoResult<Self::Session>> + Send;

    /// Opens (or returns) the operator connection.
    fn operator(&self) -> impl Future<Output = SoResult<Self::Session>> + Send;
}
