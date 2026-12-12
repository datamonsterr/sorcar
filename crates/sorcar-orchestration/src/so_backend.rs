//! Orchestration trait implementations for the SO adapter.

use std::path::Path;

use tokio::sync::mpsc::UnboundedReceiver;

pub use sorcar_so::session::{SupervisorBackend, SupervisorSession};

use crate::backend::{
    RunEvent, SoAcceptOutcome, SoBackend, SoMessageKind, SoResult, SoRunInfo, SoSendOutcome,
    SoSession, SpawnReceipt, SpawnSpec,
};

impl SoBackend for SupervisorBackend {
    type Session = SupervisorSession;

    async fn open_session(&self, cwd: &Path) -> SoResult<Self::Session> {
        SupervisorBackend::open_session(self, cwd).await
    }

    async fn operator(&self) -> SoResult<Self::Session> {
        SupervisorBackend::operator(self).await
    }
}

impl SoSession for SupervisorSession {
    fn session_id(&self) -> String {
        SupervisorSession::session_id(self)
    }

    async fn spawn(&self, spec: SpawnSpec) -> SoResult<SpawnReceipt> {
        SupervisorSession::spawn(self, spec).await
    }

    async fn get_run(&self, run_id: &str, diff: bool) -> SoResult<SoRunInfo> {
        SupervisorSession::get_run(self, run_id, diff).await
    }

    async fn send_message(
        &self,
        run_id: &str,
        text: &str,
        kind: SoMessageKind,
    ) -> SoResult<SoSendOutcome> {
        SupervisorSession::send_message(self, run_id, text, kind).await
    }

    async fn cancel(&self, run_id: &str) -> SoResult<()> {
        SupervisorSession::cancel(self, run_id).await
    }

    async fn accept(&self, run_id: &str, merge: bool) -> SoResult<SoAcceptOutcome> {
        SupervisorSession::accept(self, run_id, merge).await
    }

    async fn reject(&self, run_id: &str, feedback: &str) -> SoResult<()> {
        SupervisorSession::reject(self, run_id, feedback).await
    }

    fn take_events(&self) -> Option<UnboundedReceiver<RunEvent>> {
        SupervisorSession::take_events(self)
    }
}
