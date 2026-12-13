//! Starting a chat: spawn the SO run, record its id only on success (CHAT-001, CHAT-019).

use chrono::Utc;
use so_core::proto::GetRunParams;
use sorcar_so::SoError;

use super::{ChangeKind, ChatError, ChatId, ChatService, Slot, persistence::Writes};
use crate::history::ChatRecord;
use crate::naming::chat_title;
use crate::session::ChatSession;
use crate::spawn::{
    ChatStartRequest, StartFailure, start_failure_from_rpc, start_failure_unreachable,
    to_spawn_params,
};
use crate::status::ChatStatus;
use crate::transcript::TurnKind;
use crate::view::ChatViewModel;

/// Explains a failed SO call for the error banner (CHAT-019): `UNAVAILABLE` carries SO's own
/// message and an accounts link, any other SO error only its message, an unreachable daemon
/// names the socket path.
pub fn start_failure_from_so(err: &SoError) -> StartFailure {
    match err {
        SoError::Rpc { code, message } => start_failure_from_rpc(*code, message),
        SoError::Unreachable { socket, .. } => start_failure_unreachable(socket),
        other => StartFailure {
            message: other.to_string(),
            code: None,
            open_accounts: false,
        },
    }
}

/// The view of a chat that could not start: the failure in the banner, no run (CHAT-019).
pub fn start_failure_view(req: &ChatStartRequest, failure: StartFailure) -> ChatViewModel {
    let mut session = ChatSession::new("failed-start", req.workspace_path.clone());
    session.start_failed(failure);
    ChatViewModel::from_session(&session, Utc::now())
}

impl ChatService {
    /// The start request of `/new` in chat `chat_id` (CHAT-016): the same workspace and the
    /// same harness, with `prompt` as the first message. Nothing is sent to the old run; start
    /// the returned request with [`ChatService::start`].
    pub fn new_chat_request(
        &self,
        chat_id: &str,
        prompt: &str,
    ) -> Result<ChatStartRequest, ChatError> {
        let chats = self.inner.lock();
        let slot = chats
            .get(chat_id)
            .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
        let harness = slot.session.header.harness.or(slot.record.harness);
        Ok(ChatStartRequest {
            workspace_path: slot.session.workspace.clone(),
            harness: harness.map(|h| h.to_string()),
            prompt: prompt.to_string(),
            ..ChatStartRequest::default()
        })
    }

    /// Starts a chat: SO spawns a run with cwd = the workspace, isolation none and prose
    /// result on; harness, account and model are pinned when the request names them and left
    /// to SO routing otherwise. The run id is recorded only when SO spawned the run.
    ///
    /// A failure creates no chat and records no run id; show it with
    /// [`start_failure_view`].
    pub async fn start(&self, req: ChatStartRequest) -> Result<ChatId, StartFailure> {
        let inner = &self.inner;
        inner
            .ensure_listener(false)
            .await
            .map_err(|e| start_failure_from_so(&e))?;
        let spawned = inner
            .conn
            .spawn(to_spawn_params(&req))
            .await
            .map_err(|e| start_failure_from_so(&e))?;

        let chat_id = inner.next_id("chat");
        let now = Utc::now();
        let mut session = ChatSession::new(chat_id.clone(), req.workspace_path.clone());
        session.started(spawned.run_id.clone(), spawned.state);
        let wants_harness = crate::spawn::resolve_pins(req.harness.as_deref(), None)
            .harness
            .and_then(|h| h.parse().ok());
        let record = ChatRecord {
            id: chat_id.clone(),
            workspace: req.workspace_path.clone(),
            title: chat_title(&req.prompt, wants_harness),
            harness: wants_harness,
            account: req.account.clone(),
            model: None,
            run_id: Some(spawned.run_id.clone()),
            first_message: req.prompt.clone(),
            created_at: now,
            last_activity: now,
            unread: false,
            status: ChatStatus::from_run_state(spawned.state),
        };
        if !req.prompt.trim().is_empty() {
            // The prompt went to SO with the spawn: it is sent.
            session
                .transcript
                .push_user("prompt", &req.prompt, TurnKind::Prompt);
            session.ack("prompt");
        }
        inner
            .store_operation(move |inner| {
                let mut slot = Slot {
                    session,
                    record,
                    limit_checked: false,
                };
                let id = slot.record.id.clone();
                let mut writes = Writes::default();
                writes.record(&mut slot, false);
                writes.turn(&slot, "prompt");
                writes.save(inner, &id);
                inner.lock().insert(id, slot);
            })
            .await
            .map_err(|e| StartFailure {
                message: e.to_string(),
                code: None,
                open_accounts: false,
            })?;
        // Events that arrived before the chat was registered are in SO's view of the run.
        if let Err(e) = inner.resync(&chat_id).await {
            inner.notify(&chat_id, ChangeKind::Warning(e.to_string()));
        }
        let updated = inner
            .update_chat_async(&chat_id, move |slot, writes| {
                slot.record.title = chat_title(&req.prompt, slot.session.header.harness);
                writes.record(slot, false);
                Ok(())
            })
            .await;
        if let Err(e @ ChatError::Store(_)) = updated {
            inner.notify(&chat_id, ChangeKind::Warning(e.to_string()));
        }
        inner.notify(&chat_id, ChangeKind::Started);
        Ok(chat_id)
    }
}

/// `GetRunParams` for a run id.
pub(crate) fn run_params(run: &str) -> GetRunParams {
    GetRunParams {
        run: run.to_string(),
        diff: false,
        diff_stat: false,
        verbose: false,
    }
}
