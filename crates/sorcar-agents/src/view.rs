//! `ChatViewModel`: plain data a GPUI view renders (no gpui dependency, by the layering rule).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::accounts::format_reset_duration;
use crate::composer::QueuedCard;
use crate::naming::harness_label;
use crate::session::ChatSession;
use crate::status::ChatStatus;
use crate::tools::ToolState;
use crate::transcript::{Item, Notice, SendState};

/// Chat header (CHAT-001 line 2: harness, account and model are all shown).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderView {
    /// Harness label, for example `Codex`; `Auto` before routing picked one.
    pub harness: String,
    /// Account name, when known.
    pub account: Option<String>,
    /// Model name, when known.
    pub model: Option<String>,
}

/// One rendered transcript row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemView {
    /// A harness request, separate from a worker question.
    Approval {
        /// Opaque handle scoped to the current driver and turn.
        request_id: String,
        /// Description shown to the operator.
        description: String,
        /// Recorded decision, if any.
        allowed: Option<bool>,
    },

    /// A user message with its delivery state.
    User {
        /// Local id.
        id: String,
        /// Text.
        text: String,
        /// `sending`, `sent` or `not_sent`.
        send_state: String,
        /// Error text when not sent.
        error: Option<String>,
        /// Show a Retry button (only for a not-sent message).
        retry: bool,
        /// Show the "not answered" mark (CHAT-006).
        not_answered: bool,
    },
    /// An assistant reply block.
    Assistant {
        /// Id.
        id: String,
        /// Text.
        text: String,
    },
    /// A tool row.
    Tool {
        /// Id.
        id: String,
        /// Row text, for example `Bash`.
        label: String,
        /// Phase verb for plan rows.
        verb: Option<String>,
        /// Running, done or failed.
        state: ToolState,
    },
    /// An account-switch divider naming both accounts.
    Divider {
        /// Text of the divider.
        text: String,
    },
    /// A question, with its choices.
    Question {
        /// Id.
        id: String,
        /// Question text.
        text: String,
        /// Choices to render.
        options: Vec<String>,
        /// Answer once given.
        answer: Option<String>,
    },
    /// A notice line.
    Notice {
        /// Text.
        text: String,
    },
}

/// Composer state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerView {
    /// Draft text.
    pub draft: String,
    /// `Send`, or `Queue` while the agent works.
    pub submit_label: String,
    /// Show the Stop button.
    pub stop_visible: bool,
}

/// An open question for the choice buttons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionView {
    /// Question text.
    pub text: String,
    /// Choices; empty means a free-text answer.
    pub choices: Vec<String>,
}

/// Error banner above the composer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBanner {
    /// Message.
    pub message: String,
    /// Show an "open accounts" link.
    pub open_accounts: bool,
}

/// Everything a chat view renders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatViewModel {
    /// Header.
    pub header: HeaderView,
    /// Status value.
    pub status: ChatStatus,
    /// Transcript rows in order.
    pub items: Vec<ItemView>,
    /// Streaming preview, hidden once the final reply with the same text arrived.
    pub streaming: Option<String>,
    /// Queued cards in submit order.
    pub queued: Vec<QueuedCard>,
    /// Composer.
    pub composer: ComposerView,
    /// Open question, if the agent waits for an answer.
    pub question: Option<QuestionView>,
    /// Error banner.
    pub banner: Option<ErrorBanner>,
}

fn notice_text(n: &Notice, now: DateTime<Utc>) -> String {
    match n {
        Notice::UsageLimit { reset_at } => match reset_at {
            Some(t) => format!(
                "Usage limit reached — resets in {}",
                format_reset_duration((*t - now).num_milliseconds() as f64)
            ),
            None => "Usage limit reached".to_string(),
        },
        Notice::Failed { reason, .. } => match reason {
            Some(r) => format!("Run failed: {r}"),
            None => "Run failed".to_string(),
        },
        Notice::StartFailure(f) => f.message.clone(),
        Notice::Stopped => "Stopped".to_string(),
    }
}

fn item_view(item: &Item, now: DateTime<Utc>) -> ItemView {
    match item {
        Item::User(u) => ItemView::User {
            id: u.id.clone(),
            text: u.text.clone(),
            send_state: match u.send {
                SendState::Sending => "sending",
                SendState::Sent => "sent",
                SendState::NotSent { .. } => "not_sent",
            }
            .to_string(),
            error: match &u.send {
                SendState::NotSent { error } => Some(error.clone()),
                _ => None,
            },
            retry: u.retry_offered(),
            not_answered: u.not_answered,
        },
        Item::Assistant { id, text } => ItemView::Assistant {
            id: id.clone(),
            text: text.clone(),
        },
        Item::Tool(t) => ItemView::Tool {
            id: t.id.clone(),
            label: t.label.text(),
            verb: t.label.verb.clone(),
            state: t.state,
        },
        Item::Failover(f) => ItemView::Divider { text: f.text() },
        Item::Approval {
            request_id,
            description,
            allowed,
        } => ItemView::Approval {
            request_id: request_id.clone(),
            description: description.clone(),
            allowed: *allowed,
        },
        Item::Question(q) => ItemView::Question {
            id: q.id.clone(),
            text: q.text.clone(),
            options: q.options.clone(),
            answer: q.answer.clone(),
        },
        Item::Notice(n) => ItemView::Notice {
            text: notice_text(n, now),
        },
    }
}

fn banner(s: &ChatSession, now: DateTime<Utc>) -> Option<ErrorBanner> {
    if let Some(f) = &s.start_failure {
        return Some(ErrorBanner {
            message: f.message.clone(),
            open_accounts: f.open_accounts,
        });
    }
    if s.status != ChatStatus::Failed {
        return None;
    }
    s.transcript.items.iter().rev().find_map(|i| match i {
        Item::Notice(n @ Notice::UsageLimit { .. }) => Some(ErrorBanner {
            message: notice_text(n, now),
            open_accounts: true,
        }),
        Item::Notice(n @ Notice::Failed { .. }) => Some(ErrorBanner {
            message: notice_text(n, now),
            open_accounts: false,
        }),
        _ => None,
    })
}

impl ChatViewModel {
    /// Builds the view of a session at time `now` (used for reset countdowns).
    pub fn from_session(s: &ChatSession, now: DateTime<Utc>) -> Self {
        let busy = s.status.is_busy();
        Self {
            header: HeaderView {
                harness: harness_label(s.header.harness)
                    .to_string()
                    .replace("Agent", "Auto"),
                account: s.header.account.clone(),
                model: s.header.model.clone(),
            },
            status: s.status,
            items: s
                .transcript
                .items
                .iter()
                .map(|i| item_view(i, now))
                .collect(),
            streaming: s
                .transcript
                .visible_preview(s.status == ChatStatus::Working),
            queued: s.composer.cards().to_vec(),
            composer: ComposerView {
                draft: s.composer.draft.clone(),
                submit_label: if busy { "Queue" } else { "Send" }.to_string(),
                stop_visible: s.status.is_live(),
            },
            question: s
                .transcript
                .open_question()
                .filter(|_| s.status == ChatStatus::Waiting)
                .map(|q| QuestionView {
                    text: q.text.clone(),
                    choices: q.options.clone(),
                }),
            banner: banner(s, now),
        }
    }
}
