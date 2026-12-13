//! Orchestration board view: renders `sorcar_orchestration::board::BoardModel` (UI-011).
//!
//! All runtime traffic goes through [`crate::model::bridge::RuntimeBridge`] on gpui's
//! background executor; the orchestration module publishes no events, so the board polls.
use std::time::Duration;

use gpui::{
    AppContext as _, AsyncApp, Context, Entity, IntoElement, Render, Task, WeakEntity, Window,
};
use serde_json::Value;
use sorcar_orchestration::engine::ReviewView;

use crate::model::board::{self as model, BoardSnapshot, REFRESH_INTERVAL_MS};
use crate::model::bridge::{BridgeError, SharedBridge};
use crate::views::shell::prompt_input::{InlineTextInput, PromptInputEvent};

mod render;
#[cfg(test)]
mod tests;

/// What the shared text input is currently collecting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputTarget {
    /// Reject feedback for the selected card.
    Reject,
    /// A reply to the inbox question with this message id.
    Reply(String),
}

/// One board tab.
pub struct BoardView {
    pub(crate) bridge: SharedBridge,
    pub(crate) run_id: Option<String>,
    pub(crate) snapshot: Option<BoardSnapshot>,
    /// Why there is no board (no run yet, or a runtime error).
    pub(crate) error: Option<String>,
    /// Result of the last action (shown until the next one).
    pub(crate) notice: Option<String>,
    pub(crate) selected: Option<String>,
    pub(crate) review: Option<ReviewView>,
    pub(crate) input: Entity<InlineTextInput>,
    pub(crate) input_target: Option<InputTarget>,
    _poll: Task<()>,
}

impl BoardView {
    /// A board for `run_id`; `None` follows the runtime's default (latest) run.
    pub fn new(bridge: SharedBridge, run_id: Option<String>, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InlineTextInput::new("board-input", cx));
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        cx.subscribe(
            &input,
            |this, _, event: &PromptInputEvent, cx| match event {
                PromptInputEvent::Submit(_) => this.submit_input(cx),
                PromptInputEvent::Dismiss => this.set_input_target(None, cx),
                PromptInputEvent::Changed(_) => {}
            },
        )
        .detach();
        let poll = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(REFRESH_INTERVAL_MS))
                    .await;
            }
        });
        Self {
            bridge,
            run_id,
            snapshot: None,
            error: None,
            notice: None,
            selected: None,
            review: None,
            input,
            input_target: None,
            _poll: poll,
        }
    }

    /// The latest snapshot, when a run is loaded.
    pub fn snapshot(&self) -> Option<&BoardSnapshot> {
        self.snapshot.as_ref()
    }

    /// The task whose card is open.
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// The loaded review of the open card.
    pub fn review(&self) -> Option<&ReviewView> {
        self.review.as_ref()
    }

    /// Re-fetches the board and inbox in the background.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        let run = self.run_id.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = cx
                .background_executor()
                .spawn(async move { model::fetch(bridge.as_ref(), run.as_deref()) })
                .await;
            this.update(cx, |this, cx| this.apply_fetch(result, cx))
                .ok();
        })
        .detach();
    }

    fn apply_fetch(&mut self, result: model::FetchResult, cx: &mut Context<Self>) {
        match result {
            Ok(snapshot) => {
                self.error = None;
                let still_review = self
                    .selected
                    .as_deref()
                    .and_then(|id| model::find_card(&snapshot.board, id))
                    .is_some_and(model::is_pending_review);
                if !still_review {
                    self.review = None;
                    if self.input_target == Some(InputTarget::Reject) {
                        self.input_target = None;
                    }
                }
                self.snapshot = Some(snapshot);
            }
            Err(e) => {
                self.snapshot = None;
                self.error = Some(e.message);
            }
        }
        cx.notify();
    }

    fn run(&self) -> Option<&str> {
        self.snapshot.as_ref().map(|s| s.board.run.id.as_str())
    }

    fn selected_card(&self) -> Option<sorcar_orchestration::board::BoardCard> {
        let snapshot = self.snapshot.as_ref()?;
        model::find_card(&snapshot.board, self.selected.as_deref()?).cloned()
    }

    /// Opens a card; a card at the review gate loads its diff and offers the review actions.
    pub fn open_card(&mut self, task_id: &str, cx: &mut Context<Self>) {
        self.selected = Some(task_id.to_string());
        self.review = None;
        self.notice = None;
        let Some(card) = self.selected_card() else {
            cx.notify();
            return;
        };
        if !model::is_pending_review(&card) {
            self.set_input_target(None, cx);
            return;
        }
        self.set_input_target(Some(InputTarget::Reject), cx);
        let Some(run) = self.run().map(str::to_string) else {
            return;
        };
        let bridge = self.bridge.clone();
        let params = model::review_params(&run, &card);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    bridge
                        .call("orchestration.review", params)
                        .and_then(model::parse_review)
                })
                .await;
            this.update(cx, |this, cx| {
                // Ignore a stale answer if another card was opened meanwhile.
                if this.selected.as_deref() != Some(card.task_id.as_str()) {
                    return;
                }
                match result {
                    Ok(review) => this.review = Some(review),
                    Err(e) => this.notice = Some(format!("review failed: {}", e.message)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Switches what the shared text input collects (clearing it).
    pub fn set_input_target(&mut self, target: Option<InputTarget>, cx: &mut Context<Self>) {
        let placeholder = match &target {
            Some(InputTarget::Reject) => "Feedback for the worker (required)",
            Some(InputTarget::Reply(_)) => "Your answer",
            None => "",
        };
        self.input.update(cx, |i, cx| i.reset("", placeholder, cx));
        self.input_target = target;
        cx.notify();
    }

    /// The text currently typed into the shared input.
    pub fn input_text(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_string()
    }

    /// Whether Reject may be sent now: reject mode with non-blank feedback.
    pub fn reject_enabled(&self, cx: &gpui::App) -> bool {
        self.input_target == Some(InputTarget::Reject)
            && model::feedback_is_valid(&self.input_text(cx))
    }

    /// Accepts the open card's work; `merge` is true only for "Accept and merge".
    pub fn accept(&mut self, merge: bool, cx: &mut Context<Self>) {
        let (Some(run), Some(card)) = (self.run().map(str::to_string), self.selected_card()) else {
            return;
        };
        if !model::is_pending_review(&card) {
            return;
        }
        let params = model::accept_params(&run, &card, merge);
        let done = if merge {
            "accepted and merged"
        } else {
            "accepted"
        };
        self.act("orchestration.accept", params, done, cx);
    }

    /// Rejects the open card's work with the typed feedback (no-op while it is blank).
    pub fn reject(&mut self, cx: &mut Context<Self>) {
        if !self.reject_enabled(cx) {
            return;
        }
        let (Some(run), Some(card)) = (self.run().map(str::to_string), self.selected_card()) else {
            return;
        };
        let params = model::reject_params(&run, &card, &self.input_text(cx));
        self.act("orchestration.reject", params, "rejected", cx);
    }

    /// Sends the typed text for the current input target.
    pub fn submit_input(&mut self, cx: &mut Context<Self>) {
        match self.input_target.clone() {
            Some(InputTarget::Reject) => self.reject(cx),
            Some(InputTarget::Reply(id)) => self.reply(&id, cx),
            None => {}
        }
    }

    /// Answers inbox question `message_id` with the typed text (no-op while it is blank).
    pub fn reply(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let body = self.input_text(cx);
        if body.trim().is_empty() {
            return;
        }
        let params = model::reply_params(message_id, &body);
        self.act("orchestration.reply", params, "reply sent", cx);
    }

    /// Runs a mutating call in the background, then refreshes the board.
    fn act(
        &mut self,
        method: &'static str,
        params: Value,
        done: &'static str,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: Result<Value, BridgeError> = cx
                .background_executor()
                .spawn(async move { bridge.call(method, params) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        this.notice = Some(done.to_string());
                        this.review = None;
                        this.set_input_target(None, cx);
                    }
                    Err(e) => this.notice = Some(format!("{method} failed: {}", e.message)),
                }
                this.refresh(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for BoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_board(window, cx)
    }
}
