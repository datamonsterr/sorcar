//! Rendering of [`ChatView`].
use gpui::{
    AnyElement, ClickEvent, Context, IntoElement, Render, StatefulInteractiveElement, Window, div,
    prelude::*, px, rgb,
};
use sorcar_agents::view::ItemView;
use sorcar_ui_kit::{Button, ButtonStyle, ListRow, theme::Palette};

use crate::model::chat::{header_text, transcript_lines};

use super::{ChatView, ChatViewEvent};

fn chat_action(
    palette: &Palette,
    id: String,
    label: String,
    selected: bool,
    click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let style = if selected {
        ButtonStyle::Accent
    } else {
        ButtonStyle::Secondary
    };
    Button::render(id, label, style, palette)
        .on_click(click)
        .into_any_element()
}

fn transcript_row(palette: &Palette, id: String, text: String, color: u32) -> AnyElement {
    ListRow::render(id, false, palette)
        .px_3()
        .text_color(rgb(color))
        .child(text)
        .into_any_element()
}

impl ChatView {
    fn render_list(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .flex()
            .flex_col()
            .w(px(220.))
            .h_full()
            .bg(rgb(palette.panel))
            .border_r_1()
            .border_color(rgb(palette.border))
            .child(chat_action(
                palette,
                "chat-new".into(),
                "New chat".into(),
                self.chat_id.is_none(),
                cx.listener(|this, _, _, cx| this.new_chat(cx)),
            ));
        for c in &self.chats {
            let id = c.id.clone();
            let mark = if c.unread { "● " } else { "" };
            list = list.child(chat_action(
                palette,
                format!("chat-list-{}", c.id),
                format!("{mark}{} [{}]", c.title, c.status),
                self.chat_id.as_deref() == Some(c.id.as_str()),
                cx.listener(move |this, _, _, cx| this.open(id.clone(), cx)),
            ));
        }
        list
    }

    fn render_picker(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut harnesses = vec![chat_action(
            palette,
            "pick-harness-auto".into(),
            "auto".into(),
            self.picker.harness.is_none(),
            cx.listener(|this, _, _, cx| this.pick_harness(None, cx)),
        )];
        for h in self.catalog.harnesses() {
            let name = h.clone();
            harnesses.push(chat_action(
                palette,
                format!("pick-harness-{h}"),
                h.clone(),
                self.picker.harness.as_deref() == Some(h.as_str()),
                cx.listener(move |this, _, _, cx| this.pick_harness(Some(name.clone()), cx)),
            ));
        }
        let mut col = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .child(div().flex().gap_1().child("Harness:").children(harnesses));
        if let Some(h) = self.picker.harness.clone() {
            let accounts = self.catalog.accounts_for(&h).into_iter().map(|a| {
                let name = a.clone();
                chat_action(
                    palette,
                    format!("pick-account-{a}"),
                    a.clone(),
                    self.picker.account.as_deref() == Some(a.as_str()),
                    cx.listener(move |this, _, _, cx| {
                        this.picker.account = Some(name.clone());
                        cx.notify();
                    }),
                )
            });
            let models = self.catalog.models_for(&h).into_iter().map(|m| {
                let name = m.clone();
                chat_action(
                    palette,
                    format!("pick-model-{m}"),
                    m.clone(),
                    self.picker.model.as_deref() == Some(m.as_str()),
                    cx.listener(move |this, _, _, cx| {
                        this.picker.model = Some(name.clone());
                        cx.notify();
                    }),
                )
            });
            col = col
                .child(div().flex().gap_1().child("Account:").children(accounts))
                .child(div().flex().gap_1().child("Model:").children(models));
        }
        col
    }

    fn row_actions(
        &self,
        mut r: gpui::Div,
        item: &ItemView,
        n: usize,
        live: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        if let ItemView::Approval {
            request_id,
            allowed: None,
            ..
        } = item
            && let Some(chat) = &self.chat_id
            && live
        {
            for (decision, label) in [("allow", "Allow"), ("deny", "Deny")] {
                let params =
                    serde_json::json!({"chat":chat,"requestId":request_id,"decision":decision});
                r = r.child(chat_action(
                    palette,
                    format!("chat-{decision}-{n}"),
                    label.into(),
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.call("chat.decide", params.clone(), cx, |t, r, cx| {
                            t.after_action(r, cx)
                        })
                    }),
                ));
            }
        }
        if let ItemView::User {
            id, retry: true, ..
        } = item
        {
            let mid = id.clone();
            r = r.child(chat_action(
                palette,
                format!("chat-retry-{id}"),
                "Retry".into(),
                false,
                cx.listener(move |this, _, _, cx| this.retry(mid.clone(), cx)),
            ));
        }
        r
    }

    fn render_transcript(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut col = div()
            .id("chat-transcript")
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .overflow_y_scroll();
        let Some(vm) = &self.vm else {
            if let Some(pending) = &self.pending_user {
                return col.child(transcript_row(
                    palette,
                    "chat-item-0".into(),
                    format!("You: {pending} (sending)"),
                    palette.text,
                ));
            }
            return col.child(transcript_row(
                palette,
                "chat-empty".into(),
                "Start a new chat below.".into(),
                palette.muted_text,
            ));
        };
        let lines = transcript_lines(vm);
        let item_count = vm.items.len();
        for (n, (item, line)) in vm.items.iter().zip(lines).enumerate() {
            let color = match item {
                ItemView::Tool { .. } => palette.muted_text,
                ItemView::Divider { .. } | ItemView::Notice { .. } => palette.accent,
                _ => palette.text,
            };
            let mut r = div().flex().items_center().child(transcript_row(
                palette,
                format!("chat-item-{n}"),
                line,
                color,
            ));
            r = self.row_actions(r, item, n, vm.status.is_live(), palette, cx);
            col = col.child(r);
        }
        if let Some(pending) = &self.pending_user {
            let already_shown = matches!(
                vm.items.last(),
                Some(ItemView::User { text, .. }) if text == pending
            );
            if !already_shown {
                col = col.child(transcript_row(
                    palette,
                    format!("chat-item-{item_count}"),
                    format!("You: {pending} (sending)"),
                    palette.text,
                ));
            }
        }
        if let Some(s) = &vm.streaming {
            col = col.child(transcript_row(
                palette,
                "chat-streaming".into(),
                s.clone(),
                palette.muted_text,
            ));
        }
        for c in &vm.queued {
            let cid = c.id.clone();
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .child(transcript_row(
                        palette,
                        format!("chat-queued-{}", c.id),
                        format!("Queued: {}", c.text),
                        palette.muted_text,
                    ))
                    .child(chat_action(
                        palette,
                        format!("chat-queued-delete-{}", c.id),
                        "×".into(),
                        false,
                        cx.listener(move |this, _, _, cx| this.delete_card(cid.clone(), cx)),
                    )),
            );
        }
        col
    }

    fn render_question(&self, palette: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let q = self.vm.as_ref()?.question.as_ref()?;
        let mut col = div().flex().flex_col().p_2().child(transcript_row(
            palette,
            "chat-question".into(),
            q.text.clone(),
            palette.added,
        ));
        if q.choices.is_empty() {
            col = col.child(transcript_row(
                palette,
                "chat-question-free".into(),
                "Type your answer below.".into(),
                palette.muted_text,
            ));
        } else {
            let mut choices = div().flex().gap_1();
            for (n, c) in q.choices.iter().enumerate() {
                let text = c.clone();
                choices = choices.child(chat_action(
                    palette,
                    format!("chat-choice-{n}"),
                    c.clone(),
                    false,
                    cx.listener(move |this, _, _, cx| this.answer(text.clone(), cx)),
                ));
            }
            col = col.child(choices);
        }
        Some(col.into_any_element())
    }

    fn render_banner(&self, palette: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.banner()?;
        let mut r = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .child(transcript_row(
                palette,
                "chat-banner".into(),
                b.message,
                palette.removed,
            ));
        if b.open_accounts {
            r = r.child(chat_action(
                palette,
                "chat-open-accounts".into(),
                "Open accounts".into(),
                false,
                cx.listener(|_, _, _, cx| cx.emit(ChatViewEvent::OpenAccounts)),
            ));
        }
        Some(r.into_any_element())
    }

    fn render_composer(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, stop) = match &self.vm {
            Some(v) => (v.composer.submit_label.clone(), v.composer.stop_visible),
            None => ("Send".to_string(), false),
        };
        let mut r = div()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .child(div().flex_grow(1.0).child(self.input.clone()));
        r = r.child(chat_action(
            palette,
            "chat-submit".into(),
            label,
            false,
            cx.listener(|this, _, _, cx| {
                let text = this.draft(cx);
                this.submit(text, cx);
            }),
        ));
        if stop {
            r = r.child(chat_action(
                palette,
                "chat-stop".into(),
                "Stop".into(),
                false,
                cx.listener(|this, _, _, cx| this.stop(cx)),
            ));
        }
        r
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::current(window, cx);
        let workspace_name = std::path::Path::new(&self.cwd)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or(&self.cwd);
        let selected_harness = self.picker.harness.as_deref().unwrap_or("auto");
        let header = match &self.vm {
            Some(vm) => format!("{} — {:?}", header_text(vm), vm.status),
            None => format!("New chat · {selected_harness}"),
        };
        let mut main = div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .h_full()
            .child(transcript_row(
                &palette,
                "chat-header".into(),
                header,
                palette.text,
            ))
            .child(transcript_row(
                &palette,
                "chat-workspace".into(),
                format!("Workspace: {workspace_name} ({})", self.cwd),
                palette.muted_text,
            ));
        if self.chat_id.is_none() {
            main = main.child(self.render_picker(&palette, cx));
        }
        main = main.child(self.render_transcript(&palette, cx));
        if let Some(q) = self.render_question(&palette, cx) {
            main = main.child(q);
        }
        if let Some(b) = self.render_banner(&palette, cx) {
            main = main.child(b);
        }
        main = main.child(self.render_composer(&palette, cx));
        div()
            .id("chat-view")
            .flex()
            .size_full()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.text))
            .child(self.render_list(&palette, cx))
            .child(main)
    }
}
