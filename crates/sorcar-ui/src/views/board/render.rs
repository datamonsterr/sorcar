//! Rendering for [`BoardView`]: header, columns, cards, inbox and review panels.
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use sorcar_orchestration::board::{BoardCard, BoardColumn};
use sorcar_orchestration::model::Message;

use crate::model::board::{self as model, DiffKind};
use sorcar_ui_kit::{Badge, Button, ButtonStyle, theme::Palette};

use super::{BoardView, InputTarget};

fn review_action(
    id: impl Into<SharedString>,
    label: &str,
    enabled: bool,
    palette: &Palette,
) -> Stateful<gpui::Div> {
    let style = if enabled {
        ButtonStyle::Accent
    } else {
        ButtonStyle::Disabled
    };
    Button::render(id, label.to_owned(), style, palette)
        .border_1()
        .border_color(rgb(palette.border))
}

fn toggle_option(
    id: impl Into<SharedString>,
    label: &str,
    selected: bool,
    palette: &Palette,
) -> Stateful<gpui::Div> {
    let style = if selected {
        ButtonStyle::Accent
    } else {
        ButtonStyle::Secondary
    };
    Button::render(id, label.to_owned(), style, palette)
        .border_1()
        .border_color(rgb(palette.border))
}

impl BoardView {
    pub(super) fn render_board(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::current(window, cx);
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
            let mut empty = root
                .p_4()
                .child(div().child("No orchestration run"))
                .child(div().text_color(rgb(p.muted_text)).child(msg));
            if self.run_id.is_none() {
                if self.input_target == Some(InputTarget::CreateObjective) {
                    empty = empty.child(self.input.clone()).child(
                        review_action(
                            "board-create-orchestration",
                            "Create orchestration",
                            !self.input_text(cx).trim().is_empty(),
                            &p,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.create_objective(cx))),
                    );
                } else {
                    empty = empty.child(
                        review_action("board-new-orchestration", "New Orchestration", true, &p)
                            .on_click(cx.listener(|this, _, _, cx| this.new_orchestration(cx))),
                    );
                }
            }
            return empty.into_any_element();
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
            .children(self.render_task_form(&snapshot.board.columns, &p, cx))
            .children(self.render_detail(&p, cx));
        root.child(header)
            .child(div().flex().flex_1().min_h_0().child(columns).child(side))
            .into_any_element()
    }

    fn render_task_form(
        &self,
        columns: &[BoardColumn],
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.input_target != Some(InputTarget::CreateTask) {
            return Some(
                review_action("board-add-task", "Add task", true, p)
                    .on_click(cx.listener(|this, _, _, cx| this.add_task(cx)))
                    .into_any_element(),
            );
        }
        let mut form = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().child("New task"))
            .child(self.input.clone());
        for card in columns.iter().flat_map(|c| c.cards.iter()) {
            let id = card.task_id.to_string();
            let selected = self.selected_dependencies.contains(&id);
            form = form.child(
                review_action(
                    format!("board-dependency-{id}"),
                    &format!("{}{}", if selected { "✓ " } else { "" }, card.title),
                    true,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_dependency(&id, cx))),
            );
        }
        Some(
            form.child(
                review_action(
                    "board-create-task",
                    "Save task",
                    !self.input_text(cx).trim().is_empty(),
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| this.create_task(cx))),
            )
            .into_any_element(),
        )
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
        if let Some(dispatch) = &card.live_dispatch {
            el =
                el.child(div().child(format!("SO {} · {}", dispatch.so_run_id, dispatch.so_state)));
            if let Some(worktree) = &dispatch.worktree {
                el = el.child(div().child(format!("Workspace: {worktree}")));
            }
        }
        if !card.deps.is_empty() {
            let deps: Vec<String> = card.deps.iter().map(model::dep_label).collect();
            el = el.child(
                div()
                    .text_color(rgb(p.muted_text))
                    .child(format!("deps: {}", deps.join(", "))),
            );
        }
        for (index, badge) in card.badges.iter().enumerate() {
            el = el.child(Badge::render(
                format!("badge-{index}"),
                model::badge_label(badge),
                true,
                p,
            ));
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
                        review_action(format!("reply-send-{id}"), "Send reply", can_send, p)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if can_send {
                                    this.reply(&send_id, cx);
                                }
                            })),
                    );
                } else {
                    item = item.child(
                        review_action(format!("reply-{id}"), "Reply", true, p).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.set_input_target(Some(InputTarget::Reply(id.clone())), cx)
                            }),
                        ),
                    );
                }
            }
            panel = panel.child(item);
        }
        panel.into_any_element()
    }

    fn render_dispatch(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut buttons = div().flex().flex_wrap().gap_2();
        for target in std::iter::once(None).chain(self.machines.iter().cloned().map(Some)) {
            let name = target.as_deref().unwrap_or("Auto");
            buttons = buttons.child(
                toggle_option(
                    format!("board-machine-{name}"),
                    name,
                    self.machine == target,
                    p,
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.machine.clone_from(&target);
                    cx.notify();
                })),
            );
        }
        buttons
            .child(
                toggle_option(
                    "board-harness-codex",
                    "Codex",
                    self.dispatch_harness.as_deref() == Some("codex"),
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| this.select_dispatch_harness("codex", cx))),
            )
            .child(
                toggle_option(
                    "board-harness-claude",
                    "Claude",
                    self.dispatch_harness.as_deref() == Some("claude"),
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| this.select_dispatch_harness("claude", cx))),
            )
            .child(
                review_action(
                    "board-dispatch-confirm",
                    "Confirm dispatch",
                    self.dispatch_harness.is_some() && !self.dispatching,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| this.confirm_dispatch(cx))),
            )
    }

    fn render_detail(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.selected_card()?;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().child(format!("{} — {}", card.task_id, card.title)));
        if !model::is_pending_review(&card) {
            if card.display == "ready" && card.live_dispatch.is_none() {
                let id = card.task_id.to_string();
                panel = panel.child(
                    review_action(format!("board-dispatch-{id}"), "Dispatch", true, p)
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_dispatch(&id, cx))),
                );
            }
            if self.dispatch_task.as_deref() == Some(card.task_id.as_str()) {
                panel = panel.child(self.render_dispatch(p, cx));
            }
            return Some(panel.into_any_element());
        }
        let can_reject = self.reject_enabled(cx);
        panel = panel.child(
            div()
                .flex()
                .gap_2()
                .child(
                    review_action("board-accept", "Accept", true, p)
                        .debug_selector(|| "board-accept".into())
                        .on_click(cx.listener(|this, _, _, cx| this.accept(false, cx))),
                )
                .child(
                    review_action("board-accept-merge", "Accept and merge", true, p)
                        .debug_selector(|| "board-accept-merge".into())
                        .on_click(cx.listener(|this, _, _, cx| this.accept(true, cx))),
                ),
        );
        if self.input_target == Some(InputTarget::Reject) {
            panel = panel.child(self.input.clone());
        } else {
            panel = panel.child(
                review_action("board-feedback", "Write feedback", true, p).on_click(cx.listener(
                    |this, _, _, cx| this.set_input_target(Some(InputTarget::Reject), cx),
                )),
            );
        }
        let reject = review_action("board-reject", "Reject", can_reject, p)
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
                    DiffKind::Added => (p.added_background(), p.text),
                    DiffKind::Removed => (p.removed_background(), p.text),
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
