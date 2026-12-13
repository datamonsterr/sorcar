//! Method registry, pluggable RPC modules, and per-call execution context.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{Map, Value};
use tokio::sync::watch;

use crate::events::{ConnectionSink, EventBus};
use crate::proto::{ErrorCode, RpcError};

/// Pinned boxed future returned by every RPC [`Handler`].
pub type HandlerFuture = Pin<Box<dyn Future<Output = Result<Value, RpcError>> + Send>>;

/// Asynchronous RPC method handler.
pub trait Handler: Send + Sync + 'static {
    /// Executes the method for `ctx` and `params`.
    fn call(&self, ctx: CallContext, params: Value) -> HandlerFuture;
}

impl<F, Fut> Handler for F
where
    F: Fn(CallContext, Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, RpcError>> + Send + 'static,
{
    fn call(&self, ctx: CallContext, params: Value) -> HandlerFuture {
        Box::pin((self)(ctx, params))
    }
}

/// Pluggable RPC module registered into a [`Registry`].
pub trait RpcModule: Send + Sync + 'static {
    /// Module name (used as key in `status.get` `modules` map).
    fn name(&self) -> &'static str;

    /// Capability identifiers advertised by this module (e.g. `"workspace.v1"`).
    fn capabilities(&self) -> Vec<String> {
        vec![]
    }

    /// Registers all methods provided by this module into `registry`.
    fn register(&self, registry: &mut Registry) -> Result<(), RpcError>;

    /// Optional live module status merged into `status.get` under [`RpcModule::name`].
    fn status(&self) -> Option<Value> {
        None
    }
}

/// Per-call execution context passed to RPC handlers.
#[derive(Debug, Clone)]
pub struct CallContext {
    runtime_id: String,
    request_id: Option<Value>,
    events: EventBus,
    cancel_rx: watch::Receiver<bool>,
    conn_sink: Option<ConnectionSink>,
}

impl CallContext {
    pub(crate) fn new(
        runtime_id: String,
        request_id: Option<Value>,
        events: EventBus,
        cancel_rx: watch::Receiver<bool>,
        conn_sink: Option<ConnectionSink>,
    ) -> Self {
        Self {
            runtime_id,
            request_id,
            events,
            cancel_rx,
            conn_sink,
        }
    }

    /// Creates an in-process [`CallContext`] for direct local calls.
    pub fn local(runtime_id: impl Into<String>, events: EventBus) -> Self {
        let (_tx, cancel_rx) = watch::channel(false);
        Self {
            runtime_id: runtime_id.into(),
            request_id: None,
            events,
            cancel_rx,
            conn_sink: None,
        }
    }

    /// Returns a handle to the runtime's [`EventBus`].
    pub fn events(&self) -> EventBus {
        self.events.clone()
    }

    /// Returns the JSON-RPC request ID, or `None` for notifications and local calls.
    pub fn request_id(&self) -> Option<&Value> {
        self.request_id.as_ref()
    }

    /// Whether this call was dispatched directly by the embedded runtime.
    pub fn is_local(&self) -> bool {
        self.conn_sink.is_none()
    }

    /// Returns the active runtime ID.
    pub fn runtime_id(&self) -> &str {
        &self.runtime_id
    }

    /// Returns `true` if this request has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        *self.cancel_rx.borrow()
    }

    /// Resolves once this request is cancelled.
    pub async fn cancelled(&self) {
        let mut rx = self.cancel_rx.clone();
        wait_true(&mut rx).await;
    }

    pub(crate) fn connection_sink(&self) -> Option<&ConnectionSink> {
        self.conn_sink.as_ref()
    }
}

/// Method and module registry shared by the IPC server and local in-process callers.
#[derive(Default)]
pub struct Registry {
    handlers: HashMap<String, Arc<dyn Handler>>,
    modules: Vec<Arc<dyn RpcModule>>,
    capabilities: BTreeSet<String>,
    events: EventBus,
}

impl Registry {
    /// Creates an empty [`Registry`] with its own [`EventBus`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the [`EventBus`] associated with this registry.
    pub fn events(&self) -> EventBus {
        self.events.clone()
    }

    /// Adds a capability string advertised in `status.get`.
    pub fn add_capability(&mut self, capability: impl Into<String>) {
        self.capabilities.insert(capability.into());
    }

    /// Registers a single RPC method handler. Returns [`ErrorCode::Conflict`] on duplicate names.
    pub fn register(
        &mut self,
        method: impl Into<String>,
        handler: impl Handler,
    ) -> Result<(), RpcError> {
        let name = method.into();
        if self.handlers.contains_key(&name) {
            return Err(RpcError::new(
                ErrorCode::Conflict,
                format!("Duplicate RPC method: {name}"),
            ));
        }
        self.handlers.insert(name, Arc::new(handler));
        Ok(())
    }

    /// Registers an [`RpcModule`] and records its capabilities and status provider.
    pub fn add_module(&mut self, module: Arc<dyn RpcModule>) -> Result<(), RpcError> {
        module.register(self)?;
        for cap in module.capabilities() {
            self.capabilities.insert(cap);
        }
        self.modules.push(module);
        Ok(())
    }

    /// Lists all registered method names in sorted order.
    pub fn methods(&self) -> Vec<String> {
        let mut names: Vec<String> = self.handlers.keys().cloned().collect();
        names.sort();
        names
    }

    /// Lists all registered capabilities in sorted order.
    pub fn capabilities(&self) -> Vec<String> {
        self.capabilities.iter().cloned().collect()
    }

    /// Collects live `status()` objects from every registered module.
    pub fn module_statuses(&self) -> Map<String, Value> {
        let mut out = Map::new();
        for module in &self.modules {
            if let Some(status) = module.status() {
                out.insert(module.name().to_string(), status);
            }
        }
        out
    }

    /// Dispatches `method` with `params` using `ctx`.
    pub async fn call(
        &self,
        ctx: CallContext,
        method: &str,
        params: Value,
    ) -> Result<Value, RpcError> {
        let Some(handler) = self.handlers.get(method).cloned() else {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("Unknown method: {method}"),
            ));
        };
        handler.call(ctx, params).await
    }
}

pub(crate) async fn wait_true(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}
