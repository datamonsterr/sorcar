//! User actions that talk to the run: send, answer, retry, stop, delete (CHAT-003 to 007,
//! CHAT-012).

use std::sync::Arc;

use so_core::proto::SendMessageParams;

use super::{ChangeKind, ChatError, ChatService, Inner, SendOutcome};
use crate::session::{Effect, Submit};
use crate::status::ChatStatus;

impl Inner {
    /// Delivers one message to SO and records the outcome: `Sending → Sent`, or `NotSent`
    /// with SO's error text. A chat that was not live goes back to its earlier status when the
    /// message was not delivered (nothing runs).
    pub(super) async fn deliver(
        &self,
        chat_id: &str,
        message_id: &str,
        params: SendMessageParams,
        prior: ChatStatus,
    ) -> SendOutcome {
        let result = self.conn.send_message(params).await;
        let outcome = {
            let mut chats = self.lock();
            let Some(slot) = chats.get_mut(chat_id) else {
                return SendOutcome::Ignored;
            };
            let outcome = match result {
                Ok(_) => {
                    slot.session.ack(message_id);
                    SendOutcome::Sent {
                        message_id: message_id.to_string(),
                    }
                }
                Err(e) => {
                    let error = e.to_string();
                    slot.session.send_failed(message_id, &error);
                    if !prior.is_live() && slot.session.status == ChatStatus::Working {
                        slot.session.status = prior;
                    }
                    SendOutcome::NotSent {
                        message_id: message_id.to_string(),
                        error,
                    }
                }
            };
            self.persist_turn(slot, message_id);
            self.persist(slot, true);
            outcome
        };
        self.notify(chat_id, ChangeKind::Updated);
        outcome
    }

    /// Turns a reducer's [`Submit`] into an outcome, delivering when it must be sent.
    async fn submitted(
        &self,
        chat_id: &str,
        submit: Submit,
        prior: ChatStatus,
    ) -> Result<SendOutcome, ChatError> {
        Ok(match submit {
            Submit::Ignored => SendOutcome::Ignored,
            Submit::Command(c) => SendOutcome::Command(c),
            Submit::Refused(m) => SendOutcome::Refused(m),
            Submit::NoRun => return Err(ChatError::NoRun),
            Submit::Queued { card_id } => {
                if let Some(slot) = self.lock().get(chat_id) {
                    self.persist_queue(slot);
                }
                self.notify(chat_id, ChangeKind::Updated);
                SendOutcome::Queued { card_id }
            }
            Submit::Send { message_id, params } => {
                if let Some(slot) = self.lock().get_mut(chat_id) {
                    self.persist_turn(slot, &message_id);
                    self.persist(slot, true);
                }
                self.notify(chat_id, ChangeKind::Updated);
                self.deliver(chat_id, &message_id, params, prior).await
            }
        })
    }

    /// Cancels the run without making the caller wait: SO's `cancel_agent` returns only once
    /// the harness is gone, which can take its whole kill grace (about 5 s), while the chat
    /// is already idle (or deleted). A failure is reported as a warning change.
    fn cancel_in_background(self: &Arc<Self>, chat_id: &str, run: String) {
        let (inner, chat_id) = (self.clone(), chat_id.to_string());
        tokio::spawn(async move {
            if let Err(e) = inner.conn.cancel(&run).await {
                inner.notify(&chat_id, ChangeKind::Warning(format!("cancel failed: {e}")));
            }
        });
    }

    /// Runs the effects a reducer returned.
    pub(super) async fn run_effects(self: &Arc<Self>, chat_id: &str, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::CancelRun { run } => self.cancel_in_background(chat_id, run),
                Effect::SendFollowUp { message_id, params } => {
                    let prior = {
                        let mut chats = self.lock();
                        let Some(slot) = chats.get_mut(chat_id) else {
                            continue;
                        };
                        self.persist_turn(slot, &message_id);
                        self.persist_queue(slot);
                        self.persist(slot, true);
                        ChatStatus::Done
                    };
                    self.notify(chat_id, ChangeKind::Updated);
                    self.deliver(chat_id, &message_id, params, prior).await;
                }
            }
        }
    }
}

impl ChatService {
    /// Submits composer text. While the agent works it is queued (CHAT-004); otherwise it is
    /// sent: to a finished run `send_message` resumes the same native session, to a running
    /// run it is delivered live (CHAT-003); to a run that asked a question it answers it
    /// (CHAT-007). The user turn goes `sending → sent`, or `not_sent` when SO refuses it
    /// (CHAT-005).
    pub async fn send(&self, chat_id: &str, text: &str) -> Result<SendOutcome, ChatError> {
        let inner = &self.inner;
        let id = inner.next_id("u");
        let (submit, prior) = {
            let mut chats = inner.lock();
            let slot = chats
                .get_mut(chat_id)
                .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
            let prior = slot.session.status;
            (slot.session.submit(id, text), prior)
        };
        inner.submitted(chat_id, submit, prior).await
    }

    /// Delivers `text` live to the working run instead of queueing it (CHAT-003 line 2): it
    /// appears in the transcript as a user turn and the agent sees it mid-turn.
    pub async fn steer(&self, chat_id: &str, text: &str) -> Result<SendOutcome, ChatError> {
        let inner = &self.inner;
        let id = inner.next_id("u");
        let (submit, prior) = {
            let mut chats = inner.lock();
            let slot = chats
                .get_mut(chat_id)
                .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
            let prior = slot.session.status;
            (slot.session.steer(id, text), prior)
        };
        inner.submitted(chat_id, submit, prior).await
    }

    /// Answers the question the agent asked (a clicked choice or typed text): SO receives
    /// `send_message` with `kind=answer` and the chat returns to working (CHAT-007).
    pub async fn answer(&self, chat_id: &str, text: &str) -> Result<SendOutcome, ChatError> {
        let inner = &self.inner;
        let id = inner.next_id("a");
        let (submit, prior) = {
            let mut chats = inner.lock();
            let slot = chats
                .get_mut(chat_id)
                .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
            let prior = slot.session.status;
            (slot.session.answer(id, text), prior)
        };
        inner.submitted(chat_id, submit, prior).await
    }

    /// Retries a `not_sent` message (and only that one).
    pub async fn retry(&self, chat_id: &str, message_id: &str) -> Result<SendOutcome, ChatError> {
        let inner = &self.inner;
        let (submit, prior) = {
            let mut chats = inner.lock();
            let slot = chats
                .get_mut(chat_id)
                .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
            let prior = slot.session.status;
            let submit = slot
                .session
                .retry(message_id)
                .ok_or_else(|| ChatError::NotRetryable(message_id.to_string()))?;
            (submit, prior)
        };
        inner.submitted(chat_id, submit, prior).await
    }

    /// Removes a queued card before the turn ends; it is never sent.
    pub fn delete_card(&self, chat_id: &str, card_id: &str) -> Result<bool, ChatError> {
        let inner = &self.inner;
        let mut chats = inner.lock();
        let slot = chats
            .get_mut(chat_id)
            .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
        let removed = slot.session.delete_card(card_id);
        if removed {
            inner.persist_queue(slot);
            inner.notify(chat_id, ChangeKind::Updated);
        }
        Ok(removed)
    }

    /// Stop: the chat is idle at once (well inside 5 s), queued cards stay unsent, and the
    /// run is cancelled with SO's `cancel_agent` in the background (CHAT-006). Returns without
    /// waiting for SO; a failed cancel arrives as [`ChangeKind::Warning`].
    pub async fn stop(&self, chat_id: &str) -> Result<(), ChatError> {
        let inner = &self.inner;
        let effects = {
            let mut chats = inner.lock();
            let slot = chats
                .get_mut(chat_id)
                .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
            let effects = slot.session.stop();
            inner.persist_all_turns(slot);
            inner.persist(slot, true);
            effects
        };
        inner.notify(chat_id, ChangeKind::Updated);
        inner.run_effects(chat_id, effects).await;
        Ok(())
    }

    /// Deletes the chat: queued cards are dropped first, the run is cancelled and the chat
    /// leaves the list (CHAT-012). The cancel runs in the background; a run that cannot be
    /// cancelled (already over, SO down) does not keep the chat.
    pub async fn delete(&self, chat_id: &str) -> Result<(), ChatError> {
        let inner = &self.inner;
        let effects = {
            let mut chats = inner.lock();
            let mut slot = chats
                .remove(chat_id)
                .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
            slot.session.delete()
        };
        {
            let mut focused = inner.focused.lock().unwrap_or_else(|e| e.into_inner());
            if focused.as_deref() == Some(chat_id) {
                *focused = None;
            }
        }
        inner.store.delete_chat(chat_id)?;
        inner.notify(chat_id, ChangeKind::Deleted);
        inner.run_effects(chat_id, effects).await;
        Ok(())
    }
}
