//! RPC module exposing sorcar's agent chats and SO accounts over the sorcar JSON-RPC runtime.
//!
//! [`AgentsModule`] registers `chat.*`, `account.*` and `so.status`. Services are created on
//! the first call that needs them, so a runtime that never touches chats or accounts never
//! contacts SO. Chat changes are published on the `chat` topic and account changes on the
//! `account` topic of the runtime's event bus.
//!
//! Errors carry domain codes in `error.data.code`: `so_unavailable` (SO has no eligible
//! account; `data.openAccounts` is `true`), `so_unreachable` (the daemon cannot be reached;
//! the message names the socket), `not_found`, `invalid_argument`, `confirmation_mismatch`.

mod account;
mod chat;
pub mod errors;
mod params;
mod state;
mod workers;
pub mod workspace;

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use sorcar_agents::accounts::AccountServiceOptions;
use sorcar_rpc::{CallContext, Registry, RpcError, RpcModule};
use sorcar_so::SoConnection;

pub use state::{ACCOUNT_TOPIC, CHAT_TOPIC};
pub use workspace::{PathOnly, WorkspaceResolver};

use state::Shared;

/// The agents RPC module. See the [crate docs](crate).
pub struct AgentsModule {
    shared: Arc<Shared>,
}

impl AgentsModule {
    /// A module over `conn`, keeping chats in the SQLite file `chat_db`.
    pub fn new(conn: SoConnection, chat_db: PathBuf) -> Self {
        Self::build(Some(conn), chat_db, Arc::new(PathOnly), None)
    }

    /// A module that locates SO from the environment (`SO_SOCKET`, `SO_CONFIG_DIR`, ...) on
    /// first use. Infallible: a failure to locate SO is reported by the first call instead.
    pub fn from_env(chat_db: PathBuf) -> Self {
        Self::build(None, chat_db, Arc::new(PathOnly), None)
    }

    fn build(
        conn: Option<SoConnection>,
        chat_db: PathBuf,
        resolver: Arc<dyn WorkspaceResolver>,
        options: Option<AccountServiceOptions>,
    ) -> Self {
        Self {
            shared: Arc::new(Shared::new(
                conn,
                chat_db,
                resolver,
                options.unwrap_or_default(),
            )),
        }
    }

    /// Replaces how the `workspace` parameter is resolved (default: [`PathOnly`]).
    #[must_use]
    pub fn with_workspace_resolver(self, resolver: Arc<dyn WorkspaceResolver>) -> Self {
        let s = &self.shared;
        Self::build(
            s.conn.get().cloned(),
            s.chat_db.clone(),
            resolver,
            Some(s.account_options.clone()),
        )
    }

    /// Replaces the account service options (poll interval, `PATH`, home directory).
    #[must_use]
    pub fn with_account_options(self, options: AccountServiceOptions) -> Self {
        let s = &self.shared;
        Self::build(
            s.conn.get().cloned(),
            s.chat_db.clone(),
            Arc::clone(&s.resolver),
            Some(options),
        )
    }
}

/// Registers `name` with a handler that gets the shared state.
pub(crate) fn route<F, Fut>(
    reg: &mut Registry,
    shared: &Arc<Shared>,
    name: &str,
    handler: F,
) -> Result<(), RpcError>
where
    F: Fn(Arc<Shared>, CallContext, Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, RpcError>> + Send + 'static,
{
    let shared = Arc::clone(shared);
    reg.register(name, move |ctx: CallContext, params: Value| {
        handler(Arc::clone(&shared), ctx, params)
    })
}

impl RpcModule for AgentsModule {
    fn name(&self) -> &'static str {
        "agents"
    }

    fn capabilities(&self) -> Vec<String> {
        vec!["chat.v1".to_string(), "account.v1".to_string()]
    }

    fn register(&self, registry: &mut Registry) -> Result<(), RpcError> {
        chat::register(registry, &self.shared)?;
        account::register(registry, &self.shared)
    }

    fn status(&self) -> Option<Value> {
        let socket = self.shared.conn.get().map(|c| c.config().socket_display());
        Some(json!({
            "so": if self.shared.in_use() { "in_use" } else { "not_contacted" },
            "socket": socket,
            "chatDb": self.shared.chat_db.display().to_string(),
        }))
    }
}
