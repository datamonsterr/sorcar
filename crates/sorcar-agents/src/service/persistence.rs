//! Ordered local updates shared by the async service and its synchronous entry points.

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};

use super::{ChangeKind, ChatError, Inner, Slot};
use crate::composer::QueuedCard;
use crate::history::ChatRecord;
use crate::session::Effect;
use crate::store::{ChatStore, StoreError};
use crate::transcript::{Item, UserTurn};

#[derive(Default)]
pub(super) struct Persistence {
    // Preserve the order in which async calls reach the store, even if blocking workers
    // would be scheduled out of order. The worker owns this guard until the batch finishes.
    order: Arc<tokio::sync::Mutex<()>>,
    // Synchronous callers can use the same update logic, even without a Tokio runtime.
    serial: Mutex<()>,
}

impl Inner {
    pub(super) async fn store_operation<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> T + Send + 'static,
    ) -> Result<T, StoreError> {
        let order = self.persistence.order.clone().lock_owned().await;
        let inner = self.clone();
        self.store
            .call(move |_| {
                let _order = order;
                Ok(inner.store_operation_sync(work))
            })
            .await
    }

    pub(super) fn store_operation_sync<T>(&self, work: impl FnOnce(&Self) -> T) -> T {
        let _serial = self
            .persistence
            .serial
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        work(self)
    }

    /// Changes one slot and writes its snapshots in order. Call with the persistence
    /// guard held, so a later edit or delete cannot overtake these writes.
    pub(super) fn update_chat<T>(
        &self,
        chat_id: &str,
        edit: impl FnOnce(&mut Slot, &mut Writes) -> Result<T, ChatError>,
    ) -> Result<T, ChatError> {
        let mut writes = Writes::default();
        let value = {
            let mut chats = self.lock();
            let slot = chats
                .get_mut(chat_id)
                .ok_or_else(|| ChatError::UnknownChat(chat_id.to_string()))?;
            edit(slot, &mut writes)?
        };
        writes.save(self, chat_id);
        Ok(value)
    }

    pub(super) async fn update_chat_async<T: Send + 'static>(
        self: &Arc<Self>,
        chat_id: &str,
        edit: impl FnOnce(&mut Slot, &mut Writes) -> Result<T, ChatError> + Send + 'static,
    ) -> Result<T, ChatError> {
        let chat_id = chat_id.to_string();
        self.store_operation(move |inner| inner.update_chat(&chat_id, edit))
            .await?
    }
}

enum Write {
    Chat(ChatRecord),
    Turn(UserTurn, DateTime<Utc>),
    Queue(Vec<QueuedCard>),
}

/// Snapshots captured under the chats lock and saved after releasing it.
#[derive(Default)]
pub(super) struct Writes(Vec<Write>);

impl Writes {
    pub(super) fn record(&mut self, slot: &mut Slot, touch: bool) {
        let r = &mut slot.record;
        r.run_id = slot.session.run_id.clone();
        r.harness = slot.session.header.harness;
        r.account = slot.session.header.account.clone();
        r.model = slot.session.header.model.clone();
        r.status = slot.session.status;
        if touch {
            r.last_activity = Utc::now();
        }
        self.0.push(Write::Chat(r.clone()));
    }

    pub(super) fn turn(&mut self, slot: &Slot, turn_id: &str) {
        if let Some(turn) = slot.session.transcript.turn(turn_id) {
            self.0.push(Write::Turn(turn.clone(), Utc::now()));
        }
    }

    pub(super) fn all_turns(&mut self, slot: &Slot) {
        for item in &slot.session.transcript.items {
            if let Item::User(turn) = item {
                self.0.push(Write::Turn(turn.clone(), Utc::now()));
            }
        }
    }

    pub(super) fn queue(&mut self, slot: &Slot) {
        self.0
            .push(Write::Queue(slot.session.composer.cards().to_vec()));
    }

    /// A completion that flushed the queue records the new turn before clearing the
    /// durable queue. Include these writes in the same ordered update as the completion.
    pub(super) fn follow_ups(&mut self, slot: &mut Slot, effects: &[Effect]) {
        for effect in effects {
            if let Effect::SendFollowUp { message_id, .. } = effect {
                self.turn(slot, message_id);
                self.queue(slot);
                self.record(slot, true);
            }
        }
    }

    pub(super) fn save(self, inner: &Inner, chat_id: &str) {
        for write in self.0 {
            if let Err(error) = write.save(&inner.store, chat_id) {
                inner.notify(chat_id, ChangeKind::Warning(error.to_string()));
            }
        }
    }
}

impl Write {
    fn save(self, store: &ChatStore, chat_id: &str) -> Result<(), StoreError> {
        match self {
            Self::Chat(record) => store.save_chat(&record),
            Self::Turn(turn, at) => store.save_turn(chat_id, &turn, at),
            Self::Queue(cards) => store.set_queue(chat_id, &cards),
        }
    }
}
