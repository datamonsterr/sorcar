//! Routing SO's live events to chats, and resyncing chats from `get_run` (CHAT-002, 008,
//! 014, 015).

use std::sync::{Arc, Weak};

use chrono::Utc;
use so_core::{Event, EventType, RunState};
use sorcar_so::{SoError, SoEvent};
use tokio::sync::broadcast::{self, error::RecvError};

use super::start::run_params;
use super::{ChangeKind, ChatError, Inner, Slot};
use crate::status::ChatStatus;
use crate::transcript::{Item, Notice};

async fn event_loop(weak: Weak<Inner>, mut rx: broadcast::Receiver<SoEvent>) {
    loop {
        let ev = match rx.recv().await {
            Ok(ev) => ev,
            Err(RecvError::Lagged(dropped)) => SoEvent::Lagged { dropped },
            Err(RecvError::Closed) => return,
        };
        let Some(inner) = weak.upgrade() else { return };
        match ev {
            SoEvent::Run(e) => inner.on_event(e).await,
            SoEvent::Lagged { .. } | SoEvent::Reconnected => {
                inner.resync_matching(ChatStatus::is_live).await;
            }
        }
    }
}

fn has_open_usage_limit(slot: &Slot) -> bool {
    slot.session.status == ChatStatus::Failed
        && slot
            .session
            .transcript
            .items
            .iter()
            .any(|i| matches!(i, Item::Notice(Notice::UsageLimit { reset_at: None })))
}

impl Inner {
    /// Subscribes to SO's events and starts routing them (once). With `resync_live`, chats
    /// that were live while the daemon was out of reach are reloaded from SO.
    pub(super) async fn ensure_listener(
        self: &Arc<Self>,
        resync_live: bool,
    ) -> Result<(), SoError> {
        {
            let mut listener = self.listener.lock().await;
            if listener.as_ref().is_some_and(|h| !h.is_finished()) {
                return Ok(());
            }
            let rx = self.conn.subscribe_events().await?;
            *listener = Some(tokio::spawn(event_loop(Arc::downgrade(self), rx)));
        }
        if resync_live {
            self.resync_matching(ChatStatus::is_live).await;
        }
        Ok(())
    }

    /// Records the end of a turn: unread marking and alert (CHAT-014). Called under the
    /// chats lock.
    fn complete(&self, slot: &mut Slot, state: RunState) -> Vec<ChangeKind> {
        let focused = self
            .focused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_deref()
            == Some(slot.record.id.as_str());
        let c = self
            .notifier
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .on_run_finished(
                &slot.record.id,
                state,
                focused,
                Utc::now().timestamp_millis(),
            );
        let mut out = Vec::new();
        if c.mark_unread {
            slot.record.unread = true;
            out.push(ChangeKind::Unread { unread: true });
        }
        out.push(ChangeKind::Finished {
            status: slot.session.status,
            notify: c.notify,
        });
        out
    }

    /// Applies one SO event to the chat that owns the run (events of other runs are ignored).
    pub(super) async fn on_event(self: &Arc<Self>, ev: Event) {
        let Some(run) = ev.run_id.as_deref() else {
            return;
        };
        let chat_id = self.lock().values().find_map(|slot| {
            (slot.session.run_id.as_deref() == Some(run)).then(|| slot.record.id.clone())
        });
        let Some(chat_id) = chat_id else { return };
        let refresh_header = matches!(
            ev.event_type,
            EventType::Failover | EventType::AttemptStarted | EventType::RouteDecision
        );
        let inner = self.clone();
        let applied = self
            .update_chat_async(&chat_id, move |slot, writes| {
                let was_terminal = slot
                    .session
                    .transcript
                    .run_state
                    .is_some_and(|s| s.is_terminal());
                let effects = slot.session.apply_event(&ev);
                let state = slot.session.transcript.run_state;
                let changes = state
                    .filter(|s| s.is_terminal() && !was_terminal)
                    .map_or_else(Vec::new, |s| inner.complete(slot, s));
                if slot.session.status != ChatStatus::Failed {
                    slot.limit_checked = false;
                }
                let needs_limit = !slot.limit_checked && has_open_usage_limit(slot);
                writes.record(slot, true);
                writes.follow_ups(slot, &effects);
                Ok((effects, changes, needs_limit))
            })
            .await;
        let (effects, changes, needs_limit) = match applied {
            Ok(applied) => applied,
            Err(ChatError::UnknownChat(_)) => return,
            Err(e) => {
                self.notify(&chat_id, ChangeKind::Warning(e.to_string()));
                return;
            }
        };
        if needs_limit {
            self.resolve_usage_limit(&chat_id).await;
        }
        if refresh_header {
            self.refresh_header(&chat_id).await;
        }
        self.run_effects(&chat_id, effects).await;
        self.notify(&chat_id, ChangeKind::Updated);
        for kind in changes {
            self.notify(&chat_id, kind);
        }
    }

    /// Fills the usage-limit notice with the earliest reset from SO headroom (CHAT-015).
    async fn resolve_usage_limit(&self, chat_id: &str) {
        let view = self.conn.list_harnesses(false).await;
        let mut chats = self.lock();
        let Some(slot) = chats.get_mut(chat_id) else {
            return;
        };
        slot.limit_checked = true;
        if let Ok(view) = view {
            slot.session.resolve_usage_limit(&view, Utc::now());
        }
    }

    /// Takes harness, account and model from SO again (routing or failover changed them).
    async fn refresh_header(self: &Arc<Self>, chat_id: &str) {
        let Some(run) = self.run_of(chat_id) else {
            return;
        };
        let Ok(view) = self.conn.get_run(run_params(&run)).await else {
            return;
        };
        let updated = self
            .update_chat_async(chat_id, move |slot, writes| {
                slot.session.header = crate::session::ChatHeader {
                    harness: view.harness,
                    account: view.account,
                    model: view.model,
                };
                writes.record(slot, false);
                Ok(())
            })
            .await;
        if let Err(e @ ChatError::Store(_)) = updated {
            self.notify(chat_id, ChangeKind::Warning(e.to_string()));
        }
    }

    pub(super) fn run_of(&self, chat_id: &str) -> Option<String> {
        self.lock().get(chat_id)?.session.run_id.clone()
    }

    /// Reloads one chat from SO's `get_run` plus the local record. A chat whose turn ended
    /// without an event reaching us finishes now: unread marking, and queued cards flush.
    pub(super) async fn resync(self: &Arc<Self>, chat_id: &str) -> Result<(), ChatError> {
        let Some(run) = self.run_of(chat_id) else {
            return Ok(());
        };
        let view = self.conn.get_run(run_params(&run)).await?;
        let id = chat_id.to_string();
        let result = self
            .store_operation(move |inner| {
                let local = inner.store.turns(&id)?;
                inner.update_chat(&id, |slot, writes| {
                    let before = slot.session.status;
                    slot.session.load_run_with_local(&view, &local);
                    if before == ChatStatus::Idle && slot.session.status == ChatStatus::Cancelled {
                        // The cancel the user asked for.
                        slot.session.status = ChatStatus::Idle;
                    }
                    let mut changes = Vec::new();
                    if before.is_live() && view.state.is_terminal() {
                        changes = inner.complete(slot, view.state);
                    }
                    let effects = slot.session.on_turn_end();
                    writes.record(slot, false);
                    writes.follow_ups(slot, &effects);
                    if has_open_usage_limit(slot) {
                        changes.push(ChangeKind::Updated);
                    }
                    Ok((effects, changes))
                })
            })
            .await?;
        let (effects, changes) = match result {
            Err(ChatError::UnknownChat(_)) => return Ok(()),
            other => other?,
        };
        let limit = {
            let chats = self.lock();
            chats
                .get(chat_id)
                .is_some_and(|s| !s.limit_checked && has_open_usage_limit(s))
        };
        if limit {
            self.resolve_usage_limit(chat_id).await;
        }
        self.run_effects(chat_id, effects).await;
        self.notify(chat_id, ChangeKind::Updated);
        for kind in changes {
            self.notify(chat_id, kind);
        }
        Ok(())
    }

    /// Resyncs every chat with a run whose status satisfies `filter`.
    pub(super) async fn resync_matching(self: &Arc<Self>, filter: impl Fn(ChatStatus) -> bool) {
        let ids: Vec<String> = self
            .lock()
            .values()
            .filter(|s| s.session.run_id.is_some() && filter(s.session.status))
            .map(|s| s.record.id.clone())
            .collect();
        for id in ids {
            if let Err(e) = self.resync(&id).await {
                self.notify(&id, ChangeKind::Warning(format!("resync failed: {e}")));
            }
        }
    }
}
