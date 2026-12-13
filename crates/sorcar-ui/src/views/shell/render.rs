//! GPUI [`Render`] implementation for [`Shell`].
use gpui::{Context, Focusable, IntoElement, Render, Window, div, prelude::*, px, rgb};

use crate::model::keymap::Action;
use crate::views::keys;
use crate::views::pane::render_pane_tree;
use crate::views::sidebar::{render_left_sidebar, render_right_sidebar};
use crate::views::status_bar::themed_status_bar;
use sorcar_ui_kit::{ToastView, theme::Palette};

use super::{OverlayMode, Shell};

impl Render for Shell {
    #[expect(
        clippy::too_many_lines,
        reason = "QUAL-010: existing long function; split it when it next changes"
    )]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.workspace_reads.source_control_dirty {
            self.sync_source_control(cx);
        }
        window.set_rem_size(px(16.0 * self.zoom_scale));

        if self.pending_overlay_focus {
            self.pending_overlay_focus = false;
            if let Some(overlay) = &self.palette_overlay {
                let handle = overlay.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
        }
        if self.pending_prompt_focus {
            self.pending_prompt_focus = false;
            if let Some(input) = &self.prompt_input {
                let handle = input.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
        }

        let focus_handle = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let theme = Palette::current(window, cx);
        if self.theme != theme {
            self.theme = theme.clone();
            if let Some(overlay) = &self.palette_overlay {
                overlay.update(cx, |overlay, cx| overlay.set_palette(theme.clone(), cx));
            }
        }

        let mut root = div()
            .id("shell-root")
            .relative()
            .track_focus(&focus_handle)
            .key_context("Shell")
            .on_action(cx.listener(|this, _: &keys::NewTerminal, window, cx| {
                this.run_keymap_action(Action::NewTerminal, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::CloseTab, window, cx| {
                this.run_keymap_action(Action::CloseTab, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::GoToFile, window, cx| {
                this.run_keymap_action(Action::GoToFile, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::CommandPalette, window, cx| {
                this.run_keymap_action(Action::CommandPalette, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::Save, window, cx| {
                this.run_keymap_action(Action::Save, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::NewWorkspace, window, cx| {
                this.run_keymap_action(Action::NewWorkspace, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SelectWorkspace1, window, cx| {
                this.run_keymap_action(Action::SelectWorkspace(1), Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SelectWorkspace2, window, cx| {
                this.run_keymap_action(Action::SelectWorkspace(2), Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SelectWorkspace3, window, cx| {
                this.run_keymap_action(Action::SelectWorkspace(3), Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SelectWorkspace4, window, cx| {
                this.run_keymap_action(Action::SelectWorkspace(4), Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SelectWorkspace5, window, cx| {
                this.run_keymap_action(Action::SelectWorkspace(5), Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SelectWorkspace6, window, cx| {
                this.run_keymap_action(Action::SelectWorkspace(6), Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SelectWorkspace7, window, cx| {
                this.run_keymap_action(Action::SelectWorkspace(7), Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SelectWorkspace8, window, cx| {
                this.run_keymap_action(Action::SelectWorkspace(8), Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SelectWorkspace9, window, cx| {
                this.run_keymap_action(Action::SelectWorkspace(9), Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SplitRight, window, cx| {
                this.run_keymap_action(Action::SplitRight, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SplitDown, window, cx| {
                this.run_keymap_action(Action::SplitDown, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::FocusNextPane, window, cx| {
                this.run_keymap_action(Action::FocusNextPane, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::FocusPrevPane, window, cx| {
                this.run_keymap_action(Action::FocusPrevPane, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::ReopenClosedTab, window, cx| {
                this.run_keymap_action(Action::ReopenClosedTab, Some(window), cx);
            }))
            .on_action(
                cx.listener(|this, _: &keys::ToggleLeftSidebar, window, cx| {
                    this.run_keymap_action(Action::ToggleLeftSidebar, Some(window), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &keys::ToggleRightSidebar, window, cx| {
                    this.run_keymap_action(Action::ToggleRightSidebar, Some(window), cx);
                }),
            )
            .on_action(cx.listener(|this, _: &keys::NextWorkspace, window, cx| {
                this.run_keymap_action(Action::NextWorkspace, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::PrevWorkspace, window, cx| {
                this.run_keymap_action(Action::PrevWorkspace, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::Find, window, cx| {
                this.run_keymap_action(Action::Find, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::Replace, window, cx| {
                this.run_keymap_action(Action::Replace, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::Undo, window, cx| {
                this.run_keymap_action(Action::Undo, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::Redo, window, cx| {
                this.run_keymap_action(Action::Redo, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::ZoomIn, window, cx| {
                this.run_keymap_action(Action::ZoomIn, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::ZoomOut, window, cx| {
                this.run_keymap_action(Action::ZoomOut, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &keys::ZoomReset, window, cx| {
                this.run_keymap_action(Action::ZoomReset, Some(window), cx);
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme.bg))
            .text_color(rgb(theme.text))
            .child(
                div()
                    .id("titlebar")
                    .debug_selector(|| "titlebar".to_owned())
                    .px_3()
                    .py_1()
                    .bg(rgb(theme.panel))
                    .border_b_1()
                    .border_color(rgb(theme.border))
                    .child(Shell::title()),
            );

        if let Some(notice) = &self.notice {
            root = root.child(ToastView::render(
                "shell-notice",
                notice.clone(),
                false,
                &theme,
            ));
        }

        if let Some(message) = &self.inline_message {
            root = root.child(ToastView::render(
                "shell-inline-message",
                message.clone(),
                true,
                &theme,
            ));
        }

        if self.workspace_pending {
            root = root.child(div().px_3().py_1().child("Updating workspaces…"));
        }

        let mut body = div().flex().flex_1().min_h_0().min_w_0();
        if self.left_visible {
            body = body.child(render_left_sidebar(self, &theme, cx));
        }

        let layout_root = self.layout.root.clone();
        body = body.child(render_pane_tree(self, &layout_root, &theme, window, cx));

        if self.right_visible {
            let custom_right = self
                .right_sidebar_content
                .as_mut()
                .map(|content| content.render_sidebar(window, cx));
            body =
                body.child(custom_right.unwrap_or_else(|| render_right_sidebar(self, &theme, cx)));
        }

        let active_ws = self.active_workspace();
        let ws_label = active_ws
            .as_ref()
            .map(|ws| ws.name.clone())
            .unwrap_or_else(|| self.workspace_id.clone());
        let branch_label = active_ws
            .as_ref()
            .and_then(|ws| ws.branch.clone())
            .unwrap_or_else(|| "no branch".to_owned());

        root = root.child(body).child(themed_status_bar(
            &ws_label,
            &branch_label,
            self,
            &theme,
            cx,
        ));

        if self.overlay_mode != OverlayMode::None
            && let Some(overlay) = &self.palette_overlay
        {
            root = root.child(overlay.clone());
        }

        root
    }
}
