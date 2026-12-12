//! Rendering of [`ChatView`].
use gpui::{
    AnyElement, ClickEvent, Context, IntoElement, Render, StatefulInteractiveElement, Window, div,
    prelude::*, px, rgb,
};
use sorcar_agents::view::ItemView;

use crate::model::chat::{header_text, transcript_lines};

use super::{ChatView, ChatViewEvent};

const BG: u32 = 0x1e1e1e;
const PANEL: u32 = 0x252526;
const FG: u32 = 0xd4d4d4;
const MUTED: u32 = 0x858585;
const ACCENT: u32 = 0x4daafc;
const ERROR: u32 = 0xf48771;
const OK: u32 = 0x89d185;

type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static>;

fn button(id: String, label: String, selected: bool, click: Click) -> AnyElement {
    let sel = id.clone();
    div()
        .id(id)
        .debug_selector(move || sel.clone())
        .px_2()
        .py_1()
        .bg(rgb(if selected { ACCENT } else { 0x333333 }))
        .text_color(rgb(if selected { 0x000000 } else { FG }))
        .on_click(click)
        .child(label)
        .into_any_element()
}

fn row(id: String, text: String, color: u32) -> AnyElement {
    let sel = id.clone();
    div()
        .id(id)
        .debug_selector(move || sel.clone())
        .px_3()
        .py_1()
        .text_color(rgb(color))
        .child(text)
        .into_any_element()
}

impl ChatView {
    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .flex()
            .flex_col()
            .w(px(220.))
            .h_full()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(0x3c3c3c))
            .child(button(
                "chat-new".into(),
                "New chat".into(),
                self.chat_id.is_none(),
                Box::new(cx.listener(|this, _, _, cx| this.new_chat(cx))),
            ));
        for c in &self.chats {
            let id = c.id.clone();
            let mark = if c.unread { "● " } else { "" };
            list = list.child(button(
                format!("chat-list-{}", c.id),
                format!("{mark}{} [{}]", c.title, c.status),
                self.chat_id.as_deref() == Some(c.id.as_str()),
                Box::new(cx.listener(move |this, _, _, cx| this.open(id.clone(), cx))),
            ));
        }
        list
    }

    fn render_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut harnesses = vec![button(
            "pick-harness-auto".into(),
            "auto".into(),
            self.picker.harness.is_none(),
            Box::new(cx.listener(|this, _, _, cx| this.pick_harness(None, cx))),
        )];
        for h in self.catalog.harnesses() {
            let name = h.clone();
            harnesses.push(button(
                format!("pick-harness-{h}"),
                h.clone(),
                self.picker.harness.as_deref() == Some(h.as_str()),
                Box::new(
                    cx.listener(move |this, _, _, cx| this.pick_harness(Some(name.clone()), cx)),
                ),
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
                button(
                    format!("pick-account-{a}"),
                    a.clone(),
                    self.picker.account.as_deref() == Some(a.as_str()),
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.picker.account = Some(name.clone());
                        cx.notify();
                    })),
                )
            });
            let models = self.catalog.models_for(&h).into_iter().map(|m| {
                let name = m.clone();
                button(
                    format!("pick-model-{m}"),
                    m.clone(),
                    self.picker.model.as_deref() == Some(m.as_str()),
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.picker.model = Some(name.clone());
                        cx.notify();
                    })),
                )
            });
            col = col
                .child(div().flex().gap_1().child("Account:").children(accounts))
                .child(div().flex().gap_1().child("Model:").children(models));
        }
        col
    }

    fn render_transcript(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut col = div()
            .id("chat-transcript")
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .overflow_y_scroll();
        let Some(vm) = &self.vm else {
            return col.child(row(
                "chat-empty".into(),
                "Start a new chat below.".into(),
                MUTED,
            ));
        };
        let lines = transcript_lines(vm);
        for (n, (item, line)) in vm.items.iter().zip(lines).enumerate() {
            let color = match item {
                ItemView::Tool { .. } => MUTED,
                ItemView::Divider { .. } | ItemView::Notice { .. } => ACCENT,
                _ => FG,
            };
            let mut r =
                div()
                    .flex()
                    .items_center()
                    .child(row(format!("chat-item-{n}"), line, color));
            if let ItemView::User {
                id, retry: true, ..
            } = item
            {
                let mid = id.clone();
                r = r.child(button(
                    format!("chat-retry-{id}"),
                    "Retry".into(),
                    false,
                    Box::new(cx.listener(move |this, _, _, cx| this.retry(mid.clone(), cx))),
                ));
            }
            col = col.child(r);
        }
        if let Some(s) = &vm.streaming {
            col = col.child(row("chat-streaming".into(), s.clone(), MUTED));
        }
        for c in &vm.queued {
            let cid = c.id.clone();
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .child(row(
                        format!("chat-queued-{}", c.id),
                        format!("Queued: {}", c.text),
                        MUTED,
                    ))
                    .child(button(
                        format!("chat-queued-delete-{}", c.id),
                        "×".into(),
                        false,
                        Box::new(
                            cx.listener(move |this, _, _, cx| this.delete_card(cid.clone(), cx)),
                        ),
                    )),
            );
        }
        col
    }

    fn render_question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let q = self.vm.as_ref()?.question.as_ref()?;
        let mut col =
            div()
                .flex()
                .flex_col()
                .p_2()
                .child(row("chat-question".into(), q.text.clone(), OK));
        if q.choices.is_empty() {
            col = col.child(row(
                "chat-question-free".into(),
                "Type your answer below.".into(),
                MUTED,
            ));
        } else {
            let mut choices = div().flex().gap_1();
            for (n, c) in q.choices.iter().enumerate() {
                let text = c.clone();
                choices = choices.child(button(
                    format!("chat-choice-{n}"),
                    c.clone(),
                    false,
                    Box::new(cx.listener(move |this, _, _, cx| this.answer(text.clone(), cx))),
                ));
            }
            col = col.child(choices);
        }
        Some(col.into_any_element())
    }

    fn render_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.banner()?;
        let mut r = div().flex().items_center().gap_2().px_3().py_1().child(row(
            "chat-banner".into(),
            b.message,
            ERROR,
        ));
        if b.open_accounts {
            r = r.child(button(
                "chat-open-accounts".into(),
                "Open accounts".into(),
                false,
                Box::new(cx.listener(|_, _, _, cx| cx.emit(ChatViewEvent::OpenAccounts))),
            ));
        }
        Some(r.into_any_element())
    }

    fn render_composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
        r = r.child(button(
            "chat-submit".into(),
            label,
            false,
            Box::new(cx.listener(|this, _, _, cx| {
                let text = this.draft(cx);
                this.submit(text, cx);
            })),
        ));
        if stop {
            r = r.child(button(
                "chat-stop".into(),
                "Stop".into(),
                false,
                Box::new(cx.listener(|this, _, _, cx| this.stop(cx))),
            ));
        }
        r
    }
}

impl Render for ChatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = match &self.vm {
            Some(vm) => format!("{} — {:?}", header_text(vm), vm.status),
            None => "New chat".to_string(),
        };
        let mut main = div().flex().flex_col().flex_grow(1.0).h_full().child(row(
            "chat-header".into(),
            header,
            FG,
        ));
        if self.chat_id.is_none() {
            main = main.child(self.render_picker(cx));
        }
        main = main.child(self.render_transcript(cx));
        if let Some(q) = self.render_question(cx) {
            main = main.child(q);
        }
        if let Some(b) = self.render_banner(cx) {
            main = main.child(b);
        }
        main = main.child(self.render_composer(cx));
        div()
            .id("chat-view")
            .flex()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(FG))
            .child(self.render_list(cx))
            .child(main)
    }
}
