//! Unread marking and notification burst cooldown (CHAT-014).
//!
//! The cooldown is ported from Orca's `notification-burst-cooldown.ts`
//! (`reserveNotificationCooldown`, `isNotificationCooldownActive`): a key that fired within
//! 5000 ms on either side of its held stamp is suppressed, so out-of-order stamps still
//! collapse and a clock that steps back past the window releases the key.

use serde::{Deserialize, Serialize};
use so_core::RunState;

/// Alerts for the same chat closer than this are collapsed.
pub const NOTIFICATION_COOLDOWN_MS: i64 = 5000;
const MAX_RECENT_KEYS: usize = 50;

/// True while a key stamped at `last_sent_at` blocks an alert at `now`.
pub fn is_cooldown_active(last_sent_at: Option<i64>, now_ms: i64) -> bool {
    last_sent_at.is_some_and(|t| (now_ms - t).abs() < NOTIFICATION_COOLDOWN_MS)
}

/// Recently fired alert keys with their stamps (oldest first).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cooldown {
    recent: Vec<(String, i64)>,
}

impl Cooldown {
    /// An empty cooldown table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reserves an alert for `key` at `now_ms`. Returns `true` when it may fire; `false`
    /// when it falls inside the cooldown of an earlier alert (the held stamp is unchanged).
    pub fn reserve(&mut self, key: &str, now_ms: i64) -> bool {
        let last = self.recent.iter().find(|(k, _)| k == key).map(|(_, t)| *t);
        if is_cooldown_active(last, now_ms) {
            return false;
        }
        self.recent.retain(|(k, _)| k != key);
        self.recent.push((key.to_string(), now_ms));
        if self.recent.len() > MAX_RECENT_KEYS {
            self.recent
                .retain(|(_, t)| is_cooldown_active(Some(*t), now_ms));
            while self.recent.len() > MAX_RECENT_KEYS {
                self.recent.remove(0);
            }
        }
        true
    }
}

/// What to do when a chat's run finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Completion {
    /// Mark the chat and its workspace unread.
    pub mark_unread: bool,
    /// Raise a completion alert (subject to the cooldown).
    pub notify: bool,
}

/// Unread rules: a run that succeeds while its chat is not focused marks the chat and its
/// workspace unread and alerts. A run that fails or is cancelled is not "done": it marks
/// nothing unread as done and the chat shows `failed` / `cancelled` instead. A focused chat is
/// never marked.
pub fn completion_for(state: RunState, focused: bool) -> Completion {
    let done_in_background = state == RunState::Succeeded && !focused;
    Completion {
        mark_unread: done_in_background,
        notify: done_in_background,
    }
}

/// Completion decisions with per-chat dedupe.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notifier {
    cooldown: Cooldown,
}

impl Notifier {
    /// A fresh notifier.
    pub fn new() -> Self {
        Self::default()
    }

    /// Decides for a finished run at `now_ms`: unread marking is never deduplicated, the alert
    /// is, per chat, with a 5000 ms cooldown.
    pub fn on_run_finished(
        &mut self,
        chat_id: &str,
        state: RunState,
        focused: bool,
        now_ms: i64,
    ) -> Completion {
        let mut c = completion_for(state, focused);
        if c.notify
            && !self
                .cooldown
                .reserve(&format!("completion:{chat_id}"), now_ms)
        {
            c.notify = false;
        }
        c
    }
}
