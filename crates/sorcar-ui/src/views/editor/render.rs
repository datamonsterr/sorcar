//! Editor rendering and local presentation helpers.

use super::{ACCENT, BACKGROUND, ERROR, EditorView, FOREGROUND, MUTED, Save, color_for};
use crate::model::{
    editor::DocumentState,
    highlight::{self, Language},
};
use gpui::{
    Context, ElementInputHandler, Render, StatefulInteractiveElement, Window, actions, div,
    prelude::*, px, rgb,
};

actions!(
    sorcar_editor_compare,
    [
        #[doc = "Close the conflict comparison."]
        CloseCompare
    ]
);

impl Render for EditorView {
    #[expect(
        clippy::too_many_lines,
        reason = "QUAL-010: existing long function; split it when it next changes"
    )]
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let language = Language::from_path(self.document.path());
        let mut root = div()
            .key_context("Editor")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(FOREGROUND))
            .on_action(cx.listener(Self::action_backspace))
            .on_action(cx.listener(Self::action_delete))
            .on_action(cx.listener(Self::action_enter))
            .on_action(cx.listener(Self::action_left))
            .on_action(cx.listener(Self::action_right))
            .on_action(cx.listener(Self::action_up))
            .on_action(cx.listener(Self::action_down))
            .on_action(cx.listener(Self::action_home))
            .on_action(cx.listener(Self::action_end))
            .on_action(cx.listener(Self::action_undo))
            .on_action(cx.listener(Self::action_redo))
            .on_action(cx.listener(Self::action_save));
        if let Some(notice) = self.document.notice() {
            root = root.child(
                div()
                    .p_2()
                    .text_color(rgb(0xe2c08d))
                    .child(notice.to_owned()),
            );
        }
        if let Some((buffer, disk)) = self.compare_texts.as_ref() {
            root = root.child(
                div()
                    .flex()
                    .gap_2()
                    .p_2()
                    .child("Compare changes")
                    .child(button(
                        "Close",
                        cx.listener(|this, _, _, cx| {
                            this.compare_texts = None;
                            cx.notify();
                        }),
                    )),
            );
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().p_2().child("Buffer"))
                    .child(text_panel("compare-buffer", buffer, 0x24402f))
                    .child(div().p_2().child("Disk"))
                    .child(text_panel("compare-disk", disk, 0x4b2727)),
            );
            return root;
        }
        if let DocumentState::Conflict { .. } = self.document.state() {
            root = root.child(
                div()
                    .flex()
                    .gap_2()
                    .p_2()
                    .child("File changed on disk")
                    .child(button(
                        "Reload",
                        cx.listener(|this, _, _, cx| this.reload(cx)),
                    ))
                    .child(button("Keep", cx.listener(|this, _, _, cx| this.keep(cx))))
                    .child(button(
                        "Compare",
                        cx.listener(|this, _, _, cx| {
                            this.compare_texts = this
                                .document
                                .compare_texts()
                                .map(|(buffer, disk)| (buffer.to_owned(), disk.to_owned()));
                            cx.notify();
                        }),
                    )),
            );
        }
        if self.document.state() == DocumentState::Deleted {
            root = root.child(
                div()
                    .p_2()
                    .child("File deleted on disk")
                    .child(button("Keep", cx.listener(|this, _, _, cx| this.keep(cx)))),
            );
        }
        if let Some(error) = &self.last_error {
            root = root.child(div().p_2().text_color(rgb(ERROR)).child(error.clone()));
        }
        root = root.child(
            div()
                .id("editor-text")
                .flex()
                .flex_col()
                .on_action(cx.listener(|this, _: &Save, _, cx| this.save(cx))),
        );
        // The input handler is attached to the editor's element by ElementInputHandler in render.
        let content = self.text().to_owned();
        let mut rows = div().flex().flex_col().p_2();
        for (index, line) in content.split('\n').enumerate() {
            let (spans, _) = highlight::highlight_line(
                language.unwrap_or(Language::Markdown),
                Default::default(),
                line,
            );
            let colored = spans
                .into_iter()
                .map(|span| {
                    div()
                        .text_color(rgb(color_for(span.kind)))
                        .child(line[span.range].to_owned())
                })
                .collect::<Vec<_>>();
            rows = rows.child(
                div()
                    .flex()
                    .min_h(px(22.))
                    .child(
                        div()
                            .w(px(48.))
                            .text_color(rgb(MUTED))
                            .child(format!("{:>4}", index + 1)),
                    )
                    .children(colored),
            );
        }
        rows = rows.child(div().text_color(rgb(ACCENT)).child(format!(
            "{}:{}",
            self.document.buffer().cursor().line + 1,
            self.document.buffer().cursor().col + 1
        )));
        let focus_handle = self.focus_handle.clone();
        let entity = cx.entity();
        root.child(rows).child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    window.handle_input(
                        &focus_handle,
                        ElementInputHandler::new(bounds, entity.clone()),
                        cx,
                    );
                },
            )
            .size_full(),
        )
    }
}

fn button(
    label: &'static str,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(label)
        .debug_selector(|| label.to_owned())
        .px_2()
        .py_1()
        .bg(rgb(0x333333))
        .on_click(click)
        .child(label)
}
fn text_panel(id: &'static str, text: &str, color: u32) -> impl IntoElement {
    let mut rows = div()
        .id(id)
        .debug_selector(|| id.to_owned())
        .flex()
        .flex_col()
        .bg(rgb(color));
    for (index, line) in text.split('\n').enumerate() {
        rows = rows.child(
            div()
                .flex()
                .child(
                    div()
                        .w(px(48.))
                        .text_color(rgb(MUTED))
                        .child(format!("{:>4}", index + 1)),
                )
                .child(line.to_owned()),
        );
    }
    rows
}
