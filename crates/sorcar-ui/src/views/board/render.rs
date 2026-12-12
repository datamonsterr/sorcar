//! Rendering for [`BoardView`]: header, columns, cards, inbox and review panels.
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use sorcar_orchestration::board::{BoardCard, BoardColumn};
use sorcar_orchestration::model::Message;

use crate::model::board::{self as model, DiffKind};
use crate::model::shell::theme::{Appearance, Palette, ThemeMode, resolve};

use super::{BoardView, InputTarget};

fn palette() -> Palette {
    resolve(ThemeMode::Dark, Appearance::Dark)
}

fn button(
    id: impl Into<SharedString>,
    label: &str,
    enabled: bool,
    p: &Palette,
) -> Stateful<gpui::Div> {
    let id: SharedString = id.into();
    let base = div()
        .id(id)
        .px_2()
        .py_1()
        .border_1()
        .border_color(rgb(p.border))
        .child(label.to_string());
    if enabled {
        base.cursor_pointer()
            .bg(rgb(p.accent))
            .text_color(rgb(p.bg))
    } else {
        base.bg(rgb(p.panel)).text_color(rgb(p.muted_text))
    }
}

impl BoardView {
    pub(super) fn render_board(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette();
        let root = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text));
        let Some(snapshot) = self.snapshot.clone() else {
            let msg = self
                .error
                .clone()
                .unwrap_or_else(|| "Loading board…".into());
            return root
                .p_4()
                .child(div().child("No orchestration run"))
                .child(div().text_color(rgb(p.muted_text)).child(msg))
                .into_any_element();
        };
        let board = &snapshot.board;
        let header = div()
            .flex()
            .gap_4()
            .p_2()
            .border_b_1()
            .border_color(rgb(p.border))
            .child(div().child(board.run.objective.clone()))
            .child(div().text_color(rgb(p.muted_text)).child(format!(
                "{} · {}",
                board.run.status.as_str(),
                board.run.convergence.state
            )))
            .children(
                board
                    .run
                    .convergence
                    .message
                    .clone()
                    .map(|m| div().text_color(rgb(p.modified)).child(m)),
            )
            .children(self.notice.clone().map(|n| div().child(n)));
        let columns = div()
            .id("board-columns")
            .flex()
            .flex_1()
            .gap_2()
            .p_2()
            .overflow_x_scroll()
            .children(board.columns.iter().map(|c| self.render_column(c, &p, cx)));
        let side = div()
            .id("board-side")
            .flex()
            .flex_col()
            .gap_2()
            .w(px(380.))
            .p_2()
            .border_l_1()
            .border_color(rgb(p.border))
            .overflow_y_scroll()
            .child(self.render_inbox(&snapshot.inbox, &p, cx))
            .children(self.render_detail(&p, cx));
        root.child(header)
            .child(div().flex().flex_1().min_h_0().child(columns).child(side))
            .into_any_element()
    }

    fn render_column(
        &self,
        column: &BoardColumn,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .w(px(240.))
            .flex_none()
            .child(div().text_color(rgb(p.muted_text)).child(format!(
                "{} ({})",
                column.title,
                column.cards.len()
            )))
            .children(column.cards.iter().map(|c| self.render_card(c, p, cx)))
            .into_any_element()
    }

    fn render_card(&self, card: &BoardCard, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let task_id = card.task_id.clone();
        let selected = self.selected.as_deref() == Some(card.task_id.as_str());
        let mut el = div()
            .id(SharedString::from(format!("card-{}", card.task_id)))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .border_1()
            .border_color(rgb(if selected { p.accent } else { p.border }))
            .bg(rgb(p.panel))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open_card(&task_id, cx)))
            .child(div().child(card.title.clone()))
            .child(
                div()
                    .text_color(rgb(p.muted_text))
                    .child(format!("{} · {}", card.task_id, card.display)),
            );
        if let Some(worker) = model::worker_label(card) {
            el = el.child(div().child(worker));
        }
        if !card.deps.is_empty() {
            let deps: Vec<String> = card.deps.iter().map(model::dep_label).collect();
            el = el.child(
                div()
                    .text_color(rgb(p.muted_text))
                    .child(format!("deps: {}", deps.join(", "))),
            );
        }
        for badge in &card.badges {
            el = el.child(
                div()
                    .text_color(rgb(p.modified))
                    .child(model::badge_label(badge)),
            );
        }
        if let Some(note) = &card.note {
            el = el.child(div().text_color(rgb(p.muted_text)).child(note.clone()));
        }
        el.into_any_element()
    }

    fn render_inbox(&self, inbox: &[Message], p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().child(format!("Inbox ({})", inbox.len())));
        for msg in inbox {
            let id = msg.id.to_string();
            let is_question = msg.msg_type == sorcar_orchestration::model::MessageType::Question;
            let mut item = div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .border_1()
                .border_color(rgb(p.border))
                .child(div().child(format!("[{}] {}", msg.msg_type.as_str(), msg.subject)))
                .child(div().text_color(rgb(p.muted_text)).child(msg.body.clone()));
            if is_question {
                let replying = self.input_target == Some(InputTarget::Reply(id.clone()));
                if replying {
                    let can_send = !self.input_text(cx).trim().is_empty();
                    let send_id = id.clone();
                    item = item.child(self.input.clone()).child(
                        button(format!("reply-send-{id}"), "Send reply", can_send, p).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if can_send {
                                    this.reply(&send_id, cx);
                                }
                            }),
                        ),
                    );
                } else {
                    item = item.child(button(format!("reply-{id}"), "Reply", true, p).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.set_input_target(Some(InputTarget::Reply(id.clone())), cx)
                        }),
                    ));
                }
            }
            panel = panel.child(item);
        }
        panel.into_any_element()
    }

    fn render_detail(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.selected_card()?;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().child(format!("{} — {}", card.task_id, card.title)));
        if !model::is_pending_review(&card) {
            return Some(panel.into_any_element());
        }
        let can_reject = self.reject_enabled(cx);
        panel = panel.child(
            div()
                .flex()
                .gap_2()
                .child(
                    button("board-accept", "Accept", true, p)
                        .debug_selector(|| "board-accept".into())
                        .on_click(cx.listener(|this, _, _, cx| this.accept(false, cx))),
                )
                .child(
                    button("board-accept-merge", "Accept and merge", true, p)
                        .debug_selector(|| "board-accept-merge".into())
                        .on_click(cx.listener(|this, _, _, cx| this.accept(true, cx))),
                ),
        );
        if self.input_target == Some(InputTarget::Reject) {
            panel = panel.child(self.input.clone());
        } else {
            panel = panel.child(
                button("board-feedback", "Write feedback", true, p).on_click(cx.listener(
                    |this, _, _, cx| this.set_input_target(Some(InputTarget::Reject), cx),
                )),
            );
        }
        let reject = button("board-reject", "Reject", can_reject, p)
            .debug_selector(move || {
                if can_reject {
                    "board-reject".into()
                } else {
                    "board-reject-disabled".into()
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if can_reject {
                    this.reject(cx);
                }
            }));
        panel = panel.child(reject);
        if let Some(review) = &self.review {
            panel = panel.child(div().text_color(rgb(p.muted_text)).child(format!(
                "{} · {}",
                review.branch,
                review.stat.lines().last().unwrap_or("")
            )));
            if let Some(notice) = &review.notice {
                panel = panel.child(div().text_color(rgb(p.modified)).child(notice.clone()));
            }
            if let Some(error) = &review.error {
                panel = panel.child(div().text_color(rgb(p.removed)).child(error.clone()));
            }
            let (lines, cut) = model::diff_lines(review);
            let mut diff = div().flex().flex_col().id("board-diff").text_xs();
            for (kind, text) in lines {
                let (bg, fg) = match kind {
                    DiffKind::Added => (0x24402f, p.text),
                    DiffKind::Removed => (0x4b2727, p.text),
                    DiffKind::Hunk => (p.panel, p.accent),
                    DiffKind::Header => (p.panel, p.muted_text),
                    DiffKind::Context => (p.bg, p.text),
                };
                diff = diff.child(div().bg(rgb(bg)).text_color(rgb(fg)).child(text));
            }
            if cut > 0 {
                diff = diff.child(div().child(format!("… {cut} more lines")));
            }
            panel = panel.child(diff);
        } else {
            panel = panel.child(div().text_color(rgb(p.muted_text)).child("Loading diff…"));
        }
        Some(panel.into_any_element())
    }
}
