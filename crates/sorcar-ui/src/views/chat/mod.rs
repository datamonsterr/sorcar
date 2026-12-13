//! Agent chat view: renders `sorcar_agents::view::ChatViewModel` from the runtime's `chat.*` methods.
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gpui::{
    AppContext as _, AsyncApp, Context, Entity, EventEmitter, Subscription, Task, WeakEntity,
};
use serde_json::{Value, json};
use sorcar_agents::view::{ChatViewModel, ErrorBanner};

use crate::model::bridge::{BridgeError, SharedBridge};
use crate::model::chat::{
    Catalog, ChatListEntry, Picker, UNAVAILABLE_CODE, event_affects, event_affects_list,
    parse_chat_list,
};
use crate::views::shell::prompt_input::{InlineTextInput, PromptInputEvent};

mod render;
#[cfg(test)]
mod tests;

/// Events the chat view asks its host to handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatViewEvent {
    /// The error banner's "Open accounts" link was clicked.
    OpenAccounts,
    /// The shown chat changed (new id after a start, or switched in the list).
    ChatChanged(Option<String>),
    /// The active chat's title was resolved or updated.
    TitleChanged(String),
}

/// One chat tab.
pub struct ChatView {
    pub(crate) bridge: SharedBridge,
    pub(crate) chat_id: Option<String>,
    pub(crate) cwd: String,
    /// Last fetched view of the shown chat.
    pub(crate) vm: Option<ChatViewModel>,
    /// Chats of the workspace, newest first.
    pub(crate) chats: Vec<ChatListEntry>,
    pub(crate) catalog: Catalog,
    pub(crate) picker: Picker,
    /// Optimistic user message shown while `chat.start` / `chat.send` is in-flight.
    pub(crate) pending_user: Option<String>,
    /// Banner for failures that have no chat (start failed, call failed).
    pub(crate) local_banner: Option<ErrorBanner>,
    pub(crate) input: Entity<InlineTextInput>,
    _input_sub: Subscription,
    _poll: Task<()>,
}

impl EventEmitter<ChatViewEvent> for ChatView {}

/// How often the event receivers are drained.
const POLL: Duration = Duration::from_millis(50);

impl ChatView {
    /// A chat view for `chat_id` (or a new chat in `cwd` when `None`).
    pub fn new(
        bridge: SharedBridge,
        chat_id: Option<String>,
        cwd: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InlineTextInput::new("chat-input", cx));
        input.update(cx, |i, cx| i.reset("", "Message the agent…", cx));
        let sub = cx.subscribe(&input, |this, _, ev: &PromptInputEvent, cx| {
            if let PromptInputEvent::Submit(text) = ev {
                this.submit(text.clone(), cx);
            }
        });
        let chat_rx = bridge.subscribe("chat");
        let account_rx = bridge.subscribe("account");
        let poll = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(POLL).await;
                let alive = this
                    .update(cx, |t, cx| t.drain_events(&chat_rx, &account_rx, cx))
                    .is_ok();
                if !alive {
                    break;
                }
            }
        });
        let mut view = Self {
            bridge,
            chat_id,
            cwd,
            vm: None,
            chats: Vec::new(),
            catalog: Catalog::default(),
            picker: Picker::default(),
            pending_user: None,
            local_banner: None,
            input,
            _input_sub: sub,
            _poll: poll,
        };
        view.refresh_all(cx);
        view
    }

    /// Runs `method` on the background executor; `then` gets the reply on the UI thread.
    fn call(
        &self,
        method: &'static str,
        params: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<Value, BridgeError>, &mut Context<Self>) + 'static,
    ) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let reply = cx
                .background_executor()
                .spawn(async move { bridge.call(method, params) })
                .await;
            this.update(cx, |t, cx| then(t, reply, cx)).ok();
        })
        .detach();
    }

    fn drain_events(
        &mut self,
        chat_rx: &Receiver<Value>,
        account_rx: &Receiver<Value>,
        cx: &mut Context<Self>,
    ) {
        let (mut view, mut list) = (false, false);
        while let Ok(ev) = chat_rx.try_recv() {
            view |= event_affects(self.chat_id.as_deref(), &ev);
            list |= event_affects_list(&ev);
        }
        if account_rx.try_recv().is_ok() {
            while account_rx.try_recv().is_ok() {}
            self.refresh_catalog(cx);
        }
        if view {
            self.refresh_view(cx);
        }
        if list {
            self.refresh_list(cx);
        }
    }

    /// Loads list, catalog and the shown chat.
    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.refresh_list(cx);
        self.refresh_catalog(cx);
        self.refresh_view(cx);
    }

    /// Re-fetches `chat.list` for the workspace.
    pub fn refresh_list(&mut self, cx: &mut Context<Self>) {
        let params = json!({ "workspace": self.cwd });
        self.call("chat.list", params, cx, |t, r, cx| {
            if let Ok(v) = r {
                t.chats = parse_chat_list(&v);
                if let Some(id) = &t.chat_id
                    && let Some(entry) = t.chats.iter().find(|c| &c.id == id)
                    && !entry.title.is_empty()
                {
                    cx.emit(ChatViewEvent::TitleChanged(entry.title.clone()));
                }
                cx.notify();
            }
        });
    }

    /// Re-fetches `account.list` (accounts and model catalog).
    pub fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        self.call("account.list", json!({}), cx, |t, r, cx| {
            if let Ok(v) = r {
                t.catalog = Catalog::parse(&v);
                cx.notify();
            }
        });
    }

    /// Re-fetches `chat.view` of the shown chat.
    pub fn refresh_view(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.chat_id.clone() else {
            return;
        };
        self.call("chat.view", json!({ "chat": id }), cx, move |t, r, cx| {
            if t.chat_id.as_deref() != Some(id.as_str()) {
                return; // switched away meanwhile
            }
            match r {
                Ok(v) => t.set_view(v),
                Err(e) => t.local_banner = Some(banner_of(&e)),
            }
            cx.notify();
        });
    }

    fn set_view(&mut self, v: Value) {
        if let Ok(vm) = serde_json::from_value::<ChatViewModel>(v) {
            self.vm = Some(vm);
            self.pending_user = None;
            self.local_banner = None;
        }
    }

    /// The text shown in the composer.
    pub fn draft(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_string()
    }

    /// Submits `text`: starts a new chat, answers an open question, or sends a follow-up.
    pub fn submit(&mut self, text: String, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.input
            .update(cx, |i, cx| i.reset("", "Message the agent…", cx));
        self.pending_user = Some(text.clone());
        cx.notify();
        let Some(id) = self.chat_id.clone() else {
            return self.start(text, cx);
        };
        let answering = self.vm.as_ref().is_some_and(|v| v.question.is_some());
        let method = if answering {
            "chat.answer"
        } else {
            "chat.send"
        };
        self.call(
            method,
            json!({ "chat": id, "text": text }),
            cx,
            |t, r, cx| t.after_action(r, cx),
        );
    }

    fn start(&mut self, prompt: String, cx: &mut Context<Self>) {
        let params = self.picker.start_params(&self.cwd, &prompt);
        self.call("chat.start", params, cx, |t, r, cx| match r {
            Ok(v) => {
                let id = v.get("chatId").and_then(Value::as_str).map(str::to_string);
                if let Some(view) = v.get("view") {
                    t.set_view(view.clone());
                } else {
                    t.pending_user = None;
                }
                t.local_banner = None;
                t.set_chat(id, cx);
                t.refresh_list(cx);
            }
            Err(e) => {
                t.pending_user = None;
                t.local_banner = Some(banner_of(&e));
                cx.notify();
            }
        });
    }

    fn set_chat(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.chat_id = id.clone();
        cx.emit(ChatViewEvent::ChatChanged(id));
        cx.notify();
    }

    fn after_action(&mut self, r: Result<Value, BridgeError>, cx: &mut Context<Self>) {
        if let Err(e) = r {
            self.pending_user = None;
            self.local_banner = Some(banner_of(&e));
        }
        self.refresh_view(cx);
        cx.notify();
    }

    /// Answers the open question with `text` (a choice button).
    pub fn answer(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(id) = self.chat_id.clone() {
            self.call(
                "chat.answer",
                json!({ "chat": id, "text": text }),
                cx,
                |t, r, cx| t.after_action(r, cx),
            );
        }
    }

    /// Retries the not-sent message `message`.
    pub fn retry(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(id) = self.chat_id.clone() {
            self.call(
                "chat.retry",
                json!({ "chat": id, "message": message }),
                cx,
                |t, r, cx| t.after_action(r, cx),
            );
        }
    }

    /// Stops the working chat.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.chat_id.clone() {
            self.call("chat.stop", json!({ "chat": id }), cx, |t, r, cx| {
                t.after_action(r, cx)
            });
        }
    }

    /// Deletes the queued card `card`.
    pub fn delete_card(&mut self, card: String, cx: &mut Context<Self>) {
        if let Some(id) = self.chat_id.clone() {
            self.call(
                "chat.deleteCard",
                json!({ "chat": id, "card": card }),
                cx,
                |t, r, cx| t.after_action(r, cx),
            );
        }
    }

    /// Switches to chat `id` (a list click).
    pub fn open(&mut self, id: String, cx: &mut Context<Self>) {
        self.vm = None;
        self.pending_user = None;
        self.local_banner = None;
        self.set_chat(Some(id.clone()), cx);
        self.call("chat.focus", json!({ "chat": id }), cx, |_, _, _| {});
        self.refresh_view(cx);
    }

    /// Switches to an empty new chat.
    pub fn new_chat(&mut self, cx: &mut Context<Self>) {
        self.vm = None;
        self.pending_user = None;
        self.local_banner = None;
        self.set_chat(None, cx);
    }

    /// Picks the harness for the next new chat (`None` is auto).
    pub fn pick_harness(&mut self, harness: Option<String>, cx: &mut Context<Self>) {
        self.picker.pick_harness(harness);
        cx.notify();
    }

    /// The banner to show: the chat's own, else the local one.
    pub(crate) fn banner(&self) -> Option<ErrorBanner> {
        self.vm
            .as_ref()
            .and_then(|v| v.banner.clone())
            .or_else(|| self.local_banner.clone())
    }
}

fn banner_of(e: &BridgeError) -> ErrorBanner {
    ErrorBanner {
        message: e.message.clone(),
        open_accounts: e.code == UNAVAILABLE_CODE,
    }
}
