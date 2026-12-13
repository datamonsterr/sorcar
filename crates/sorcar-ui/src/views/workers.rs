//! Agent hierarchy and lifecycle lanes over the same profile-scoped worker snapshot.
use crate::model::bridge::SharedBridge;
use gpui::{
    AsyncApp, Context, Entity, EventEmitter, Task, WeakEntity, Window, div, prelude::*, px, rgb,
};
use serde_json::{Value, json};
use sorcar_ui_kit::{Button, ButtonStyle, TextInput, theme::Palette};
use std::{path::PathBuf, time::Duration};

pub(super) struct WorkerChat(pub String);
impl EventEmitter<WorkerChat> for Workers {}
pub(super) struct OpenWorkspace(pub PathBuf);
pub(super) struct Workers {
    bridge: SharedBridge,
    timeline: bool,
    attached: bool,
    chat: Option<String>,
    snapshot: Value,
    selected: Option<String>,
    input: Entity<TextInput>,
    busy: bool,
    error: bool,
    _poll: Task<()>,
}
impl EventEmitter<OpenWorkspace> for Workers {}
fn label(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("—").to_owned()
}
impl Workers {
    pub(super) fn new(
        bridge: SharedBridge,
        timeline: bool,
        selected: Option<String>,
        chat: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextInput::new("worker-input", cx).with_prefix("Follow-up or review feedback   ")
        });
        let poll = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                if this.update(cx, |s, cx| s.refresh(None, cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        });
        Self {
            bridge,
            timeline,
            chat,
            snapshot: Value::Null,
            attached: selected.is_some(),
            selected,
            input,
            busy: false,
            error: false,
            _poll: poll,
        }
    }
    fn refresh(&mut self, action: Option<&'static str>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let mut params = json!({"run":self.selected,"chat":self.chat});
        if let Some(action) = action {
            params["action"] = json!(action);
            params["text"] = json!(self.input.read(cx).text());
        }
        let bridge = self.bridge.clone();
        self.busy = true;
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = cx
                .background_executor()
                .spawn(async move { bridge.call("workers.snapshot", params) })
                .await;
            this.update(cx, |s, cx| {
                s.busy = false;
                s.error = result.is_err();
                if let Ok(v) = result {
                    s.snapshot = v;
                    if action.is_some() {
                        s.input.update(cx, |i, cx| i.set_text("", cx));
                    }
                }
                cx.notify();
            })
            .ok(); // ignore: panel closed
        })
        .detach();
    }
    fn detail(&self, row: &Value, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let r = &row["run"];
        let mut actions = div().flex().gap_2();
        if !self.attached {
            let id = label(r, "id");
            actions = actions.child(
                Button::render("worker-chat", "Chat".to_owned(), ButtonStyle::Accent, p)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(WorkerChat(id.clone())))),
            );
        }
        let mut choices = vec![("send", "Send to this run")];
        match r["state"].as_str() {
            Some("pending_review") => choices.extend([
                ("accept", "Accept and merge"),
                ("reject", "Reject with feedback"),
            ]),
            Some("queued" | "running" | "starting" | "waiting") => {
                choices.push(("cancel", "Cancel run"))
            }
            _ => {}
        }
        for (id, text) in choices {
            actions = actions.child(
                Button::render(id, text.to_string(), ButtonStyle::Accent, p)
                    .on_click(cx.listener(move |s, _, _, cx| s.refresh(Some(id), cx))),
            );
        }
        if let Some(worktree) = r["worktree"].as_str().filter(|_| row["machine"].is_null()) {
            let path = PathBuf::from(worktree);
            actions = actions.child(
                Button::render(
                    "open-worker",
                    "Open workspace".to_owned(),
                    ButtonStyle::Accent,
                    p,
                )
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(OpenWorkspace(path.clone())))),
            );
        }
        let detail = &self.snapshot["detail"];
        let mut d = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .child(format!(
                "{}   •   {} / {}",
                label(r, "title"),
                label(r, "harness"),
                label(r, "model")
            ))
            .child(self.input.clone())
            .child(actions);
        for event in detail["events"].as_array().into_iter().flatten() {
            d = d.child(format!(
                "{}   {}   {}",
                label(event, "ts"),
                label(event, "type"),
                event["data"]["text"].as_str().unwrap_or_default()
            ));
        }
        for key in ["messages", "result", "diff"] {
            if !detail[key].is_null() {
                d = d.child(format!("{key}\n{:#}", detail[key]));
            }
        }
        d
    }
}
impl Render for Workers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(window, cx);
        let mut d = div()
            .id("worker-panel")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .p_4();
        let rows = self.snapshot["rows"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        if self.error {
            d = d.child("SO request failed. Refreshing…");
        }
        if rows.is_empty() {
            d = d.child("No runs from this profile");
        }
        for row in rows {
            let r = &row["run"];
            if self.attached {
                if self.selected.as_deref() == r["id"].as_str() {
                    d = d.child(self.detail(row, &p, cx));
                }
                continue;
            }
            let id = label(r, "id");
            let depth = row["depth"].as_u64().unwrap_or_default().min(12);
            let title = format!(
                "{}   {}   {}   {}   {}   {}",
                id,
                label(r, "title"),
                label(r, "state"),
                label(r, "harness"),
                label(r, "account"),
                label(row, "machine")
            );
            let mut lane = div()
                .py_2()
                .pl(px(if self.timeline {
                    0.0
                } else {
                    depth as f32 * 16.0
                }))
                .child(
                    Button::render(format!("select-{id}"), title, ButtonStyle::Accent, &p)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if !s.busy {
                                s.selected = Some(id.clone());
                                s.refresh(None, cx);
                            }
                        })),
                );
            if self.timeline {
                for (index, attempt) in row["attempts"].as_array().into_iter().flatten().enumerate()
                {
                    lane = lane.child(format!(
                        "Attempt {}   {}   {}",
                        index + 1,
                        label(attempt, "machine"),
                        label(attempt, "outcome")
                    ));
                }
                let events = row["events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>();
                lane = lane.child(
                    div()
                        .text_color(rgb(p.muted_text))
                        .child(events.join("   →   ")),
                );
            }
            d = d.child(lane);
            if self.selected.as_deref() == r["id"].as_str() {
                d = d.child(self.detail(row, &p, cx));
            }
        }
        d
    }
}
