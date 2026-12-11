//! JSON-RPC module exposing sorcar projects, workspaces, and git operations.

mod errors;
mod git;
mod projects;
mod selector;
mod workspaces;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use sorcar_core::paths::db_path;
use sorcar_core::store::Store;
use sorcar_rpc::proto::{ErrorCode, RpcError};
use sorcar_rpc::server::{Registry, RpcModule};

use crate::errors::core_to_rpc;

/// JSON-RPC module exposing `project.*`, `workspace.*`, and `git.*` methods.
#[derive(Debug)]
pub struct WorkspaceModule {
    store: Arc<Mutex<Store>>,
    data_dir: PathBuf,
}

impl WorkspaceModule {
    /// Opens (or creates) the SQLite store under `data_dir` and returns a [`WorkspaceModule`].
    pub fn open(data_dir: &Path) -> Result<Self, RpcError> {
        std::fs::create_dir_all(data_dir).map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!(
                    "failed to create data directory '{}': {e}",
                    data_dir.display()
                ),
            )
        })?;
        let store = Store::open(db_path(data_dir)).map_err(core_to_rpc)?;
        Ok(Self::with_store(store, data_dir))
    }

    /// Creates a [`WorkspaceModule`] backed by an existing [`Store`] (primarily for tests).
    pub fn with_store(store: Store, data_dir: impl Into<PathBuf>) -> Self {
        Self {
            store: Arc::new(Mutex::new(store)),
            data_dir: data_dir.into(),
        }
    }
}

impl RpcModule for WorkspaceModule {
    fn name(&self) -> &'static str {
        "workspaces"
    }

    fn capabilities(&self) -> Vec<String> {
        vec!["workspace.v1".to_string(), "git.v1".to_string()]
    }

    fn register(&self, registry: &mut Registry) -> Result<(), RpcError> {
        projects::register(registry, &self.store)?;
        workspaces::register(registry, &self.store, &self.data_dir)?;
        git::register(registry, &self.store)?;
        Ok(())
    }

    fn status(&self) -> Option<Value> {
        let guard = self.store.lock().ok()?;
        let projects = guard.list_projects().ok()?.len();
        let workspaces = guard.list_workspaces(None).ok()?.len();
        Some(json!({
            "projects": projects,
            "workspaces": workspaces,
        }))
    }
}

pub(crate) async fn run_blocking<F, T>(f: F) -> Result<T, RpcError>
where
    F: FnOnce() -> Result<T, RpcError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| RpcError::new(ErrorCode::Internal, format!("blocking task failed: {e}")))?
}
