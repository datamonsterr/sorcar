//! JSON-RPC module exposing `terminal.*` methods backed by `sorcar-ptyd`.

mod errors;
mod selector;
mod terminals;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use sorcar_core::paths::db_path;
use sorcar_core::store::Store;
use sorcar_rpc::proto::{ErrorCode, RpcError};
use sorcar_rpc::server::{Registry, RpcModule};
use sorcar_terminal::client::{ClientError, PtydClient};
use sorcar_terminal::protocol::Endpoint;
use tokio::sync::Mutex as AsyncMutex;

use crate::errors::{client_to_rpc, core_to_rpc};

/// Timeout used when spawning and connecting to `sorcar-ptyd`.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Returns the per-profile IPC endpoint for `sorcar-ptyd`.
///
/// - Unix: `<data_dir>/ptyd.sock`
/// - Windows: `\\.\pipe\sorcar-ptyd-<fnv1a64(data_dir)>`
pub fn ptyd_endpoint(data_dir: &Path) -> Endpoint {
    #[cfg(unix)]
    {
        Endpoint::from_path(data_dir.join("ptyd.sock"))
    }
    #[cfg(windows)]
    {
        let hash = fnv1a_64(data_dir.to_string_lossy().as_bytes());
        Endpoint::from_name(format!("sorcar-ptyd-{hash:016x}"))
    }
}

#[cfg(windows)]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = OFFSET_BASIS;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// Shared handle to the lazily connected, auto-reconnecting `sorcar-ptyd` client.
#[derive(Clone)]
pub(crate) struct PtydHandle {
    endpoint: Endpoint,
    ptyd_exe: Option<PathBuf>,
    client: Arc<AsyncMutex<Option<Arc<PtydClient>>>>,
}

impl std::fmt::Debug for PtydHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtydHandle")
            .field("endpoint", &self.endpoint)
            .field("ptyd_exe", &self.ptyd_exe)
            .finish_non_exhaustive()
    }
}

impl PtydHandle {
    fn new(data_dir: &Path, ptyd_exe: Option<PathBuf>) -> Self {
        Self {
            endpoint: ptyd_endpoint(data_dir),
            ptyd_exe,
            client: Arc::new(AsyncMutex::new(None)),
        }
    }

    async fn get_or_connect(&self) -> Result<Arc<PtydClient>, RpcError> {
        let mut guard = self.client.lock().await;
        if let Some(existing) = guard.as_ref() {
            return Ok(Arc::clone(existing));
        }
        let exe = resolve_ptyd_exe(self.ptyd_exe.as_deref())?;
        let connected = PtydClient::connect_or_spawn(&self.endpoint, &exe, CONNECT_TIMEOUT)
            .await
            .map_err(client_to_rpc)?;
        let arc = Arc::new(connected);
        *guard = Some(Arc::clone(&arc));
        Ok(arc)
    }

    async fn drop_if_same(&self, failed: &Arc<PtydClient>) {
        let mut guard = self.client.lock().await;
        if let Some(current) = guard.as_ref()
            && Arc::ptr_eq(current, failed)
        {
            *guard = None;
        }
    }

    /// Runs `op` with a connected [`PtydClient`], dropping the cached client and reconnecting
    /// once if the call fails with [`ClientError::Disconnected`].
    pub(crate) async fn call<F, Fut, T>(&self, op: F) -> Result<T, RpcError>
    where
        F: Fn(Arc<PtydClient>) -> Fut,
        Fut: Future<Output = Result<T, ClientError>>,
    {
        let client = self.get_or_connect().await?;
        match op(Arc::clone(&client)).await {
            Ok(val) => Ok(val),
            Err(ClientError::Disconnected) => {
                self.drop_if_same(&client).await;
                let fresh = self.get_or_connect().await?;
                op(fresh).await.map_err(client_to_rpc)
            }
            Err(err) => Err(client_to_rpc(err)),
        }
    }
}

fn resolve_ptyd_exe(explicit: Option<&Path>) -> Result<PathBuf, RpcError> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    if let Some(env_path) = std::env::var_os("SORCAR_PTYD_EXE")
        && !env_path.is_empty()
    {
        return Ok(PathBuf::from(env_path));
    }
    let current = std::env::current_exe().map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to locate current executable: {e}"),
        )
    })?;
    let dir = current.parent().ok_or_else(|| {
        RpcError::new(
            ErrorCode::Internal,
            "current executable has no parent directory",
        )
    })?;
    let bin_name = format!("sorcar-ptyd{}", std::env::consts::EXE_SUFFIX);
    Ok(dir.join(bin_name))
}

/// JSON-RPC module exposing `terminal.*` methods on top of `sorcar-ptyd`.
#[derive(Debug)]
pub struct TerminalModule {
    store: Arc<Mutex<Store>>,
    ptyd: PtydHandle,
}

impl TerminalModule {
    /// Opens the SQLite store under `data_dir` and prepares a [`TerminalModule`] that connects
    /// lazily to the per-profile `sorcar-ptyd` daemon.
    pub fn open(data_dir: &Path, ptyd_exe: Option<PathBuf>) -> Result<Self, RpcError> {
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
        Ok(Self {
            store: Arc::new(Mutex::new(store)),
            ptyd: PtydHandle::new(data_dir, ptyd_exe),
        })
    }
}

impl RpcModule for TerminalModule {
    fn name(&self) -> &'static str {
        "terminals"
    }

    fn capabilities(&self) -> Vec<String> {
        vec!["terminal.v1".to_string()]
    }

    fn register(&self, registry: &mut Registry) -> Result<(), RpcError> {
        terminals::register(registry, &self.store, &self.ptyd)
    }

    fn status(&self) -> Option<Value> {
        let connected = self.ptyd.client.try_lock().is_ok_and(|g| g.is_some());
        Some(json!({ "connected": connected }))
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
