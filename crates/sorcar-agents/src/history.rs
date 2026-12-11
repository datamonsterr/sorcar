//! Session history list (CHAT-018) over the chat records the service persists.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use so_core::Harness;

use crate::status::ChatStatus;

/// One chat as sorcar records it locally (the transcript itself lives in SO).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatRecord {
    /// sorcar's chat id.
    pub id: String,
    /// Workspace path the chat belongs to.
    pub workspace: String,
    /// Title ([`crate::naming::chat_title`]).
    pub title: String,
    /// Harness the run used.
    pub harness: Option<Harness>,
    /// Account the run used.
    pub account: Option<String>,
    /// Model the run used.
    pub model: Option<String>,
    /// SO run id; `None` when the chat never started.
    pub run_id: Option<String>,
    /// First user message.
    pub first_message: String,
    /// Creation time.
    pub created_at: DateTime<Utc>,
    /// Time of the last message or event.
    pub last_activity: DateTime<Utc>,
    /// Finished in the background and not yet looked at.
    pub unread: bool,
    /// Last known status.
    pub status: ChatStatus,
}

fn same_workspace(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim_end_matches(['/', '\\']).to_string();
    norm(a) == norm(b)
}

/// Lists chats for the history view: only those of `scope` (all when `None`), filtered by a
/// case-insensitive search over title and first message (no filter when empty), newest
/// activity first.
pub fn list_history<'a>(
    records: &'a [ChatRecord],
    scope: Option<&str>,
    search: Option<&str>,
) -> Vec<&'a ChatRecord> {
    let needle = search
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());
    let mut out: Vec<&ChatRecord> = records
        .iter()
        .filter(|r| scope.is_none_or(|w| same_workspace(&r.workspace, w)))
        .filter(|r| {
            needle.as_ref().is_none_or(|n| {
                r.title.to_lowercase().contains(n) || r.first_message.to_lowercase().contains(n)
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.last_activity
            .cmp(&a.last_activity)
            .then_with(|| b.created_at.cmp(&a.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}
