//! JSON-RPC [`RpcModule`] exposing [`sorcar_orchestration::engine::Orchestrator`] over
//! `sorcar-rpc`.

mod errors;
mod methods;
mod params;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use sorcar_core::paths::db_path;
use sorcar_core::store::Store;
use sorcar_orchestration::OrchError;
use sorcar_orchestration::backend::SoBackend;
use sorcar_orchestration::engine::{Orchestrator, ReconcileReport};
use sorcar_orchestration::error::codes;
use sorcar_orchestration::so_backend::SupervisorBackend;
use sorcar_rpc::proto::{ErrorCode, RpcError};
use sorcar_rpc::server::{Registry, RpcModule};
use tokio::sync::OnceCell;

use crate::errors::map_orch_error;

/// Capability identifier advertised by [`OrchestrationModule`].
pub const ORCHESTRATION_CAPABILITY: &str = "orchestration.v1";

/// Type alias for the production [`OrchestrationModule`] backed by [`SupervisorBackend`].
pub type RealOrchestrationModule = OrchestrationModule<SupervisorBackend>;

#[derive(Debug, Default, Clone)]
struct ModuleStatus {
    initialized: bool,
    reconciling: bool,
    last_reconcile_report: Option<ReconcileReport>,
    last_reconcile_error: Option<String>,
}

type LazyInitFn<B> = fn(&Path, Arc<Mutex<ModuleStatus>>) -> Result<Arc<Orchestrator<B>>, RpcError>;

struct LazyInit<B: SoBackend> {
    profile_dir: PathBuf,
    init: LazyInitFn<B>,
}

pub(crate) struct ModuleInner<B: SoBackend> {
    engine_cell: OnceCell<Arc<Orchestrator<B>>>,
    lazy: Option<LazyInit<B>>,
    status: Arc<Mutex<ModuleStatus>>,
}

impl<B: SoBackend> ModuleInner<B> {
    pub(crate) async fn engine(&self) -> Result<Arc<Orchestrator<B>>, RpcError> {
        let engine = self
            .engine_cell
            .get_or_try_init(|| async {
                let lazy = self.lazy.as_ref().ok_or_else(|| {
                    RpcError::new(
                        ErrorCode::Internal,
                        "Orchestration module has no engine initializer",
                    )
                })?;
                (lazy.init)(&lazy.profile_dir, Arc::clone(&self.status))
            })
            .await?;
        Ok(Arc::clone(engine))
    }

    fn status_value(&self) -> Value {
        let guard = self.status.lock().unwrap_or_else(|e| e.into_inner());
        json!({
            "initialized": guard.initialized,
            "reconciling": guard.reconciling,
            "lastReconcileReport": guard.last_reconcile_report,
            "lastReconcileError": guard.last_reconcile_error,
        })
    }
}

/// [`RpcModule`] exposing `orchestration.*` JSON-RPC methods over an [`Orchestrator`] engine.
pub struct OrchestrationModule<B: SoBackend = SupervisorBackend> {
    inner: Arc<ModuleInner<B>>,
}

impl<B: SoBackend> std::fmt::Debug for OrchestrationModule<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrchestrationModule")
            .field("status", &self.inner.status_value())
            .finish_non_exhaustive()
    }
}

impl OrchestrationModule<SupervisorBackend> {
    /// Creates a lazy module bound to `profile_dir`.
    ///
    /// Performs no disk or SO I/O until the first orchestration method is invoked; on first use,
    /// opens the profile's SQLite store, builds [`SupervisorBackend::from_env`], and spawns a
    /// background [`Orchestrator::reconcile`].
    pub fn new(profile_dir: PathBuf) -> Self {
        Self {
            inner: Arc::new(ModuleInner {
                engine_cell: OnceCell::new(),
                lazy: Some(LazyInit {
                    profile_dir,
                    init: init_supervisor_engine,
                }),
                status: Arc::new(Mutex::new(ModuleStatus::default())),
            }),
        }
    }
}

impl<B: SoBackend> OrchestrationModule<B> {
    /// Creates a module backed by an already-constructed [`Orchestrator`] (for tests).
    pub fn with_engine(engine: Arc<Orchestrator<B>>) -> Self {
        let status = ModuleStatus {
            initialized: true,
            reconciling: false,
            last_reconcile_report: None,
            last_reconcile_error: None,
        };
        Self {
            inner: Arc::new(ModuleInner {
                engine_cell: OnceCell::new_with(Some(engine)),
                lazy: None,
                status: Arc::new(Mutex::new(status)),
            }),
        }
    }
}

fn init_supervisor_engine(
    profile_dir: &Path,
    status: Arc<Mutex<ModuleStatus>>,
) -> Result<Arc<Orchestrator<SupervisorBackend>>, RpcError> {
    let store = Store::open(db_path(profile_dir))
        .map_err(|e| map_orch_error(OrchError::new(codes::STORE, e.to_string())))?;
    let backend = SupervisorBackend::from_env().map_err(|e| {
        map_orch_error(
            OrchError::new(codes::SO_ERROR, e.message).with_data(json!({ "soCode": e.code })),
        )
    })?;
    let engine = Orchestrator::new(backend, store);
    {
        let mut guard = status.lock().unwrap_or_else(|e| e.into_inner());
        guard.initialized = true;
        guard.reconciling = true;
    }

    let bg_engine = Arc::clone(&engine);
    let bg_status = Arc::clone(&status);
    tokio::spawn(async move {
        let res = bg_engine.reconcile().await;
        let mut guard = bg_status.lock().unwrap_or_else(|e| e.into_inner());
        guard.reconciling = false;
        match res {
            Ok(report) => {
                guard.last_reconcile_report = Some(report);
                guard.last_reconcile_error = None;
            }
            Err(err) => {
                guard.last_reconcile_error = Some(err.to_string());
            }
        }
    });

    Ok(engine)
}

impl<B: SoBackend> RpcModule for OrchestrationModule<B> {
    fn name(&self) -> &'static str {
        "orchestration"
    }

    fn capabilities(&self) -> Vec<String> {
        vec![ORCHESTRATION_CAPABILITY.to_string()]
    }

    fn register(&self, registry: &mut Registry) -> Result<(), RpcError> {
        methods::register_all(registry, &self.inner)
    }

    fn status(&self) -> Option<Value> {
        Some(self.inner.status_value())
    }
}
