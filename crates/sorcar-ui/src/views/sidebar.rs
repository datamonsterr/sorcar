//! Left (workspaces) and right (explorer / source control) sidebar views.
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px, rgb};

use crate::model::shell::sidebar::StatusGlyph;
use crate::model::shell::theme::Palette;
use crate::views::shell::{RightSidebarTab, Shell, SidebarPrompt};

/// Renders the interactive left workspace sidebar wired to [`Shell`].
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
pub(crate) fn render_left_sidebar(
    shell: &Shell,
    theme: &Palette,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let mut root = div()
        .id("left-sidebar")
        .debug_selector(|| "left-sidebar".to_owned())
        .w(px(240.0))
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .bg(rgb(theme.panel))
        .border_r_1()
        .border_color(rgb(theme.border))
        .text_color(rgb(theme.text))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_color(rgb(theme.muted_text)).child("WORKSPACES"))
                .child(
                    div()
                        .id("add-project-btn")
                        .debug_selector(|| "add-project-button".to_owned())
                        .px_2()
                        .py_1()
                        .bg(rgb(theme.bg))
                        .border_1()
                        .border_color(rgb(theme.border))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_sidebar_prompt(SidebarPrompt::AddProject, cx);
                        }))
                        .child("+ Add Project"),
                ),
        );

    if let Some(prompt_el) = render_sidebar_prompt(shell, theme, cx) {
        root = root.child(prompt_el);
    }

    let model = shell.sidebar_model();
    if model.groups.is_empty() {
        root = root.child(
            div()
                .py_2()
                .text_color(rgb(theme.muted_text))
                .child("No projects yet"),
        );
    }

    for group in &model.groups {
        let project_id = group.project.id.clone();
        let new_ws_selector = format!("new-ws-{}", group.project.id.as_str());
        let mut section = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pt_2()
                .child(
                    div()
                        .text_color(rgb(theme.muted_text))
                        .child(group.project.name.clone()),
                )
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "new-ws-el-{}",
                            group.project.id.as_str()
                        )))
                        .debug_selector(move || new_ws_selector.clone())
                        .px_1()
                        .cursor_pointer()
                        .text_color(rgb(theme.accent))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_sidebar_prompt(
                                SidebarPrompt::NewWorkspace(project_id.clone()),
                                cx,
                            );
                        }))
                        .child("+ New"),
                ),
        );

        for row in &group.rows {
            let ws_id = row.workspace.id.clone();
            let remove_id = row.workspace.id.clone();
            let row_selector = format!("ws-row-{}", row.workspace.id.as_str());
            let remove_selector = format!("ws-remove-{}", row.workspace.id.as_str());
            let glyph = match row.status {
                StatusGlyph::None => "",
                StatusGlyph::Spinner => "◌ ",
                StatusGlyph::Question => "? ",
                StatusGlyph::Done => "✓ ",
                StatusGlyph::Error => "! ",
            };
            let active_marker = if row.active { "▸ " } else { "  " };
            let unread_dot = if row.unread { " ●" } else { "" };
            let missing_tag = if row.missing { " [missing]" } else { "" };
            let label = format!(
                "{active_marker}{glyph}{}{unread_dot}{missing_tag}{}",
                row.workspace.name,
                if row.workspace.is_so_owned() {
                    " [SO]"
                } else {
                    ""
                }
            );

            let mut row_view = div()
                .id(SharedString::from(format!(
                    "ws-row-el-{}",
                    row.workspace.id.as_str()
                )))
                .debug_selector(move || row_selector.clone())
                .flex()
                .items_center()
                .justify_between()
                .px_2()
                .py_1()
                .cursor_pointer()
                .bg(rgb(if row.active {
                    theme.selection
                } else {
                    theme.panel
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_workspace(&ws_id, cx);
                }))
                .child(label);

            if !row.workspace.is_main && !row.workspace.is_so_owned() {
                row_view = row_view.child(
                    div()
                        .id(SharedString::from(format!(
                            "ws-rm-el-{}",
                            row.workspace.id.as_str()
                        )))
                        .debug_selector(move || remove_selector.clone())
                        .px_1()
                        .text_color(rgb(theme.muted_text))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_sidebar_prompt(
                                SidebarPrompt::ConfirmRemoveWorkspace(remove_id.clone()),
                                cx,
                            );
                        }))
                        .child("×"),
                );
            }
            section = section.child(row_view);
        }
        root = root.child(section);
    }

    root.into_any_element()
}

#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
fn render_sidebar_prompt(
    shell: &Shell,
    theme: &Palette,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    match shell.sidebar_prompt() {
        SidebarPrompt::None => None,
        SidebarPrompt::AddProject => Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .bg(rgb(theme.bg))
                .border_1()
                .border_color(rgb(theme.border))
                .child("Add project path:")
                .child(shell.render_prompt_input())
                .child(prompt_buttons("Add", theme, cx))
                .into_any_element(),
        ),
        SidebarPrompt::NewWorkspace(_) => Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .bg(rgb(theme.bg))
                .border_1()
                .border_color(rgb(theme.border))
                .child("New workspace name:")
                .child(shell.render_prompt_input())
                .child(prompt_buttons("Create", theme, cx))
                .into_any_element(),
        ),
        SidebarPrompt::ConfirmRemoveWorkspace(ws_id) => {
            let confirm_id = ws_id.clone();
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .bg(rgb(theme.bg))
                    .border_1()
                    .border_color(rgb(theme.removed))
                    .child(format!("Remove workspace {}?", ws_id.as_str()))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("confirm-remove-ws")
                                    .debug_selector(|| "confirm-remove-ws".to_owned())
                                    .px_2()
                                    .py_1()
                                    .bg(rgb(theme.removed))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = this.remove_workspace(&confirm_id, false, cx);
                                        this.dismiss_sidebar_prompt(cx);
                                    }))
                                    .child("Remove"),
                            )
                            .child(
                                div()
                                    .id("cancel-remove-ws")
                                    .px_2()
                                    .py_1()
                                    .bg(rgb(theme.panel))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dismiss_sidebar_prompt(cx);
                                    }))
                                    .child("Cancel"),
                            ),
                    )
                    .into_any_element(),
            )
        }
        SidebarPrompt::RenameFile(path) => Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .bg(rgb(theme.bg))
                .border_1()
                .border_color(rgb(theme.border))
                .child(format!(
                    "Rename {}:",
                    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
                ))
                .child(shell.render_prompt_input())
                .child(prompt_buttons("Rename", theme, cx))
                .into_any_element(),
        ),
        SidebarPrompt::NewFile => Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .bg(rgb(theme.bg))
                .border_1()
                .border_color(rgb(theme.border))
                .child("New file relative path:")
                .child(shell.render_prompt_input())
                .child(prompt_buttons("Create", theme, cx))
                .into_any_element(),
        ),
    }
}

fn prompt_buttons(
    confirm_label: &'static str,
    theme: &Palette,
    cx: &mut Context<Shell>,
) -> AnyElement {
    div()
        .flex()
        .gap_2()
        .child(
            div()
                .id("sidebar-prompt-confirm")
                .px_2()
                .py_1()
                .bg(rgb(theme.accent))
                .text_color(rgb(0xffffff))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.submit_sidebar_prompt(cx);
                }))
                .child(confirm_label),
        )
        .child(
            div()
                .id("sidebar-prompt-cancel")
                .px_2()
                .py_1()
                .bg(rgb(theme.panel))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dismiss_sidebar_prompt(cx);
                }))
                .child("Cancel"),
        )
        .into_any_element()
}

/// Renders the two-tab right sidebar (Explorer and Source Control).
pub(crate) fn render_right_sidebar(
    shell: &Shell,
    theme: &Palette,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let active_tab = shell.right_sidebar_tab();
    let header = div()
        .flex()
        .border_b_1()
        .border_color(rgb(theme.border))
        .child(
            div()
                .id("right-tab-explorer-el")
                .debug_selector(|| "right-tab-explorer".to_owned())
                .flex_1()
                .px_2()
                .py_2()
                .cursor_pointer()
                .bg(rgb(if active_tab == RightSidebarTab::Explorer {
                    theme.bg
                } else {
                    theme.panel
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_right_sidebar_tab(RightSidebarTab::Explorer, cx);
                }))
                .child("EXPLORER"),
        )
        .child(
            div()
                .id("right-tab-source-control-el")
                .debug_selector(|| "right-tab-source-control".to_owned())
                .flex_1()
                .px_2()
                .py_2()
                .cursor_pointer()
                .bg(rgb(if active_tab == RightSidebarTab::SourceControl {
                    theme.bg
                } else {
                    theme.panel
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_right_sidebar_tab(RightSidebarTab::SourceControl, cx);
                }))
                .child("SOURCE CONTROL"),
        );

    let body: AnyElement = match active_tab {
        RightSidebarTab::Explorer => render_explorer(shell, theme, cx),
        RightSidebarTab::SourceControl => {
            if let Some(panel) = shell.source_control_panel() {
                div()
                    .id("right-source-control-body")
                    .debug_selector(|| "right-source-control-body".to_owned())
                    .flex_1()
                    .min_h_0()
                    .child(panel.clone())
                    .into_any_element()
            } else {
                div()
                    .id("right-source-control-empty")
                    .debug_selector(|| "right-source-control-body".to_owned())
                    .p_3()
                    .text_color(rgb(theme.muted_text))
                    .child("No git repository active")
                    .into_any_element()
            }
        }
    };

    div()
        .id("right-sidebar")
        .debug_selector(|| "right-sidebar".to_owned())
        .w(px(280.0))
        .flex()
        .flex_col()
        .bg(rgb(theme.panel))
        .border_l_1()
        .border_color(rgb(theme.border))
        .text_color(rgb(theme.text))
        .child(header)
        .child(body)
        .into_any_element()
}

#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
fn render_explorer(shell: &Shell, theme: &Palette, cx: &mut Context<Shell>) -> AnyElement {
    let mut list = div()
        .id("right-explorer-body")
        .debug_selector(|| "right-explorer-body".to_owned())
        .flex()
        .flex_col()
        .flex_1()
        .p_2()
        .gap_1()
        .child(
            div()
                .flex()
                .justify_between()
                .pb_1()
                .child(div().text_color(rgb(theme.muted_text)).child("Files"))
                .child(
                    div()
                        .id("explorer-new-file")
                        .px_1()
                        .cursor_pointer()
                        .text_color(rgb(theme.accent))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_sidebar_prompt(SidebarPrompt::NewFile, cx);
                        }))
                        .child("+ File"),
                ),
        );

    let root = shell.active_workspace_root();
    if shell.explorer_entries().is_empty() {
        list = list.child(
            div()
                .py_2()
                .text_color(rgb(theme.muted_text))
                .child("No files"),
        );
    }
    for entry in shell.explorer_entries() {
        let rel = entry.path.clone();
        let selector = format!("explorer-entry-{rel}");
        let is_dir = entry.is_directory;
        let full_path = root.as_ref().map(|r| r.join(&entry.path));
        let click_path = full_path.clone();
        let rename_path = full_path.clone();
        let delete_path = full_path.clone();
        let prefix = if is_dir { "▸ " } else { "  " };
        let mut row = div()
            .id(SharedString::from(format!("exp-el-{rel}")))
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .justify_between()
            .px_1()
            .py_1()
            .cursor_pointer()
            .text_color(rgb(if entry.ignored {
                theme.muted_text
            } else {
                theme.text
            }))
            .child(format!("{prefix}{}", entry.path));

        if !is_dir && let Some(path) = click_path {
            row = row.on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                let preview = event.click_count() < 2;
                let _ = this.open_file(&path, preview, cx);
            }));
            if let (Some(rpath), Some(dpath)) = (rename_path, delete_path) {
                let ren_sel = format!("explorer-rename-{rel}");
                let del_sel = format!("explorer-delete-{rel}");
                row = row.child(
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            div()
                                .id(SharedString::from(format!("exp-ren-{rel}")))
                                .debug_selector(move || ren_sel.clone())
                                .px_1()
                                .text_color(rgb(theme.muted_text))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.open_sidebar_prompt(
                                        SidebarPrompt::RenameFile(rpath.clone()),
                                        cx,
                                    );
                                }))
                                .child("R"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("exp-del-{rel}")))
                                .debug_selector(move || del_sel.clone())
                                .px_1()
                                .text_color(rgb(theme.removed))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let _ = this.delete_file(&dpath, cx);
                                }))
                                .child("×"),
                        ),
                );
            }
        }
        list = list.child(row);
    }

    list.into_any_element()
}

/// Renders the static workspace sidebar placeholder.
pub fn left_sidebar() -> AnyElement {
    div()
        .w(px(220.0))
        .flex()
        .flex_col()
        .p_3()
        .bg(rgb(0x252526))
        .child("WORKSPACES")
        .child(div().py_2().child("+ Add Project"))
        .into_any_element()
}

/// Renders the static right sidebar placeholder.
pub fn right_sidebar() -> AnyElement {
    div()
        .w(px(240.0))
        .flex()
        .flex_col()
        .p_3()
        .bg(rgb(0x252526))
        .child("EXPLORER")
        .child("SOURCE CONTROL")
        .into_any_element()
}
