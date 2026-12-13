//! User actions that talk to the run: send, answer, retry, stop, delete (CHAT-003 to 007,
//! CHAT-012).

use std::sync::Arc;

use so_core::proto::SendMessageParams;

use super::{ChangeKind, ChatError, ChatService, Inner, SendOutcome};
use crate::session::{ChatSession, Effect, Submit};
use crate::status::ChatStatus;

impl Inner {
    /// Delivers one message to SO and records the outcome: `Sending → Sent`, or `NotSent`
    /// with SO's error text. A chat that was not live goes back to its earlier status when the
    /// message was not delivered (nothing runs).
    pub(super) async fn deliver(
        self: &Arc<Self>,
        chat_id: &str,
        message_id: &str,
        params: SendMessageParams,
        prior: ChatStatus,
    ) -> Result<SendOutcome, ChatError> {
        if !self.lock().contains_key(chat_id) {
            return Ok(SendOutcome::Ignored);
        }
        let result = self.conn.send_message(params).await;
        let message_id = message_id.to_string();
        let outcome = self
            .update_chat_async(chat_id, move |slot, writes| {
                let outcome = match result {
                    Ok(_) => {
                        slot.session.ack(&message_id);
                        SendOutcome::Sent {
                            message_id: message_id.clone(),
                        }
                    }
                    Err(e) => {
                        let error = e.to_string();
                        slot.session.send_failed(&message_id, &error);
                        if !prior.is_live() && slot.session.status == ChatStatus::Working {
                            slot.session.status = prior;
                        }
                        SendOutcome::NotSent {
                            message_id: message_id.clone(),
                            error,
                        }
                    }
                };
                writes.turn(slot, &message_id);
                writes.record(slot, true);
                Ok(outcome)
            })
            .await;
        let outcome = match outcome {
            Err(ChatError::UnknownChat(_)) => return Ok(SendOutcome::Ignored),
            other => other?,
        };
        self.notify(chat_id, ChangeKind::Updated);
        Ok(outcome)
    }

    /// Applies a composer action and persists it before sending any message to SO.
    async fn submit(
        self: &Arc<Self>,
        chat_id: &str,
        action: impl FnOnce(&mut ChatSession) -> Result<Submit, ChatError> + Send + 'static,
    ) -> Result<SendOutcome, ChatError> {
        let (submit, prior) = self
            .update_chat_async(chat_id, move |slot, writes| {
                let prior = slot.session.status;
                let submit = action(&mut slot.session)?;
                match &submit {
                    Submit::Queued { .. } => writes.queue(slot),
                    Submit::Send { message_id, .. } => {
                        writes.turn(slot, message_id);
                        writes.record(slot, true);
                    }
                    _ => {}
                }
                Ok((submit, prior))
            })
            .await?;
        Ok(match submit {
            Submit::Ignored => SendOutcome::Ignored,
            Submit::Command(c) => SendOutcome::Command(c),
            Submit::Refused(m) => SendOutcome::Refused(m),
            Submit::NoRun => return Err(ChatError::NoRun),
            Submit::Queued { card_id } => {
                self.notify(chat_id, ChangeKind::Updated);
                SendOutcome::Queued { card_id }
            }
            Submit::Send { message_id, params } => {
                self.notify(chat_id, ChangeKind::Updated);
                self.deliver(chat_id, &message_id, params, prior).await?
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
                    self.notify(chat_id, ChangeKind::Updated);
                    if let Err(e) = self
                        .deliver(chat_id, &message_id, params, ChatStatus::Done)
                        .await
                    {
                        self.notify(chat_id, ChangeKind::Warning(e.to_string()));
                    }
                }
            }
        }
    }

    fn remove_card(&self, chat_id: &str, card_id: &str) -> Result<bool, ChatError> {
        let removed = self.update_chat(chat_id, |slot, writes| {
            let removed = slot.session.delete_card(card_id);
            if removed {
                writes.queue(slot);
            }
            Ok(removed)
        })?;
        if removed {
            self.notify(chat_id, ChangeKind::Updated);
        }
        Ok(removed)
    }
}

impl ChatService {
    /// Resolve one native request through the driver owning the chat.
    pub async fn decide(
        &self,
        chat_id: &str,
        request_id: String,
        allow: bool,
    ) -> Result<(), ChatError> {
        let run = self.run_id(chat_id)?.ok_or(ChatError::NoRun)?;
        self.inner
            .conn
            .native_control(so_core::proto::NativeControl::Decide {
                run,
                request_id,
                allow,
            })
            .await?;
        Ok(())
    }

    /// Submits composer text. While the agent works it is queued (CHAT-004); otherwise it is
    /// sent: to a finished run `send_message` resumes the same native session, to a running
    /// run it is delivered live (CHAT-003); to a run that asked a question it answers it
    /// (CHAT-007). The user turn goes `sending → sent`, or `not_sent` when SO refuses it
    /// (CHAT-005).
    pub async fn send(&self, chat_id: &str, text: &str) -> Result<SendOutcome, ChatError> {
        let text = text.to_string();
        let inner = &self.inner;
        let id = inner.next_id("u");
        inner
            .submit(chat_id, move |session| Ok(session.submit(id, &text)))
            .await
    }

    /// Delivers `text` live to the working run instead of queueing it (CHAT-003 line 2): it
    /// appears in the transcript as a user turn and the agent sees it mid-turn.
    pub async fn steer(&self, chat_id: &str, text: &str) -> Result<SendOutcome, ChatError> {
        let text = text.to_string();
        let inner = &self.inner;
        let id = inner.next_id("u");
        inner
            .submit(chat_id, move |session| Ok(session.steer(id, &text)))
            .await
    }

    /// Answers the question the agent asked (a clicked choice or typed text): SO receives
    /// `send_message` with `kind=answer` and the chat returns to working (CHAT-007).
    pub async fn answer(&self, chat_id: &str, text: &str) -> Result<SendOutcome, ChatError> {
        let text = text.to_string();
        let inner = &self.inner;
        let id = inner.next_id("a");
        inner
            .submit(chat_id, move |session| Ok(session.answer(id, &text)))
            .await
    }

    /// Retries a `not_sent` message (and only that one).
    pub async fn retry(&self, chat_id: &str, message_id: &str) -> Result<SendOutcome, ChatError> {
        let message_id = message_id.to_string();
        self.inner
            .submit(chat_id, move |session| {
                session
                    .retry(&message_id)
                    .ok_or(ChatError::NotRetryable(message_id))
            })
            .await
    }

    /// Removes a queued card before the turn ends; it is never sent.
    pub fn delete_card(&self, chat_id: &str, card_id: &str) -> Result<bool, ChatError> {
        self.inner
            .store_operation_sync(|inner| inner.remove_card(chat_id, card_id))
    }

    /// Off-thread counterpart of [`Self::delete_card`].
    pub async fn delete_card_async(&self, chat_id: &str, card_id: &str) -> Result<bool, ChatError> {
        let (chat_id, card_id) = (chat_id.to_string(), card_id.to_string());
        self.inner
            .store_operation(move |inner| inner.remove_card(&chat_id, &card_id))
            .await?
    }

    /// Interrupt a live Codex turn. Its driver reports the outcome on the event stream.
    /// Other harnesses retain their historical stop behavior.
    pub async fn stop(&self, chat_id: &str) -> Result<(), ChatError> {
        let inner = &self.inner;
        let native_run = inner.lock().get(chat_id).and_then(|slot| {
            let s = &slot.session;
            if s.status.is_live() && s.header.harness == Some(so_core::Harness::Codex) {
                s.run_id.clone()
            } else {
                None
            }
        });
        if let Some(run) = native_run {
            inner
                .conn
                .native_control(so_core::proto::NativeControl::Interrupt { run })
                .await?;
            return Ok(());
        }
        let effects = inner
            .update_chat_async(chat_id, |slot, writes| {
                let effects = slot.session.stop();
                writes.all_turns(slot);
                writes.record(slot, true);
                Ok(effects)
            })
            .await?;
        inner.notify(chat_id, ChangeKind::Updated);
        inner.run_effects(chat_id, effects).await;
        Ok(())
    }

    /// Deletes the chat: queued cards are dropped first, the run is cancelled and the chat
    /// leaves the list (CHAT-012). The cancel runs in the background; a run that cannot be
    /// cancelled (already over, SO down) does not keep the chat.
    pub async fn delete(&self, chat_id: &str) -> Result<(), ChatError> {
        let inner = &self.inner;
        let id = chat_id.to_string();
        let effects = inner
            .store_operation(move |inner| {
                if !inner.lock().contains_key(&id) {
                    return Err(ChatError::UnknownChat(id));
                }
                inner.store.delete_chat(&id)?;
                let mut slot = inner
                    .lock()
                    .remove(&id)
                    .ok_or_else(|| ChatError::UnknownChat(id.clone()))?;
                let mut focused = inner.focused.lock().unwrap_or_else(|e| e.into_inner());
                if focused.as_deref() == Some(&id) {
                    *focused = None;
                }
                Ok(slot.session.delete())
            })
            .await??;
        inner.notify(chat_id, ChangeKind::Deleted);
        inner.run_effects(chat_id, effects).await;
        Ok(())
    }
}
