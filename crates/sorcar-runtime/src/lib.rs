//! The sorcar runtime: embedded by the app, run headless by `sorcar serve` (ADR-0002).

use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};
use sorcar_orchestration_rpc::OrchestrationModule;
use sorcar_rpc::discovery::{self, RuntimeInfo};
use sorcar_rpc::events::{EventBus, register_event_methods};
use sorcar_rpc::lock::ProfileLock;
use sorcar_rpc::profile::Profile;
use sorcar_rpc::proto::{ErrorCode, PROTOCOL_VERSION, RpcError};
use sorcar_rpc::server::{CallContext, Registry, RpcModule, Server, ServerConfig};
use sorcar_rpc::transport::Listener;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use uuid::Uuid;

pub use sorcar_terminal_rpc::ptyd_endpoint;

/// Builder for starting a sorcar runtime bound to a [`Profile`].
pub struct RuntimeBuilder {
    profile: Profile,
    modules: Vec<Arc<dyn RpcModule>>,
    orchestration: Arc<OrchestrationModule>,
    keepalive_interval: Duration,
}

impl RuntimeBuilder {
    /// Creates a new [`RuntimeBuilder`] for `profile` with the default 15-second keepalive.
    pub fn new(profile: Profile) -> Self {
        Self {
            orchestration: Arc::new(OrchestrationModule::new(profile.dir.clone())),
            profile,
            modules: Vec::new(),
            keepalive_interval: Duration::from_secs(15),
        }
    }

    /// Supply an embedded supervisor-backed engine instead of resolving SO from the environment.
    pub fn with_orchestration(mut self, module: OrchestrationModule) -> Self {
        self.orchestration = Arc::new(module);
        self
    }

    /// Adds an [`RpcModule`] whose methods, capabilities, and status are exposed by this runtime.
    pub fn module(mut self, module: Arc<dyn RpcModule>) -> Self {
        self.modules.push(module);
        self
    }

    /// Adds the workspace, project and git module, storing its data in the profile directory.
    pub fn with_workspaces(self) -> Result<Self, RpcError> {
        let module = sorcar_workspace_rpc::WorkspaceModule::open(self.profile.dir())?;
        Ok(self.module(Arc::new(module)))
    }

    /// Adds the terminal module, storing its mapping in the profile directory and connecting lazily to `sorcar-ptyd`.
    pub fn with_terminals(self) -> Result<Self, RpcError> {
        let module = sorcar_terminal_rpc::TerminalModule::open(self.profile.dir(), None)?;
        Ok(self.module(Arc::new(module)))
    }

    /// Adds the agents module (`chat.*`, `account.*`, `so.status`) with its chat database at
    /// `<profile dir>/chats.db`. It contacts SO lazily, on the first chat or account call.
    pub fn with_agents(self) -> Self {
        let chat_db = self.profile.dir().join("chats.db");
        self.module(Arc::new(sorcar_agents_rpc::AgentsModule::from_env(chat_db)))
    }

    /// Adds every module a real runtime serves (`sorcar serve`, the app, [`serve_headless`]):
    /// workspaces, terminals and agents.
    pub fn with_default_modules(self) -> Result<Self, RpcError> {
        Ok(self.with_workspaces()?.with_terminals()?.with_agents())
    }

    /// Sets the `$/keepalive` interval used by the JSON-RPC server.
    pub fn keepalive_interval(mut self, interval: Duration) -> Self {
        self.keepalive_interval = interval;
        self
    }

    /// Acquires the profile lock, binds the IPC listener, writes `runtime.json`, and starts serving.
    pub async fn start(self) -> Result<RuntimeHandle, RpcError> {
        let lock = ProfileLock::acquire(&self.profile)?;
        let runtime_id = Uuid::new_v4().to_string();
        let auth_token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let pid = std::process::id();
        let started_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;

        let (listener, endpoint) = Listener::bind(&self.profile, &runtime_id)?;

        let mut registry = Registry::new();
        register_event_methods(&mut registry)?;
        registry.add_module(self.orchestration)?;
        for module in self.modules {
            registry.add_module(module)?;
        }

        let registry_slot: Arc<OnceLock<Weak<Registry>>> = Arc::new(OnceLock::new());
        register_status_method(&mut registry, &runtime_id, pid, started_at, &registry_slot)?;

        let registry = Arc::new(registry);
        let _ = registry_slot.set(Arc::downgrade(&registry));
        let events = registry.events();

        let info = RuntimeInfo {
            runtime_id: runtime_id.clone(),
            pid,
            endpoint,
            auth_token: auth_token.clone(),
            started_at,
        };

        discovery::write(&self.profile, &info)?;

        let server_config = ServerConfig {
            runtime_id,
            auth_token,
            keepalive_interval: self.keepalive_interval,
        };
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let server_registry = Arc::clone(&registry);
        let server_task = tokio::spawn(async move {
            Server::serve(listener, server_registry, server_config, async move {
                loop {
                    if *shutdown_rx.borrow_and_update() {
                        break;
                    }
                    if shutdown_rx.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await
        });

        Ok(RuntimeHandle {
            profile: self.profile,
            info,
            events,
            registry,
            lock: Some(lock),
            shutdown_tx: Some(shutdown_tx),
            server_task: Some(server_task),
            cleaned_up: false,
        })
    }
}

fn register_status_method(
    registry: &mut Registry,
    runtime_id: &str,
    pid: u32,
    started_at: u64,
    registry_slot: &Arc<OnceLock<Weak<Registry>>>,
) -> Result<(), RpcError> {
    let runtime_id = runtime_id.to_string();
    let slot = Arc::clone(registry_slot);

    registry.register("status.get", move |_ctx: CallContext, _params: Value| {
        let runtime_id = runtime_id.clone();
        let slot = Arc::clone(&slot);
        async move {
            let (capabilities, modules) = match slot.get().and_then(Weak::upgrade) {
                Some(reg) => (reg.capabilities(), reg.module_statuses()),
                None => (Vec::new(), Map::new()),
            };
            Ok(json!({
                "runtimeId": runtime_id,
                "version": env!("CARGO_PKG_VERSION"),
                "protocolVersion": PROTOCOL_VERSION,
                "pid": pid,
                "startedAt": started_at,
                "capabilities": capabilities,
                "modules": Value::Object(modules),
            }))
        }
    })
}

/// Handle to a running sorcar runtime instance.
pub struct RuntimeHandle {
    profile: Profile,
    info: RuntimeInfo,
    events: EventBus,
    registry: Arc<Registry>,
    lock: Option<ProfileLock>,
    shutdown_tx: Option<watch::Sender<bool>>,
    server_task: Option<JoinHandle<Result<(), RpcError>>>,
    cleaned_up: bool,
}

impl RuntimeHandle {
    /// Discovery metadata for this running instance.
    pub fn info(&self) -> &RuntimeInfo {
        &self.info
    }

    /// Event bus shared with the IPC server and in-process subscribers.
    pub fn events(&self) -> EventBus {
        self.events.clone()
    }

    /// Returns a client for the same registry served over IPC.
    pub fn local_client(&self) -> LocalClient {
        LocalClient {
            context: CallContext::local(self.info.runtime_id.clone(), self.events.clone()),
            registry: Arc::clone(&self.registry),
        }
    }

    /// Invokes an RPC method in-process against the same registry served over IPC.
    pub async fn call_local(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.local_client().call(method, params).await
    }

    /// Waits for the underlying IPC server task to exit.
    pub async fn wait(&mut self) -> Result<(), RpcError> {
        let Some(task) = self.server_task.take() else {
            return Ok(());
        };
        task.await.map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!("runtime server task failed: {e}"),
            )
        })?
    }

    /// Gracefully stops the server, removes `runtime.json` and the socket, and releases the lock.
    pub async fn shutdown(mut self) -> Result<(), RpcError> {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(true);
        }
        let server_res = match self.server_task.take() {
            Some(task) => task.await.map_err(|e| {
                RpcError::new(
                    ErrorCode::Internal,
                    format!("runtime server task failed: {e}"),
                )
            })?,
            None => Ok(()),
        };
        let cleanup_res = self.cleanup_files();
        self.cleaned_up = true;
        drop(self.lock.take());
        server_res.and(cleanup_res)
    }

    fn cleanup_files(&self) -> Result<(), RpcError> {
        let remove_json = discovery::remove(&self.profile);
        #[cfg(unix)]
        {
            let _ = std::fs::remove_file(self.profile.socket_path());
        }
        remove_json
    }
}

/// In-process RPC access to an embedded runtime.
#[derive(Clone)]
pub struct LocalClient {
    context: CallContext,
    registry: Arc<Registry>,
}

impl LocalClient {
    /// Invokes a method in the shared runtime registry.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.registry
            .call(self.context.clone(), method, params)
            .await
    }

    /// Returns the event bus served by the runtime.
    pub fn events(&self) -> EventBus {
        self.context.events()
    }
}

impl Drop for RuntimeHandle {
    fn drop(&mut self) {
        if !self.cleaned_up {
            if let Some(tx) = self.shutdown_tx.take() {
                let _ = tx.send(true);
            }
            if let Some(task) = self.server_task.take() {
                task.abort();
            }
            let _ = self.cleanup_files();
            drop(self.lock.take());
            self.cleaned_up = true;
        }
    }
}

/// Starts a headless runtime with the default modules, serves until Ctrl-C, and shuts down cleanly.
pub async fn serve_headless(profile: Profile) -> Result<(), RpcError> {
    let handle = RuntimeBuilder::new(profile)
        .with_default_modules()?
        .start()
        .await?;
    if let Err(err) = tokio::signal::ctrl_c().await {
        let _ = handle.shutdown().await;
        return Err(RpcError::new(
            ErrorCode::Internal,
            format!("failed to listen for ctrl_c: {err}"),
        ));
    }
    handle.shutdown().await
}
