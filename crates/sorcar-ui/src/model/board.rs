//! Window-free state and helpers for the orchestration board view (UI-011).
//!
//! Parsing of runtime replies, request parameters for every board action, and the small
//! predicates the view renders from. Nothing here touches gpui.

use serde_json::{Value, json};
use sorcar_orchestration::board::{BoardBadge, BoardCard, BoardModel};
use sorcar_orchestration::engine::ReviewView;
use sorcar_orchestration::model::{Message, MessageType};

use crate::model::bridge::{BridgeError, RuntimeBridge};

/// Milliseconds between board refreshes while the board is open.
pub const REFRESH_INTERVAL_MS: u64 = 2_000;
/// Most diff lines rendered for one review (the rest is summarised).
pub const MAX_DIFF_LINES: usize = 400;

/// Everything one refresh fetches.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardSnapshot {
    /// The board for the run.
    pub board: BoardModel,
    /// Inbox messages needing the human (open questions, unread escalations).
    pub inbox: Vec<Message>,
}

/// Outcome of a refresh: a snapshot, or why there is none (no run, runtime error).
pub type FetchResult = Result<BoardSnapshot, BridgeError>;

/// Fetches the board and inbox. `run` is `None` to use the runtime's default (latest) run.
pub fn fetch(bridge: &dyn RuntimeBridge, run: Option<&str>) -> FetchResult {
    let board_value = bridge.call("orchestration.board", run_params(run))?;
    let board: BoardModel = decode("board", board_value)?;
    let inbox_value = bridge.call("orchestration.inbox", run_params(Some(&board.run.id)))?;
    let messages: Vec<Message> = decode("inbox", inbox_value)?;
    Ok(BoardSnapshot {
        board,
        inbox: actionable_messages(messages),
    })
}

fn decode<T: serde::de::DeserializeOwned>(what: &str, value: Value) -> Result<T, BridgeError> {
    serde_json::from_value(value)
        .map_err(|e| BridgeError::new(-32603, format!("bad {what} reply: {e}")))
}

fn run_params(run: Option<&str>) -> Value {
    match run {
        Some(run) => json!({ "run": run }),
        None => json!({}),
    }
}

/// Unanswered questions and unread escalations, oldest first.
pub fn actionable_messages(messages: Vec<Message>) -> Vec<Message> {
    let mut out: Vec<Message> = messages
        .into_iter()
        .filter(|m| match m.msg_type {
            MessageType::Question => !m.answered,
            MessageType::Escalation => !m.read,
            _ => false,
        })
        .collect();
    out.sort_by_key(|m| m.seq);
    out
}

/// Whether the card is at SO's review gate (accept/reject/diff apply).
pub fn is_pending_review(card: &BoardCard) -> bool {
    matches!(
        card.display.as_str(),
        "pending_review" | "pending_review_blocked"
    )
}

/// `harness/account` of the card's live worker, when there is one.
pub fn worker_label(card: &BoardCard) -> Option<String> {
    let d = card.live_dispatch.as_ref()?;
    let parts: Vec<&str> = [d.harness.as_deref(), d.account.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Short text for a badge.
pub fn badge_label(badge: &BoardBadge) -> String {
    match badge {
        BoardBadge::QuestionWaiting => "question waiting".to_string(),
        BoardBadge::ReviewPending => "review pending".to_string(),
        BoardBadge::ReviewBlocked { failed_checks } => {
            format!("review blocked: {}", failed_checks.join(", "))
        }
        BoardBadge::Warnings { messages } => format!("warnings: {}", messages.len()),
        BoardBadge::Attempt { attempt, limit } => format!("attempt {attempt}/{limit}"),
    }
}

/// `task_id (status)` text for one dependency.
pub fn dep_label(card_dep: &sorcar_orchestration::board::BoardDep) -> String {
    format!("{} ({})", card_dep.task_id, card_dep.status.as_str())
}

/// Finds a card by task id.
pub fn find_card<'a>(board: &'a BoardModel, task_id: &str) -> Option<&'a BoardCard> {
    board
        .columns
        .iter()
        .flat_map(|c| c.cards.iter())
        .find(|c| c.task_id == task_id)
}

/// Whether reject may be sent: feedback must contain something.
pub fn feedback_is_valid(feedback: &str) -> bool {
    !feedback.trim().is_empty()
}

/// Parameters selecting a card's live dispatch (falling back to the task).
pub fn selector(run: &str, card: &BoardCard) -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    map.insert("run".into(), json!(run));
    match &card.live_dispatch {
        Some(d) => map.insert("dispatch".into(), json!(d.id)),
        None => map.insert("task".into(), json!(card.task_id)),
    };
    map
}

/// Params for `orchestration.review`.
pub fn review_params(run: &str, card: &BoardCard) -> Value {
    Value::Object(selector(run, card))
}

/// Params for `orchestration.accept`; `merge` is true only for "Accept and merge".
pub fn accept_params(run: &str, card: &BoardCard, merge: bool) -> Value {
    let mut map = selector(run, card);
    map.insert("merge".into(), json!(merge));
    Value::Object(map)
}

/// Params for `orchestration.reject`.
pub fn reject_params(run: &str, card: &BoardCard, feedback: &str) -> Value {
    let mut map = selector(run, card);
    map.insert("feedback".into(), json!(feedback.trim()));
    Value::Object(map)
}

/// Params for `orchestration.reply`.
pub fn reply_params(message_id: &str, body: &str) -> Value {
    json!({ "id": message_id, "body": body.trim() })
}

/// Parses a `review` reply.
pub fn parse_review(value: Value) -> Result<ReviewView, BridgeError> {
    decode("review", value)
}

/// One rendered diff line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    /// `+` line.
    Added,
    /// `-` line.
    Removed,
    /// `@@` hunk header.
    Hunk,
    /// File header (`diff --git`, `---`, `+++`, ...).
    Header,
    /// Context line.
    Context,
}

/// Classifies one patch line.
pub fn classify_diff_line(line: &str) -> DiffKind {
    if line.starts_with("diff ")
        || line.starts_with("index ")
        || line.starts_with("+++")
        || line.starts_with("---")
    {
        DiffKind::Header
    } else if line.starts_with("@@") {
        DiffKind::Hunk
    } else if line.starts_with('+') {
        DiffKind::Added
    } else if line.starts_with('-') {
        DiffKind::Removed
    } else {
        DiffKind::Context
    }
}

/// The review's patch lines (capped at [`MAX_DIFF_LINES`]) and how many were cut.
pub fn diff_lines(review: &ReviewView) -> (Vec<(DiffKind, String)>, usize) {
    let all: Vec<&str> = review.files.iter().flat_map(|f| f.patch.lines()).collect();
    let cut = all.len().saturating_sub(MAX_DIFF_LINES);
    let lines = all
        .into_iter()
        .take(MAX_DIFF_LINES)
        .map(|l| (classify_diff_line(l), l.to_string()))
        .collect();
    (lines, cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_011_classifies_diff_lines() {
        assert_eq!(classify_diff_line("+x"), DiffKind::Added);
        assert_eq!(classify_diff_line("-x"), DiffKind::Removed);
        assert_eq!(classify_diff_line("@@ -1 +1 @@"), DiffKind::Hunk);
        assert_eq!(classify_diff_line("+++ b/a"), DiffKind::Header);
        assert_eq!(classify_diff_line(" ctx"), DiffKind::Context);
        assert!(!feedback_is_valid("  \n"));
        assert!(feedback_is_valid("fix it"));
    }
}
