//! `ChatSession`: the whole headless state of one chat, with pure reducers.
//!
//! The service layer owns a `ChatSession` per chat, feeds it SO events and user actions, and
//! executes the [`Effect`]s and [`Submit`] outcomes the reducers return (send a message, cancel
//! the run). No method here does I/O.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use so_core::proto::{HarnessesView, RunView, SendMessageParams};
use so_core::{Event, EventType, Harness, RunState};

use crate::accounts::earliest_reset_for_harness;
use crate::composer::{
    Composer, SlashCommand, SlashParse, answer_params, message_params, parse_slash,
};
use crate::spawn::StartFailure;
use crate::status::ChatStatus;
use crate::transcript::{LocalTurn, Transcript, TurnKind};

/// Harness, account and model shown in the chat header (CHAT-001 line 2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatHeader {
    /// Harness SO routed to (or the user chose).
    pub harness: Option<Harness>,
    /// Account the run uses.
    pub account: Option<String>,
    /// Model the run uses.
    pub model: Option<String>,
}

/// Something the service must do after a reducer ran.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Cancel (or interrupt) the run: SO `cancel_agent`.
    CancelRun {
        /// The run to cancel.
        run: String,
    },
    /// Send the flushed queue as one follow-up. Report the result with
    /// [`ChatSession::ack`] or [`ChatSession::send_failed`] using `message_id`.
    SendFollowUp {
        /// Local id of the user turn that carries the text.
        message_id: String,
        /// `send_message` params.
        params: SendMessageParams,
    },
}

/// Outcome of submitting composer text.
#[derive(Debug, Clone, PartialEq)]
pub enum Submit {
    /// Empty text; nothing happened.
    Ignored,
    /// A composer command; the service handles it (`/new` starts a new chat, `/compact`
    /// compacts). Nothing is sent to the old run (CHAT-016).
    Command(SlashCommand),
    /// A command was refused (for example `/new extra`).
    Refused(String),
    /// The agent is working: the text is a queued card, not sent (CHAT-004).
    Queued {
        /// Id of the card.
        card_id: String,
    },
    /// Send this message now; report back with [`ChatSession::ack`] /
    /// [`ChatSession::send_failed`].
    Send {
        /// Local id of the user turn.
        message_id: String,
        /// `send_message` params.
        params: SendMessageParams,
    },
    /// The chat has no run yet (still starting); the service starts it instead.
    NoRun,
}

/// All state of one chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSession {
    /// sorcar's chat id.
    pub chat_id: String,
    /// Workspace path the chat belongs to.
    pub workspace: String,
    /// SO run id, once the run was spawned.
    pub run_id: Option<String>,
    /// Header fields.
    pub header: ChatHeader,
    /// Ordered transcript.
    pub transcript: Transcript,
    /// Queue and draft.
    pub composer: Composer,
    /// Current status.
    pub status: ChatStatus,
    /// Start failure to show in the error banner.
    pub start_failure: Option<StartFailure>,
    stopped: bool,
}

impl ChatSession {
    /// A chat that is about to start (no run yet).
    pub fn new(chat_id: impl Into<String>, workspace: impl Into<String>) -> Self {
        Self {
            chat_id: chat_id.into(),
            workspace: workspace.into(),
            run_id: None,
            header: ChatHeader::default(),
            transcript: Transcript::new(),
            composer: Composer::new(),
            status: ChatStatus::Idle,
            start_failure: None,
            stopped: false,
        }
    }

    /// The run was spawned: record its id (never recorded for a failed start).
    pub fn started(&mut self, run_id: impl Into<String>, state: RunState) {
        self.run_id = Some(run_id.into());
        self.start_failure = None;
        self.status = ChatStatus::from_run_state(state);
    }

    /// Spawning failed: show the failure, record no run id (CHAT-019).
    pub fn start_failed(&mut self, failure: StartFailure) {
        self.run_id = None;
        self.transcript.push_start_failure(failure.clone());
        self.start_failure = Some(failure);
        self.status = ChatStatus::Failed;
    }

    /// Takes harness, account, model, state and transcript from a `get_run` reply.
    pub fn load_run(&mut self, view: &RunView) {
        self.load_run_with_local(view, &[]);
    }

    /// [`ChatSession::load_run`], merging sorcar's locally recorded user turns into the
    /// transcript (CHAT-010). A chat the user stopped stays idle when SO reports the run
    /// ended (the cancel the user asked for).
    pub fn load_run_with_local(&mut self, view: &RunView, local: &[LocalTurn]) {
        self.run_id = Some(view.run_id.clone());
        self.header = ChatHeader {
            harness: view.harness,
            account: view.account.clone(),
            model: view.model.clone(),
        };
        self.transcript = Transcript::from_run_view_with_local(view, local);
        if self.stopped && view.state.is_terminal() {
            self.status = ChatStatus::Idle;
        } else {
            self.stopped = false;
            self.status = ChatStatus::from_run_state(view.state);
        }
    }

    /// The turn ended (status `Done`): flushes queued cards as one follow-up. Used after a
    /// resync noticed the end that no event reported.
    pub fn on_turn_end(&mut self) -> Vec<Effect> {
        if self.status == ChatStatus::Done {
            self.flush_queue()
        } else {
            Vec::new()
        }
    }

    /// Applies one SO event and returns what the service must do next. When the turn ends
    /// successfully and cards are queued, they flush as ONE follow-up (CHAT-004).
    pub fn apply_event(&mut self, ev: &Event) -> Vec<Effect> {
        let before = self.transcript.run_state;
        if !self.transcript.apply_event(ev) {
            return Vec::new();
        }
        // SO records a question and the run's wait as separate facts, and does not always
        // emit a `state_changed` for the wait: the question itself puts the chat in waiting.
        match ev.event_type {
            EventType::QuestionAsked if self.status.is_live() => {
                self.status = ChatStatus::Waiting;
                return Vec::new();
            }
            EventType::QuestionAnswered if self.status == ChatStatus::Waiting => {
                self.status = ChatStatus::Working;
                return Vec::new();
            }
            _ => {}
        }
        let after = self.transcript.run_state;
        if after == before {
            return Vec::new();
        }
        let Some(state) = after else {
            return Vec::new();
        };
        if self.stopped {
            // After Stop the run's remaining state changes (a late `running`, then the
            // cancel itself) must not move the chat away from idle. A new message (or a
            // reload from SO) ends this.
            return Vec::new();
        }
        if state == RunState::Running
            && self.status == ChatStatus::Waiting
            && self.transcript.open_question().is_some()
        {
            // A `running` state change that SO emits after the question (the run's own
            // bookkeeping) does not answer it: the chat keeps waiting for the user.
            return Vec::new();
        }
        self.status = ChatStatus::from_run_state(state);
        if state == RunState::Succeeded {
            return self.flush_queue();
        }
        Vec::new()
    }

    fn flush_queue(&mut self) -> Vec<Effect> {
        let (Some(run), Some(batch)) = (self.run_id.clone(), self.composer.take_batch()) else {
            return Vec::new();
        };
        let message_id = format!(
            "queued-{}",
            batch.card_ids.first().map_or("", String::as_str)
        );
        self.transcript
            .push_user(message_id.clone(), batch.text.clone(), TurnKind::FollowUp);
        self.status = ChatStatus::Working;
        vec![Effect::SendFollowUp {
            message_id,
            params: message_params(&run, &batch.text),
        }]
    }

    /// Submits composer text under id `id` (used for the user turn or card).
    pub fn submit(&mut self, id: impl Into<String>, text: &str) -> Submit {
        if text.trim().is_empty() {
            return Submit::Ignored;
        }
        match parse_slash(text) {
            SlashParse::Command(c) => return Submit::Command(c),
            SlashParse::TakesNoArguments(name) => {
                return Submit::Refused(format!("/{name} takes no arguments"));
            }
            SlashParse::Plain => {}
        }
        let id = id.into();
        if self.status.is_busy() {
            self.composer.queue(id.clone(), text);
            return Submit::Queued { card_id: id };
        }
        if self.status == ChatStatus::Waiting && self.transcript.open_question().is_some() {
            return self.answer(id, text);
        }
        let kind = if self.status.is_live() {
            TurnKind::Steer
        } else {
            TurnKind::FollowUp
        };
        self.send_now(id, text, kind)
    }

    /// Delivers `text` live to a working agent instead of queueing it.
    pub fn steer(&mut self, id: impl Into<String>, text: &str) -> Submit {
        if text.trim().is_empty() {
            return Submit::Ignored;
        }
        self.send_now(id.into(), text, TurnKind::Steer)
    }

    /// Answers the open question (a clicked choice or typed text): sends `kind=answer` and the
    /// chat returns to working (CHAT-007).
    pub fn answer(&mut self, id: impl Into<String>, text: &str) -> Submit {
        let Some(run) = self.run_id.clone() else {
            return Submit::NoRun;
        };
        let id = id.into();
        self.transcript.answer_question(text);
        self.transcript
            .push_user(id.clone(), text, TurnKind::Answer);
        self.status = ChatStatus::Working;
        Submit::Send {
            message_id: id,
            params: answer_params(&run, text),
        }
    }

    fn send_now(&mut self, id: String, text: &str, kind: TurnKind) -> Submit {
        let Some(run) = self.run_id.clone() else {
            return Submit::NoRun;
        };
        self.transcript.push_user(id.clone(), text, kind);
        self.stopped = false;
        if !self.status.is_live() {
            self.status = ChatStatus::Working;
        }
        Submit::Send {
            message_id: id,
            params: message_params(&run, text),
        }
    }

    /// SO acknowledged the message.
    pub fn ack(&mut self, message_id: &str) {
        self.transcript.ack(message_id);
    }

    /// SO refused the message: it becomes `NotSent`; retry is offered for it alone (CHAT-005).
    pub fn send_failed(&mut self, message_id: &str, error: &str) {
        self.transcript.fail_send(message_id, error);
    }

    /// Retries a `NotSent` message; `None` when it is not retryable.
    pub fn retry(&mut self, message_id: &str) -> Option<Submit> {
        let run = self.run_id.clone()?;
        let turn = self.transcript.turn(message_id)?;
        let kind = turn.kind;
        let text = self.transcript.retry(message_id)?;
        let params = if kind == TurnKind::Answer {
            answer_params(&run, &text)
        } else {
            message_params(&run, &text)
        };
        Some(Submit::Send {
            message_id: message_id.to_string(),
            params,
        })
    }

    /// Deletes a queued card before the turn ends; it is never sent.
    pub fn delete_card(&mut self, card_id: &str) -> bool {
        self.composer.delete_card(card_id)
    }

    /// Stop was pressed: the chat is idle at once, queued cards stay unsent, steer messages
    /// the agent never answered are marked, and the run is cancelled (CHAT-006).
    pub fn stop(&mut self) -> Vec<Effect> {
        if !self.status.is_live() {
            return Vec::new();
        }
        self.transcript.mark_stopped();
        self.status = ChatStatus::Idle;
        self.stopped = true;
        self.run_id
            .clone()
            .map(|run| vec![Effect::CancelRun { run }])
            .unwrap_or_default()
    }

    /// Deleting the chat: queued cards are dropped first, then the run is cancelled (CHAT-012).
    pub fn delete(&mut self) -> Vec<Effect> {
        self.composer.clear();
        self.run_id
            .clone()
            .map(|run| vec![Effect::CancelRun { run }])
            .unwrap_or_default()
    }

    /// Fills the usage-limit notice with the earliest reset among the harness's accounts
    /// (CHAT-015 line 2).
    pub fn resolve_usage_limit(&mut self, harnesses: &HarnessesView, now: DateTime<Utc>) {
        if let Some(h) = self.header.harness {
            self.transcript
                .set_usage_limit_reset(earliest_reset_for_harness(harnesses, h, now));
        }
    }
}
