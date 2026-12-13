//! The chat transcript: a pure reducer over SO events and local user turns
//! (CHAT-002, 005, 006, 007, 015, 019).
//!
//! Feed SO [`Event`]s in order with [`Transcript::apply_event`]; local actions (a message
//! submitted, SO acknowledged or refused it, Stop pressed) have their own methods. Nothing
//! here does I/O or reads a clock. Applying the same event id twice is a no-op, so a live
//! subscription and a `get_run` replay can overlap.

mod native;

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use so_core::proto::RunView;
use so_core::{ErrorKind, Event, EventType, MessageKind, RunState};

use crate::spawn::StartFailure;
use crate::streaming;
use crate::tools::{ToolLabel, ToolState, tool_label};

/// Delivery state of a user message (CHAT-005).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SendState {
    /// Submitted, SO has not acknowledged it yet.
    Sending,
    /// SO acknowledged it.
    Sent,
    /// SO refused it; retry is offered for this message only.
    NotSent {
        /// The error text SO returned.
        error: String,
    },
}

/// How a user turn reached the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnKind {
    /// The first prompt of the chat.
    Prompt,
    /// A follow-up that resumes a finished run, or a flushed queue batch.
    FollowUp,
    /// A message delivered live to a running agent.
    Steer,
    /// The answer to an agent question (`send_message kind=answer`).
    Answer,
}

/// One user message in the transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserTurn {
    /// Local id (the caller picks it; unique per chat).
    pub id: String,
    /// The message text.
    pub text: String,
    /// How it was sent.
    pub kind: TurnKind,
    /// Delivery state.
    pub send: SendState,
    /// Stop cut the agent off before it answered this steer message (CHAT-006).
    pub not_answered: bool,
}

impl UserTurn {
    /// Retry is offered only for a message that is `NotSent`.
    pub fn retry_offered(&self) -> bool {
        matches!(self.send, SendState::NotSent { .. })
    }
}

/// A user turn as sorcar stored it locally, with the time it was first recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalTurn {
    /// When the turn was submitted.
    pub at: DateTime<Utc>,
    /// The turn with its send state.
    pub turn: UserTurn,
}

/// A tool call row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolRow {
    /// Id of the `tool_call_started` event.
    pub id: String,
    /// Tool name as reported by SO.
    pub name: String,
    /// Row label.
    pub label: ToolLabel,
    /// Running, done or failed.
    pub state: ToolState,
}

/// Divider shown when SO moved the run to another account (CHAT-015).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailoverDivider {
    /// Event id.
    pub id: String,
    /// Account the run left.
    pub from: Option<String>,
    /// Account the run continues on.
    pub to: Option<String>,
    /// Why SO moved the run, when it said.
    pub reason: Option<String>,
}

impl FailoverDivider {
    /// Text of the divider, naming both accounts.
    pub fn text(&self) -> String {
        format!(
            "Switched account: {} → {}",
            self.from.as_deref().unwrap_or("?"),
            self.to.as_deref().unwrap_or("?")
        )
    }
}

/// A question the agent asked the user (CHAT-007).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    /// Id of the `question_asked` event.
    pub id: String,
    /// The question.
    pub text: String,
    /// Choices to render; empty for a free-text question.
    pub options: Vec<String>,
    /// The answer, once given.
    pub answer: Option<String>,
}

/// Notices between messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "notice", rename_all = "snake_case")]
pub enum Notice {
    /// The run ended on a usage limit; `reset_at` is the earliest reset from SO headroom.
    UsageLimit {
        /// Earliest time an account of the harness has headroom again, once known.
        reset_at: Option<DateTime<Utc>>,
    },
    /// The run failed for another reason.
    Failed {
        /// SO's error classification.
        error_kind: Option<ErrorKind>,
        /// SO's reason text.
        reason: Option<String>,
    },
    /// The chat could not start (CHAT-019).
    StartFailure(StartFailure),
    /// The user stopped the turn.
    Stopped,
}

/// One entry of the transcript, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "item", rename_all = "snake_case")]
pub enum Item {
    /// A harness request, separate from a worker question.
    Approval {
        /// Opaque handle scoped to the current driver and turn.
        request_id: String,
        /// Description shown to the operator.
        description: String,
        /// Recorded decision, if any.
        allowed: Option<bool>,
    },

    /// A user message.
    User(UserTurn),
    /// An assistant reply block.
    Assistant {
        /// Event id.
        id: String,
        /// Reply text (SO reports an excerpt of at most 280 characters).
        text: String,
    },
    /// A tool call.
    Tool(ToolRow),
    /// An account switch.
    Failover(FailoverDivider),
    /// A question to the user.
    Question(Question),
    /// A notice.
    Notice(Notice),
}

/// The ordered items of one chat plus the streaming preview and the run state they imply.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcript {
    /// Items in event order.
    pub items: Vec<Item>,
    /// Latest streaming preview text, if any (see [`Transcript::visible_preview`]).
    pub preview: Option<String>,
    /// Last run state seen in events.
    pub run_state: Option<RunState>,
    seen: BTreeSet<String>,
    #[serde(default)]
    preview_item: Option<String>,
}

/// A local turn as it shows after a restart: `Sent` when SO has it, and never `Sending`,
/// because nothing is in flight any more (a send cut off by the restart can be retried).
fn restored_turn(turn: &UserTurn, seen_by_so: bool) -> UserTurn {
    let send = match (&turn.send, seen_by_so) {
        (_, true) => SendState::Sent,
        (SendState::Sending, false) => SendState::NotSent {
            error: "interrupted before SO acknowledged it".into(),
        },
        (other, false) => other.clone(),
    };
    UserTurn {
        send,
        ..turn.clone()
    }
}

fn excerpt(data: &Value) -> Option<String> {
    ["text", "excerpt"]
        .iter()
        .find_map(|k| data.get(k).and_then(Value::as_str))
        .map(String::from)
}

fn opt_string(data: &Value, key: &str) -> Option<String> {
    data.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

impl Transcript {
    /// An empty transcript.
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuilds a transcript from a `get_run` reply: recent events and the messages the user
    /// sent, merged by time (stable for equal times). Agent-to-user messages are skipped
    /// because their events already show them.
    pub fn from_run_view(view: &RunView) -> Self {
        Self::from_run_view_with_local(view, &[])
    }

    /// Like [`Transcript::from_run_view`], merged with sorcar's local record of the user turns
    /// (CHAT-010). SO does not keep the first prompt, and it never saw a message that was not
    /// sent, so those exist only locally. A local turn whose text SO also has as a message from
    /// the user is the same turn (shown once, `Sent`); a local turn still `Sending` that SO has
    /// no trace of was cut off by a restart and becomes `NotSent`.
    pub fn from_run_view_with_local(view: &RunView, local: &[LocalTurn]) -> Self {
        enum Entry<'a> {
            Ev(&'a Event),
            Msg(&'a so_core::proto::MessageView),
            Local(&'a UserTurn, bool),
        }
        let mut claimed = vec![false; local.len()];
        let mut entries: Vec<(DateTime<Utc>, Entry<'_>)> = Vec::new();
        entries.extend(view.recent_events.iter().map(|e| (e.ts, Entry::Ev(e))));
        for m in &view.messages {
            let user_kind = m.from_run.is_none()
                && matches!(
                    m.kind,
                    MessageKind::Answer | MessageKind::Message | MessageKind::Nudge
                );
            let mine = user_kind
                .then(|| {
                    local.iter().enumerate().position(|(i, l)| {
                        !claimed[i] && l.turn.kind != TurnKind::Prompt && l.turn.text == m.body
                    })
                })
                .flatten();
            match mine {
                Some(i) => {
                    claimed[i] = true;
                    entries.push((local[i].at, Entry::Local(&local[i].turn, true)));
                }
                None => entries.push((m.created_at, Entry::Msg(m))),
            }
        }
        for (i, l) in local.iter().enumerate() {
            if !claimed[i] {
                entries.push((l.at, Entry::Local(&l.turn, false)));
            }
        }
        entries.sort_by_key(|(ts, _)| *ts);
        let mut t = Self::new();
        t.run_state = Some(view.state);
        for (_, entry) in entries {
            match entry {
                Entry::Ev(e) => {
                    t.apply_event(e);
                }
                Entry::Local(turn, seen_by_so) => {
                    t.items.push(Item::User(restored_turn(turn, seen_by_so)));
                }
                Entry::Msg(m) => {
                    let from_user = m.from_run.is_none();
                    let kind = match m.kind {
                        MessageKind::Answer => Some(TurnKind::Answer),
                        MessageKind::Message | MessageKind::Nudge => Some(TurnKind::FollowUp),
                        _ => None,
                    };
                    if let (true, Some(kind)) = (from_user, kind) {
                        t.push_user(m.id.clone(), m.body.clone(), kind);
                        t.ack(&m.id);
                    }
                }
            }
        }
        t.run_state = Some(view.state);
        t
    }

    /// A transcript of local turns only: what is left of a chat whose run SO no longer knows
    /// or cannot be reached.
    pub fn from_local_turns(local: &[LocalTurn]) -> Self {
        let mut t = Self::new();
        t.items = local
            .iter()
            .map(|l| Item::User(restored_turn(&l.turn, false)))
            .collect();
        t
    }

    /// Applies one SO event. Returns `false` when the event was already applied.
    pub fn apply_event(&mut self, ev: &Event) -> bool {
        if !self.seen.insert(ev.id.clone()) {
            return false;
        }
        let data = &ev.data;
        match ev.event_type {
            EventType::AssistantDelta
            | EventType::ApprovalRequested
            | EventType::ApprovalResolved
            | EventType::TurnInterrupted
            | EventType::AssistantMessage => self.apply_native(ev),
            EventType::ToolCallStarted => {
                let name = opt_string(data, "name").unwrap_or_else(|| "tool".into());
                self.items.push(Item::Tool(ToolRow {
                    id: ev.id.clone(),
                    label: tool_label(&name, ToolState::Running, data.get("input")),
                    name,
                    state: ToolState::Running,
                }));
            }
            EventType::ToolCallFinished => self.finish_tool(ev),
            EventType::Failover => self.items.push(Item::Failover(FailoverDivider {
                id: ev.id.clone(),
                from: opt_string(data, "from"),
                to: opt_string(data, "to"),
                reason: opt_string(data, "reason"),
            })),
            EventType::QuestionAsked => self.items.push(Item::Question(Question {
                id: ev.id.clone(),
                text: opt_string(data, "question").unwrap_or_default(),
                options: data
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default(),
                answer: None,
            })),
            EventType::QuestionAnswered => {
                let answer = opt_string(data, "answer").unwrap_or_default();
                self.answer_open_question(answer);
            }
            EventType::StateChanged => {
                if let Some(to) = data
                    .get("to")
                    .and_then(|v| serde_json::from_value::<RunState>(v.clone()).ok())
                {
                    self.run_state = Some(to);
                }
            }
            EventType::RunFinished => self.run_finished(data),
            _ => {}
        }
        true
    }

    fn finish_tool(&mut self, ev: &Event) {
        let name = opt_string(&ev.data, "name").unwrap_or_else(|| "tool".into());
        let ok = ev.data.get("ok").and_then(Value::as_bool).unwrap_or(true);
        let state = if ok {
            ToolState::Done
        } else {
            ToolState::Failed
        };
        let running = self.items.iter_mut().find_map(|i| match i {
            Item::Tool(t) if t.state == ToolState::Running && t.name == name => Some(t),
            _ => None,
        });
        if let Some(row) = running {
            row.state = state;
            row.label = tool_label(&row.name, state, None);
        } else {
            self.items.push(Item::Tool(ToolRow {
                id: ev.id.clone(),
                label: tool_label(&name, state, None),
                name,
                state,
            }));
        }
    }

    fn run_finished(&mut self, data: &Value) {
        let status = data
            .get("status")
            .and_then(|v| serde_json::from_value::<RunState>(v.clone()).ok());
        if let Some(s) = status {
            self.run_state = Some(s);
        }
        self.preview = None;
        if status == Some(RunState::Failed) {
            let error_kind = data
                .get("error_kind")
                .and_then(|v| serde_json::from_value::<ErrorKind>(v.clone()).ok());
            let notice = if error_kind == Some(ErrorKind::Quota) {
                Notice::UsageLimit { reset_at: None }
            } else {
                Notice::Failed {
                    error_kind,
                    reason: opt_string(data, "reason"),
                }
            };
            self.items.push(Item::Notice(notice));
        }
    }

    fn answer_open_question(&mut self, answer: String) {
        let open = self.items.iter_mut().rev().find_map(|i| match i {
            Item::Question(q) if q.answer.is_none() => Some(q),
            _ => None,
        });
        if let Some(q) = open {
            q.answer = Some(answer);
        }
    }

    /// The question still waiting for an answer, if any.
    pub fn open_question(&self) -> Option<&Question> {
        self.items.iter().rev().find_map(|i| match i {
            Item::Question(q) if q.answer.is_none() => Some(q),
            _ => None,
        })
    }

    /// Records the answer the user gave locally (before SO confirms with `question_answered`).
    pub fn answer_question(&mut self, answer: &str) {
        self.answer_open_question(answer.to_string());
    }

    /// Adds a user message in the `Sending` state.
    pub fn push_user(&mut self, id: impl Into<String>, text: impl Into<String>, kind: TurnKind) {
        self.items.push(Item::User(UserTurn {
            id: id.into(),
            text: text.into(),
            kind,
            send: SendState::Sending,
            not_answered: false,
        }));
    }

    fn turn_mut(&mut self, id: &str) -> Option<&mut UserTurn> {
        self.items.iter_mut().find_map(|i| match i {
            Item::User(u) if u.id == id => Some(u),
            _ => None,
        })
    }

    /// The user message with this id.
    pub fn turn(&self, id: &str) -> Option<&UserTurn> {
        self.items.iter().find_map(|i| match i {
            Item::User(u) if u.id == id => Some(u),
            _ => None,
        })
    }

    /// SO acknowledged the message: `Sending → Sent`.
    pub fn ack(&mut self, id: &str) {
        if let Some(t) = self.turn_mut(id) {
            t.send = SendState::Sent;
        }
    }

    /// SO returned an error for the message: it becomes `NotSent` with the error text.
    pub fn fail_send(&mut self, id: &str, error: impl Into<String>) {
        if let Some(t) = self.turn_mut(id) {
            t.send = SendState::NotSent {
                error: error.into(),
            };
        }
    }

    /// Retries one `NotSent` message: back to `Sending`. Returns its text, or `None` when the
    /// message is not in the `NotSent` state (retry is offered only for that message).
    pub fn retry(&mut self, id: &str) -> Option<String> {
        let t = self.turn_mut(id)?;
        if !t.retry_offered() {
            return None;
        }
        t.send = SendState::Sending;
        Some(t.text.clone())
    }

    /// Stop was pressed: steer messages the agent never answered are marked "not answered"
    /// (CHAT-006), the preview is dropped and a stop notice is added.
    pub fn mark_stopped(&mut self) {
        let last_reply = self
            .items
            .iter()
            .rposition(|i| {
                matches!(
                    i,
                    Item::Assistant { .. } | Item::Tool(_) | Item::Question(_)
                )
            })
            .map_or(0, |p| p + 1);
        for item in self.items.iter_mut().skip(last_reply) {
            if let Item::User(u) = item
                && u.kind == TurnKind::Steer
                && !u.retry_offered()
            {
                u.not_answered = true;
            }
        }
        self.preview = None;
        self.items.push(Item::Notice(Notice::Stopped));
    }

    /// Records a start failure as a notice (CHAT-019).
    pub fn push_start_failure(&mut self, failure: StartFailure) {
        self.items.push(Item::Notice(Notice::StartFailure(failure)));
    }

    /// Fills the reset time of the last usage-limit notice from SO headroom (CHAT-015).
    pub fn set_usage_limit_reset(&mut self, reset_at: Option<DateTime<Utc>>) {
        for item in self.items.iter_mut().rev() {
            if let Item::Notice(Notice::UsageLimit { reset_at: slot }) = item {
                *slot = reset_at;
                return;
            }
        }
    }

    /// Replaces the streaming preview (`None` clears it).
    pub fn set_preview(&mut self, text: Option<String>) {
        self.preview = text;
    }

    /// The preview to show while `working`: hidden once a reply with the same text (same
    /// prefix, whitespace-insensitive) is in the transcript, so the text appears once
    /// (CHAT-002 line 2; Orca `deriveNativeChatStreamingText`).
    pub fn visible_preview(&self, working: bool) -> Option<String> {
        streaming::derive_streaming_text(&self.items, self.preview.as_deref(), working)
    }
}
