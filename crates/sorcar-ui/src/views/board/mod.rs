//! Orchestration board view: renders `sorcar_orchestration::board::BoardModel` (UI-011).
//!
//! All runtime traffic goes through [`crate::model::bridge::RuntimeBridge`] on gpui's
//! background executor; the orchestration module publishes no events, so the board polls.
use std::collections::BTreeSet;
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
    /// Objective for a new orchestration run.
    CreateObjective,
    /// Title/spec for a new task.
    CreateTask,
    /// Reject feedback for the selected card.
    Reject,
    /// A reply to the inbox question with this message id.
    Reply(String),
}

/// One board tab.
pub struct BoardView {
    workspace: Option<std::path::PathBuf>,
    pub(crate) bridge: SharedBridge,
    pub(crate) run_id: Option<String>,
    pub(crate) snapshot: Option<BoardSnapshot>,
    /// Why there is no board (no run yet, or a runtime error).
    pub(crate) error: Option<String>,
    /// Result of the last action (shown until the next one).
    pub(crate) notice: Option<String>,
    pub(crate) selected: Option<String>,
    pub(crate) selected_dependencies: Vec<String>,
    machines: Vec<String>,
    machine: Option<String>,
    pub(crate) dispatch_task: Option<String>,
    pub(crate) dispatch_harness: Option<String>,
    pub(crate) dispatching: bool,
    /// Tasks dispatched in this view, retained across refreshes to guard stale snapshots.
    pub(crate) dispatched_tasks: BTreeSet<String>,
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
            workspace: None,
            bridge,
            run_id,
            snapshot: None,
            error: None,
            notice: None,
            selected: None,
            selected_dependencies: Vec::new(),
            machines: Vec::new(),
            machine: None,
            dispatch_task: None,
            dispatch_harness: None,
            dispatching: false,
            dispatched_tasks: BTreeSet::new(),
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
            Some(InputTarget::CreateObjective) => "What should this orchestration achieve?",
            Some(InputTarget::CreateTask) => "Task title and brief",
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
            Some(InputTarget::CreateObjective) => self.create_objective(cx),
            Some(InputTarget::CreateTask) => self.create_task(cx),
            Some(InputTarget::Reject) => self.reject(cx),
            Some(InputTarget::Reply(id)) => self.reply(&id, cx),
            None => {}
        }
    }

    /// Starts collecting an objective before creating the orchestration run.
    pub fn new_orchestration(&mut self, cx: &mut Context<Self>) {
        self.set_input_target(Some(InputTarget::CreateObjective), cx);
    }

    /// Opens the task form for the current run.
    pub fn add_task(&mut self, cx: &mut Context<Self>) {
        self.selected_dependencies.clear();
        self.set_input_target(Some(InputTarget::CreateTask), cx);
    }

    /// Root new worker worktrees in the project that opened this board.
    pub fn in_workspace(mut self, path: std::path::PathBuf) -> Self {
        self.workspace = Some(path);
        self
    }

    /// Creates a run through the orchestration RPC and opens its Board snapshot.
    pub fn create_objective(&mut self, cx: &mut Context<Self>) {
        let objective = self.input_text(cx).trim().to_string();
        if objective.is_empty() || self.run_id.is_some() {
            return;
        }
        let mut params = serde_json::json!({ "objective": objective });
        if let Some(path) = &self.workspace {
            params["cwd"] = serde_json::json!(path);
        }
        let bridge = self.bridge.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = cx
                .background_executor()
                .spawn(async move { bridge.call("orchestration.run-create", params) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(run) => {
                    this.run_id = run.get("id").and_then(Value::as_str).map(str::to_string);
                    this.set_input_target(None, cx);
                    if this.run_id.is_some() {
                        this.refresh(cx);
                    } else {
                        this.error = Some("run-create returned no run id".into());
                    }
                }
                Err(e) => this.error = Some(format!("run-create failed: {}", e.message)),
            })
            .ok(); // ignore: the Board can close while run creation is in flight.
        })
        .detach();
    }

    /// Creates a task with selected dependency ids through the orchestration RPC.
    pub fn create_task(&mut self, cx: &mut Context<Self>) {
        let (Some(run), title) = (
            self.run().map(str::to_string),
            self.input_text(cx).trim().to_string(),
        ) else {
            return;
        };
        if title.is_empty() {
            return;
        }
        let deps =
            serde_json::to_string(&self.selected_dependencies).unwrap_or_else(|_| "[]".into());
        let bridge = self.bridge.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    bridge.call(
                        "orchestration.task-create",
                        serde_json::json!({
                            "run": run, "spec": title, "title": title, "deps": deps
                        }),
                    )
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(_) => {
                    this.notice = Some("task added".into());
                    this.set_input_target(None, cx);
                    this.refresh(cx);
                }
                Err(e) => this.notice = Some(format!("task-create failed: {}", e.message)),
            })
            .ok(); // ignore: the Board can close while the task is saved.
        })
        .detach();
    }

    /// Adds/removes an existing task from the task form's dependency list.
    pub fn toggle_dependency(&mut self, task_id: &str, cx: &mut Context<Self>) {
        if self.selected_dependencies.iter().any(|id| id == task_id) {
            self.selected_dependencies.retain(|id| id != task_id);
        } else {
            self.selected_dependencies.push(task_id.to_string());
        }
        cx.notify();
    }

    /// Opens harness selection only for a currently ready, undispatched task.
    pub fn choose_dispatch(&mut self, task_id: &str, cx: &mut Context<Self>) {
        let eligible = self
            .snapshot
            .as_ref()
            .and_then(|s| model::find_card(&s.board, task_id))
            .is_some_and(|card| card.display == "ready" && card.live_dispatch.is_none());
        if eligible && !self.dispatched_tasks.contains(task_id) {
            self.machine = None;
            self.machines.clear();
            let bridge = self.bridge.clone();
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let Ok(rows) = cx
                    .background_executor()
                    .spawn(async move { bridge.call("settings.machines", serde_json::json!({})) })
                    .await
                else {
                    return;
                };
                this.update(cx, |s, cx| {
                    s.machines = rows
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|r| r["enabled"] != false && r["status"] != "unreachable")
                        .filter_map(|r| r["name"].as_str().map(str::to_owned))
                        .collect();
                    cx.notify();
                })
                .ok(); // ignore: board closed
            })
            .detach();
            self.dispatch_task = Some(task_id.to_string());
            self.dispatch_harness = None;
            cx.notify();
        }
    }

    /// Selects a harness for the pending dispatch confirmation.
    pub fn select_dispatch_harness(&mut self, harness: &str, cx: &mut Context<Self>) {
        if self.dispatch_task.is_some() && matches!(harness, "codex" | "claude") {
            self.dispatch_harness = Some(harness.to_string());
            cx.notify();
        }
    }

    /// Confirms a selected worker dispatch. The in-flight guard prevents double clicks.
    pub fn confirm_dispatch(&mut self, cx: &mut Context<Self>) {
        if self.dispatching {
            return;
        }
        let (Some(run), Some(task), Some(harness)) = (
            self.run().map(str::to_string),
            self.dispatch_task.clone(),
            self.dispatch_harness.clone(),
        ) else {
            return;
        };
        let eligible = self
            .snapshot
            .as_ref()
            .and_then(|s| model::find_card(&s.board, &task))
            .is_some_and(|card| card.display == "ready" && card.live_dispatch.is_none());
        if !eligible || self.dispatched_tasks.contains(&task) {
            self.dispatch_task = None;
            self.dispatch_harness = None;
            return;
        }
        self.dispatching = true;
        let bridge = self.bridge.clone();
        let mut params = serde_json::json!({"run":run,"task":task,"harness":harness});
        if let Some(name) = &self.machine {
            params["machine"] = serde_json::json!(name);
        }
        let dispatched_task = task;
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = cx
                .background_executor()
                .spawn(async move { bridge.call("orchestration.worker-start", params) })
                .await;
            this.update(cx, |this, cx| {
                this.dispatching = false;
                match result {
                    Ok(_) => {
                        this.notice = Some("worker dispatched".into());
                        this.dispatched_tasks.insert(dispatched_task);
                        this.dispatch_task = None;
                        this.dispatch_harness = None;
                        this.refresh(cx);
                    }
                    Err(e) => this.notice = Some(format!("worker-start failed: {}", e.message)),
                }
                cx.notify();
            })
            .ok(); // ignore: a closed Board has no dispatch notice to update.
        })
        .detach();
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
