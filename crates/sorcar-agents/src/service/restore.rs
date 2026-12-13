//! Rebuilding chats after a restart from the local record and SO (CHAT-010).

use super::{ChangeKind, ChatError, ChatService, Inner, Slot};
use crate::session::{ChatHeader, ChatSession};
use crate::status::ChatStatus;
use crate::store::StoreError;
use crate::transcript::Transcript;

/// What [`ChatService::restore`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreReport {
    /// Chats loaded from the store.
    pub restored: usize,
    /// Chats whose transcript was rebuilt from SO.
    pub resynced: usize,
    /// Chats whose run SO no longer knows (they keep their local turns).
    pub missing_runs: usize,
    /// SO could not be reached: transcripts hold local turns only until the next resync.
    pub unreachable: bool,
}

impl Inner {
    fn restore_local(&self) -> Result<usize, StoreError> {
        let mut restored = 0;
        for record in self.store.chats()? {
            if self.lock().contains_key(&record.id) {
                continue;
            }
            let local = self.store.turns(&record.id)?;
            let mut session = ChatSession::new(record.id.clone(), record.workspace.clone());
            session.run_id = record.run_id.clone();
            session.header = ChatHeader {
                harness: record.harness,
                account: record.account.clone(),
                model: record.model.clone(),
            };
            session.status = record.status;
            session.transcript = Transcript::from_local_turns(&local);
            for card in self.store.queue(&record.id)? {
                session.composer.queue(card.id, card.text);
            }
            self.lock().insert(
                record.id.clone(),
                Slot {
                    session,
                    record,
                    limit_checked: false,
                },
            );
            restored += 1;
        }
        Ok(restored)
    }
}

impl ChatService {
    /// Loads every chat from the store and rebuilds its transcript from SO's `get_run`
    /// (assistant blocks, tool rows, messages) merged with the local record (the first
    /// prompt, unsent messages, queued cards), in order. Call once at startup. A restored
    /// finished chat resumes the same run when a message is sent to it.
    pub async fn restore(&self) -> Result<RestoreReport, ChatError> {
        let inner = &self.inner;
        let mut report = RestoreReport {
            restored: inner.store_operation(Inner::restore_local).await??,
            ..RestoreReport::default()
        };

        if inner.ensure_listener(false).await.is_err() {
            report.unreachable = true;
            return Ok(report);
        }
        let ids: Vec<String> = inner
            .lock()
            .values()
            .filter(|s| s.session.run_id.is_some())
            .map(|s| s.record.id.clone())
            .collect();
        for id in ids {
            match inner.resync(&id).await {
                Ok(()) => report.resynced += 1,
                Err(ChatError::So(e)) if e.is_not_found() => {
                    report.missing_runs += 1;
                    if let Some(slot) = inner.lock().get_mut(&id)
                        && slot.session.status.is_live()
                    {
                        slot.session.status = ChatStatus::Idle;
                    }
                }
                Err(ChatError::So(e)) if e.is_connection_lost() => report.unreachable = true,
                Err(e) => inner.notify(&id, ChangeKind::Warning(e.to_string())),
            }
            inner.notify(&id, ChangeKind::Restored);
        }
        Ok(report)
    }
}
