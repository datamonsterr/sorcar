//! Board view-model command (`Orchestrator::board`).

use crate::backend::SoBackend;
use crate::board::BoardModel;
use crate::engine::{Orchestrator, resolve_run};
use crate::error::Result;

impl<B: SoBackend> Orchestrator<B> {
    /// Builds a headless board view-model for `run` (newest run when omitted).
    pub async fn board(&self, run: Option<String>) -> Result<BoardModel> {
        self.with_store(|conn| {
            let run = resolve_run(conn, run.as_deref())?;
            BoardModel::build(conn, &run.id)
        })
        .await
    }
}
