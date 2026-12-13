//! `ChatService`: the async layer that makes every agent chat an SO run.
//!
//! The pure model ([`crate::session::ChatSession`] and friends) decides; this layer executes
//! its effects against SO through [`sorcar_so::SoConnection`], keeps the local record in a
//! [`ChatStore`] and routes SO's live events to the right chat. The RPC layer pushes
//! [`ChatChange`]s from [`ChatService::changes`] to clients.

mod events;
mod persistence;
mod restore;
mod send;
mod start;

use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::Utc;
use sorcar_so::{SoConnection, SoError};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

use self::persistence::Persistence;
use crate::composer::SlashCommand;
use crate::history::ChatRecord;
use crate::notify::Notifier;
use crate::session::ChatSession;
use crate::status::ChatStatus;
use crate::store::{ChatStore, StoreError};
use crate::view::ChatViewModel;

pub use restore::RestoreReport;
pub use start::{start_failure_from_so, start_failure_view};

/// sorcar's id of a chat (not the SO run id).
pub type ChatId = String;

/// What changed in a chat, pushed to subscribers of [`ChatService::changes`].
#[derive(Debug, Clone, PartialEq)]
pub struct ChatChange {
    /// The chat that changed.
    pub chat_id: ChatId,
    /// What kind of change.
    pub kind: ChangeKind,
}

/// The kind of a [`ChatChange`].
#[derive(Debug, Clone, PartialEq)]
pub enum ChangeKind {
    /// A chat was started.
    Started,
    /// The transcript, header, composer or status changed: re-read [`ChatService::view`].
    Updated,
    /// The chat was restored from the store after a restart.
    Restored,
    /// The unread mark of the chat changed.
    Unread {
        /// The new mark.
        unread: bool,
    },
    /// The run's turn ended.
    Finished {
        /// Resulting chat status (`done`, `failed`, `cancelled`, or `working` when queued
        /// cards flushed into a new turn).
        status: ChatStatus,
        /// Raise a completion alert (finished in the background, outside the 5 s cooldown).
        notify: bool,
    },
    /// The chat was deleted.
    Deleted,
    /// Something went wrong that the chat itself does not show (for example, a store failure).
    Warning(String),
}

/// Why a chat operation failed.
#[derive(Debug, thiserror::Error)]
pub enum ChatError {
    /// No chat has this id.
    #[error("unknown chat {0}")]
    UnknownChat(String),
    /// The chat has no run (it never started).
    #[error("the chat has no run yet")]
    NoRun,
    /// The message is not in the `not_sent` state, so there is nothing to retry.
    #[error("message {0} cannot be retried")]
    NotRetryable(String),
    /// SO could not be reached or refused the call.
    #[error(transparent)]
    So(#[from] SoError),
    /// The local store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// What [`ChatService::send`] did with the text.
#[derive(Debug, Clone, PartialEq)]
pub enum SendOutcome {
    /// Empty text; nothing happened.
    Ignored,
    /// A composer command (`/new`, `/compact`). Nothing was sent to the run (CHAT-016).
    Command(SlashCommand),
    /// A command was refused, with the reason.
    Refused(String),
    /// The agent is working: the text is a queued card, not sent (CHAT-004).
    Queued {
        /// Id of the card.
        card_id: String,
    },
    /// SO accepted the message.
    Sent {
        /// Local id of the user turn.
        message_id: String,
    },
    /// SO (or the connection) refused the message: it is `not_sent` and can be retried.
    NotSent {
        /// Local id of the user turn.
        message_id: String,
        /// The error text.
        error: String,
    },
}

pub(crate) struct Slot {
    pub session: ChatSession,
    pub record: ChatRecord,
    /// The usage-limit notice was already completed from SO headroom.
    pub limit_checked: bool,
}

pub(crate) struct Inner {
    pub conn: SoConnection,
    pub store: ChatStore,
    pub chats: Mutex<HashMap<ChatId, Slot>>,
    pub focused: Mutex<Option<ChatId>>,
    pub notifier: Mutex<Notifier>,
    pub changes: broadcast::Sender<ChatChange>,
    pub seq: AtomicU64,
    pub listener: tokio::sync::Mutex<Option<JoinHandle<()>>>,
    persistence: Persistence,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.listener.get_mut().take() {
            h.abort();
        }
    }
}

impl Inner {
    pub(crate) fn lock(&self) -> MutexGuard<'_, HashMap<ChatId, Slot>> {
        self.chats.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn notify(&self, chat_id: &str, kind: ChangeKind) {
        // Nobody listening is fine.
        let _ = self.changes.send(ChatChange {
            chat_id: chat_id.to_string(),
            kind,
        });
    }

    pub(crate) fn next_id(&self, prefix: &str) -> String {
        let n = self.seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("{prefix}-{}-{n}", uuid::Uuid::new_v4().simple())
    }

    fn focus_chat(&self, chat_id: &str) -> Result<(), ChatError> {
        let was_unread = self.update_chat(chat_id, |slot, writes| {
            *self.focused.lock().unwrap_or_else(|e| e.into_inner()) = Some(chat_id.to_string());
            let was_unread = std::mem::take(&mut slot.record.unread);
            if was_unread {
                writes.record(slot, false);
            }
            Ok(was_unread)
        })?;
        if was_unread {
            self.notify(chat_id, ChangeKind::Unread { unread: false });
        }
        Ok(())
    }
}

/// Every agent chat of the app as an SO run. Clone-able handle; see the [module docs](self).
#[derive(Clone)]
pub struct ChatService {
    pub(crate) inner: Arc<Inner>,
}

impl std::fmt::Debug for ChatService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatService").finish_non_exhaustive()
    }
}

impl ChatService {
    /// A service over `conn` that records chats in `store`. Nothing connects until the first
    /// [`ChatService::start`] or [`ChatService::restore`]; this does not need a runtime.
    pub fn new(conn: SoConnection, store: ChatStore) -> Self {
        let (changes, _) = broadcast::channel(256);
        Self {
            inner: Arc::new(Inner {
                conn,
                store,
                chats: Mutex::new(HashMap::new()),
                focused: Mutex::new(None),
                notifier: Mutex::new(Notifier::new()),
                changes,
                seq: AtomicU64::new(0),
                listener: tokio::sync::Mutex::new(None),
                persistence: Persistence::default(),
            }),
        }
    }

    /// Changes of any chat, for the RPC layer to push to clients.
    pub fn changes(&self) -> broadcast::Receiver<ChatChange> {
        self.inner.changes.subscribe()
    }

    /// Everything a chat view renders.
    pub fn view(&self, chat_id: &str) -> Result<ChatViewModel, ChatError> {
        let chats = self.inner.lock();
        let slot = chats
            .get(chat_id)
            .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
        Ok(ChatViewModel::from_session(&slot.session, Utc::now()))
    }

    /// The SO run id of a chat, once it started.
    pub fn run_id(&self, chat_id: &str) -> Result<Option<String>, ChatError> {
        let chats = self.inner.lock();
        let slot = chats
            .get(chat_id)
            .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
        Ok(slot.session.run_id.clone())
    }

    /// The chat history (CHAT-018): chats of `scope` (a workspace path; all when `None`) whose
    /// title or first message contains `search` (case-insensitive), newest activity first.
    pub fn list(
        &self,
        scope: Option<&str>,
        search: Option<&str>,
    ) -> Result<Vec<ChatRecord>, ChatError> {
        Ok(self.inner.store.list(scope, search)?)
    }

    /// Off-thread counterpart of [`Self::list`].
    pub async fn list_async(
        &self,
        scope: Option<&str>,
        search: Option<&str>,
    ) -> Result<Vec<ChatRecord>, ChatError> {
        Ok(self
            .inner
            .store
            .list_async(scope.map(String::from), search.map(String::from))
            .await?)
    }

    /// The user looks at this chat now: it is no longer unread (CHAT-014) and a completion
    /// in it raises no alert.
    pub fn focus(&self, chat_id: &str) -> Result<(), ChatError> {
        self.inner
            .store_operation_sync(|inner| inner.focus_chat(chat_id))
    }

    /// Off-thread counterpart of [`Self::focus`].
    pub async fn focus_async(&self, chat_id: &str) -> Result<(), ChatError> {
        let chat_id = chat_id.to_string();
        self.inner
            .store_operation(move |inner| inner.focus_chat(&chat_id))
            .await?
    }

    /// No chat is focused (the user switched away).
    pub fn blur(&self) {
        *self.inner.focused.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Workspaces that hold at least one unread chat (CHAT-014).
    pub fn unread_workspaces(&self) -> Vec<String> {
        let chats = self.inner.lock();
        let mut out: Vec<String> = chats
            .values()
            .filter(|s| s.record.unread)
            .map(|s| s.record.workspace.clone())
            .collect();
        out.sort();
        out.dedup();
        out
    }
}
