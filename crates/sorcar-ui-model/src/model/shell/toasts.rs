//! Toast deduplication and OS notification policy.
use std::collections::BTreeMap;
/// Visible toast record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    /// Stable identifier reused while a keyed failure remains visible.
    pub id: u64,
    /// Deduplication key.
    pub key: String,
    /// User-facing message.
    pub message: String,
}
/// Toast collection with stable ids for repeated errors.
#[derive(Clone, Debug, Default)]
pub struct Toasts {
    next: u64,
    items: BTreeMap<String, Toast>,
}
impl Toasts {
    /// Reports a failure, reusing a prior toast id for its key.
    pub fn failure(&mut self, key: impl Into<String>, message: impl Into<String>) -> u64 {
        let key = key.into();
        if let Some(t) = self.items.get_mut(&key) {
            t.message = message.into();
            return t.id;
        }
        self.next += 1;
        let id = self.next;
        self.items.insert(
            key.clone(),
            Toast {
                id,
                key,
                message: message.into(),
            },
        );
        id
    }
    /// Removes the failure toast after success.
    pub fn success(&mut self, key: &str) {
        self.items.remove(key);
    }
    /// Current visible toasts.
    pub fn items(&self) -> impl Iterator<Item = &Toast> {
        self.items.values()
    }
}
/// Whether an agent completion should trigger an OS notification.
pub const fn should_post_os_notification(window_focused: bool, workspace_muted: bool) -> bool {
    !window_focused && !workspace_muted
}
