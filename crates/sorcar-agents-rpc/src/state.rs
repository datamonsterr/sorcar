//! State shared by every handler: the lazily created SO connection and services.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::{Value, json};
use sorcar_agents::accounts::{AccountService, AccountServiceOptions, SignIn};
use sorcar_agents::service::{ChangeKind, ChatChange, ChatService};
use sorcar_agents::store::ChatStore;
use sorcar_rpc::{CallContext, ErrorCode, EventBus, RpcError};
use sorcar_so::{SoConfig, SoConnection};
use tokio::sync::OnceCell;
use tokio::sync::broadcast::{Receiver, error::RecvError};

use crate::errors::{SO_UNREACHABLE, chat_error, domain_error};
use crate::workspace::WorkspaceResolver;

/// Topic of chat changes.
pub const CHAT_TOPIC: &str = "chat";
/// Topic of account changes.
pub const ACCOUNT_TOPIC: &str = "account";

pub(crate) struct Shared {
    /// Created on first use from the environment, or preset by [`crate::AgentsModule::new`].
    pub(crate) conn: OnceCell<SoConnection>,
    pub(crate) chat_db: PathBuf,
    pub(crate) resolver: Arc<dyn WorkspaceResolver>,
    pub(crate) account_options: AccountServiceOptions,
    chats: OnceCell<ChatService>,
    accounts: OnceCell<AccountService>,
    pub(crate) sign_ins: Mutex<HashMap<String, SignIn>>,
}

impl Shared {
    pub(crate) fn new(
        conn: Option<SoConnection>,
        chat_db: PathBuf,
        resolver: Arc<dyn WorkspaceResolver>,
        account_options: AccountServiceOptions,
    ) -> Self {
        Self {
            conn: OnceCell::new_with(conn),
            chat_db,
            resolver,
            account_options,
            chats: OnceCell::new(),
            accounts: OnceCell::new(),
            sign_ins: Mutex::new(HashMap::new()),
        }
    }

    /// The SO connection handle (a handle only: nothing connects until a call is made).
    async fn connection(&self) -> Result<SoConnection, RpcError> {
        self.conn
            .get_or_try_init(|| async {
                let cfg = SoConfig::from_env().map_err(|e| {
                    domain_error(
                        ErrorCode::Unavailable,
                        SO_UNREACHABLE,
                        format!("cannot locate the SO daemon: {e}"),
                        json!({}),
                    )
                })?;
                Ok::<_, RpcError>(SoConnection::new(cfg))
            })
            .await
            .cloned()
    }

    /// The chat service; created (store opened, change forwarding started, chats restored)
    /// on first use.
    pub(crate) async fn chats(&self, ctx: &CallContext) -> Result<&ChatService, RpcError> {
        self.chats
            .get_or_try_init(|| async {
                let conn = self.connection().await?;
                let path = self.chat_db.clone();
                let store = tokio::task::spawn_blocking(move || open_chat_store(&path))
                    .await
                    .map_err(|e| {
                        RpcError::new(ErrorCode::Internal, format!("chat store task: {e}"))
                    })??;
                let svc = ChatService::new(conn, store);
                tokio::spawn(forward_changes(svc.changes(), ctx.events()));
                // Restoring connects to SO (it re-attaches the event listener), so a profile
                // without chats skips it. An unreachable SO leaves the restored chats with
                // their local turns.
                if !svc
                    .list_async(None, None)
                    .await
                    .map_err(|e| chat_error(&e))?
                    .is_empty()
                {
                    svc.restore().await.map_err(|e| chat_error(&e))?;
                }
                Ok::<_, RpcError>(svc)
            })
            .await
    }

    /// The account service, created on first use.
    pub(crate) async fn accounts(&self) -> Result<&AccountService, RpcError> {
        self.accounts
            .get_or_try_init(|| async {
                let conn = self.connection().await?;
                Ok::<_, RpcError>(AccountService::with_options(
                    conn,
                    self.account_options.clone(),
                ))
            })
            .await
    }

    /// Whether any handler needed SO yet.
    pub(crate) fn in_use(&self) -> bool {
        self.chats.initialized() || self.accounts.initialized()
    }

    pub(crate) fn sign_ins(&self) -> std::sync::MutexGuard<'_, HashMap<String, SignIn>> {
        self.sign_ins.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn open_chat_store(path: &std::path::Path) -> Result<ChatStore, RpcError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!("cannot create {}: {e}", dir.display()),
            )
        })?;
    }
    ChatStore::open(path).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("cannot open {}: {e}", path.display()),
        )
    })
}

/// Forwards every [`ChatChange`] to the `chat` topic until the service is gone.
async fn forward_changes(mut rx: Receiver<ChatChange>, events: EventBus) {
    loop {
        match rx.recv().await {
            Ok(change) => events.publish(CHAT_TOPIC, change_payload(&change)),
            // Missed some: tell subscribers to re-read what they show.
            Err(RecvError::Lagged(missed)) => {
                events.publish(
                    CHAT_TOPIC,
                    json!({ "chatId": null, "kind": "lagged", "missed": missed }),
                );
            }
            Err(RecvError::Closed) => return,
        }
    }
}

/// The event payload of a chat change: `{chatId, kind, ...}`.
pub(crate) fn change_payload(change: &ChatChange) -> Value {
    let mut payload = json!({ "chatId": change.chat_id });
    let (kind, extra) = match &change.kind {
        ChangeKind::Started => ("started", json!({})),
        ChangeKind::Updated => ("updated", json!({})),
        ChangeKind::Restored => ("restored", json!({})),
        ChangeKind::Unread { unread } => ("unread", json!({ "unread": unread })),
        ChangeKind::Finished { status, notify } => (
            "finished",
            json!({ "status": status.as_str(), "notify": notify }),
        ),
        ChangeKind::Deleted => ("deleted", json!({})),
        ChangeKind::Warning(message) => ("warning", json!({ "message": message })),
    };
    if let (Some(obj), Some(extra)) = (payload.as_object_mut(), extra.as_object()) {
        obj.insert("kind".into(), json!(kind));
        obj.extend(extra.clone());
    }
    payload
}

/// Serializes a service value for a reply.
pub(crate) fn to_json<T: Serialize>(value: &T) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))
}

/// Publishes an account change on the `account` topic.
pub(crate) fn publish_account(ctx: &CallContext, kind: &str, account: &str) {
    ctx.events()
        .publish(ACCOUNT_TOPIC, json!({ "kind": kind, "account": account }));
}
