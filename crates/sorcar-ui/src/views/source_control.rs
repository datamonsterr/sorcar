//! GPUI source-control panel.

use std::{ops::Range, sync::Arc};

use gpui::{
    App, Bounds, Context, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, Render, StatefulInteractiveElement, UTF16Selection, Window, actions,
    div, prelude::*, rgb,
};
use sorcar_core::error::Result;
use sorcar_git::{
    commit::CommitResult,
    runner::Git,
    status::{GitStatus, read_status},
};

use crate::model::source_control::{
    ChangeSection, CliGitOps, SourceControlController, SourceControlModel,
};

const BACKGROUND: u32 = 0x1e1e1e;
const FOREGROUND: u32 = 0xd4d4d4;

/// Event requesting that the shell opens a diff tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenDiff {
    /// Repository relative file path.
    pub path: String,
    /// Whether the selected diff is staged.
    pub staged: bool,
}

/// Source-control panel view.
pub struct SourceControlPanel {
    controller: SourceControlController,
    focus_handle: FocusHandle,
    error: Option<String>,
    message_focus: FocusHandle,
    message_input: Entity<CommitMessageInput>,
}

impl EventEmitter<OpenDiff> for SourceControlPanel {}

impl SourceControlPanel {
    /// Create a panel from a controller.
    pub fn new(controller: SourceControlController, cx: &mut Context<Self>) -> Self {
        let message_input = cx.new(CommitMessageInput::new);
        let message_focus = message_input.read(cx).focus_handle.clone();
        Self {
            controller,
            focus_handle: cx.focus_handle(),
            error: None,
            message_focus,
            message_input,
        }
    }
    /// Create a panel from an initial repository status and Git working directory.
    pub fn from_git(status: GitStatus, git: Git, cx: &mut Context<Self>) -> Self {
        Self::new(
            SourceControlController::new(status, Arc::new(CliGitOps::new(git))),
            cx,
        )
    }
    /// Current panel model.
    pub fn model(&self) -> &SourceControlModel {
        &self.controller.model
    }
    /// Panel title.
    pub fn title(&self) -> &'static str {
        "Source Control"
    }
    /// Stage one path and refresh status.
    pub fn stage_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let result = self.controller.stage_row(path);
        self.apply(result, cx);
    }
    /// Unstage one path and refresh status.
    pub fn unstage_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let result = self.controller.unstage_row(path);
        self.apply(result, cx);
    }
    /// Stage all worktree changes.
    pub fn stage_all(&mut self, cx: &mut Context<Self>) {
        let result = self.controller.stage_all();
        self.apply(result, cx);
    }
    /// Unstage all index changes.
    pub fn unstage_all(&mut self, cx: &mut Context<Self>) {
        let result = self.controller.unstage_all();
        self.apply(result, cx);
    }
    /// Update the commit message field.
    pub fn set_commit_message(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let message = message.into();
        self.controller.model.commit_message = message.clone();
        self.message_input.update(cx, |input, cx| {
            input.text = message;
            cx.notify();
        });
        cx.notify();
    }
    /// Commit staged changes using the current message.
    pub fn commit(&mut self, cx: &mut Context<Self>) -> Result<CommitResult> {
        let result = self.controller.commit();
        if let Err(error) = &result {
            self.error = Some(error.to_string());
        } else {
            self.error = None;
        }
        cx.notify();
        result
    }
    /// Refresh the panel from Git.
    pub fn refresh(&mut self, git: &Git, cx: &mut Context<Self>) -> Result<()> {
        let status = read_status(git, 1000).map_err(sorcar_core::error::CoreError::from)?;
        self.controller =
            SourceControlController::new(status, Arc::new(CliGitOps::new(git.clone())));
        cx.notify();
        Ok(())
    }
    fn apply(&mut self, result: Result<()>, cx: &mut Context<Self>) {
        self.error = result.err().map(|error| error.to_string());
        cx.notify();
    }
    /// Emit an event requesting a diff tab for a path.
    pub fn open_path_diff(&mut self, path: String, staged: bool, cx: &mut Context<Self>) {
        let _ = self.controller.model.select(path.clone());
        cx.emit(OpenDiff { path, staged });
    }
}

impl Focusable for SourceControlPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SourceControlPanel {
    #[expect(
        clippy::too_many_lines,
        reason = "QUAL-010: existing long function; split it when it next changes"
    )]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = &self.controller.model;
        let branch = model
            .branch
            .name
            .clone()
            .unwrap_or_else(|| "(detached)".into());
        let mut root = div()
            .key_context("SourceControl")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(FOREGROUND))
            .child(
                div()
                    .p_3()
                    .child(format!(
                        "{branch}  ↑{} ↓{}",
                        model.branch.ahead, model.branch.behind
                    ))
                    .child(format!("  {:?}", model.primary_action)),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .p_2()
                    .child(button(
                        "Stage All",
                        cx.listener(|this, _, _, cx| this.stage_all(cx)),
                    ))
                    .child(button(
                        "Unstage All",
                        cx.listener(|this, _, _, cx| this.unstage_all(cx)),
                    )),
            );
        for (section, label) in [
            (ChangeSection::Conflicts, "Conflicts"),
            (ChangeSection::Staged, "Staged Changes"),
            (ChangeSection::Changes, "Changes"),
        ] {
            root = root.child(div().p_2().child(label));
            for row in model.rows.iter().filter(|row| row.section == section) {
                let path = row.path.clone();
                let staged = section == ChangeSection::Staged;
                let mut row_view = div()
                    .id(format!("diff-row-{path}"))
                    .debug_selector({
                        let path = path.clone();
                        move || format!("diff-row-{path}")
                    })
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .on_click(cx.listener({
                        let path = path.clone();
                        move |this, _, _, cx| this.open_path_diff(path.clone(), staged, cx)
                    }))
                    .child(
                        div()
                            .flex_grow_1()
                            .child(format!("{}  {}", row.label, path)),
                    );
                if staged {
                    let unstage_path = row.path.clone();
                    row_view = row_view.child(button(
                        "−",
                        cx.listener(move |this, _, _, cx| this.unstage_path(&unstage_path, cx)),
                    ));
                } else {
                    let stage_path = row.path.clone();
                    row_view = row_view.child(button(
                        "+",
                        cx.listener(move |this, _, _, cx| this.stage_path(&stage_path, cx)),
                    ));
                }
                root = root.child(row_view);
            }
        }
        root = root.child(
            div()
                .flex()
                .gap_2()
                .p_2()
                .child(self.message_input.clone())
                .child(button(
                    "Commit",
                    cx.listener(|this, _, _, cx| {
                        let _ = this.commit(cx);
                    }),
                )),
        );
        if !model.can_commit() {
            root = root.child(
                div()
                    .px_2()
                    .text_color(rgb(0x858585))
                    .child("Commit requires a message and staged changes"),
            );
        }
        if let Some(error) = &self.error {
            root = root.child(div().px_2().text_color(rgb(0xf48771)).child(error.clone()));
        }
        let focus = self.message_focus.clone();
        let input = self.message_input.clone();
        root.child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    window.handle_input(
                        &focus,
                        ElementInputHandler::new(bounds, input.clone()),
                        cx,
                    );
                },
            )
            .h(gpui::px(32.)),
        )
    }
}

fn button(
    label: &'static str,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(label)
        .px_2()
        .py_1()
        .bg(rgb(0x333333))
        .on_click(click)
        .child(label)
}

/// Editable commit message input backing the panel field.
pub struct CommitMessageInput {
    text: String,
    focus_handle: FocusHandle,
}
impl CommitMessageInput {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            focus_handle: cx.focus_handle(),
        }
    }
}
impl Focusable for CommitMessageInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
actions!(
    sorcar_commit_message,
    [
        #[doc = "Delete the previous commit message character."]
        CommitBackspace
    ]
);
impl EntityInputHandler for CommitMessageInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let start = range.start.min(self.text.len());
        let end = range.end.min(self.text.len());
        actual.replace(start..end);
        Some(self.text[start..end].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.text.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn set_selected_text_range(&mut self, _: Range<usize>, _: &mut Window, _: &mut Context<Self>) {}
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.unwrap_or(self.text.len()..self.text.len());
        let start = range.start.min(self.text.len());
        let end = range.end.min(self.text.len());
        self.text.replace_range(start..end, text);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range, text, window, cx);
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<gpui::Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<gpui::Pixels>> {
        Some(bounds)
    }
    fn character_index_for_point(
        &mut self,
        _: gpui::Point<gpui::Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }
}
impl Render for CommitMessageInput {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("commit-message")
            .track_focus(&self.focus_handle)
            .flex_grow_1()
            .border_1()
            .border_color(rgb(0x454545))
            .px_2()
            .child(if self.text.is_empty() {
                "Commit message".to_owned()
            } else {
                self.text.clone()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use std::fs;

    fn repo() -> (tempfile::TempDir, Git, GitStatus) {
        let dir = tempfile::tempdir().expect("temp repo");
        let run = |args: &[&str]| {
            let output = sorcar_git::test_repo::hermetic_git()
                .current_dir(dir.path())
                .args(args)
                .output()
                .expect("run git");
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(&["init", "-q", "-b", "main"]);
        // The panel commits through its own runner, so pin its repo-local settings.
        for (key, value) in [
            ("user.name", "Sorcar Test"),
            ("user.email", "test@sorcar.invalid"),
            ("core.autocrlf", "false"),
            ("commit.gpgsign", "false"),
        ] {
            run(&["config", key, value]);
        }
        fs::write(dir.path().join("README.md"), "base\n").expect("file");
        run(&["add", "README.md"]);
        run(&["commit", "-m", "initial", "-q"]);
        fs::write(dir.path().join("README.md"), "changed\n").expect("modify");
        let git = Git::new(dir.path());
        let status = read_status(&git, 100).expect("status");
        (dir, git, status)
    }

    #[gpui::test]
    fn git_005_view_stage_and_unstage_buttons(cx: &mut TestAppContext) {
        let (_dir, git, status) = repo();
        let (panel, visual) =
            cx.add_window_view(|_, cx| SourceControlPanel::from_git(status, git, cx));
        panel.update(visual, |panel, cx| panel.stage_path("README.md", cx));
        assert_eq!(
            panel.read_with(visual, |panel, _| panel.model().counts.staged),
            1
        );
        panel.update(visual, |panel, cx| panel.unstage_path("README.md", cx));
        assert_eq!(
            panel.read_with(visual, |panel, _| panel.model().counts.changes),
            1
        );
    }

    #[gpui::test]
    fn git_015_view_row_click_emits_open_diff(cx: &mut TestAppContext) {
        use gpui::Modifiers;
        let (_dir, git, status) = repo();
        let (panel, visual) =
            cx.add_window_view(|_, cx| SourceControlPanel::from_git(status, git, cx));
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::<OpenDiff>::new()));
        let capture = events.clone();
        let _subscription = visual.update(|_, app| {
            app.subscribe(&panel, move |_, event: &OpenDiff, _| {
                capture.borrow_mut().push(event.clone())
            })
        });
        visual.run_until_parked();
        let bounds = visual
            .debug_bounds("diff-row-README.md")
            .expect("row bounds");
        visual.simulate_click(bounds.center(), Modifiers::default());
        assert_eq!(
            *events.borrow(),
            vec![OpenDiff {
                path: "README.md".to_owned(),
                staged: false
            }]
        );
    }

    #[gpui::test]
    fn git_007_view_commit_button(cx: &mut TestAppContext) {
        let (_dir, git, status) = repo();
        let (panel, visual) =
            cx.add_window_view(|_, cx| SourceControlPanel::from_git(status, git, cx));
        panel.update(visual, |panel, cx| panel.stage_path("README.md", cx));
        panel.update(visual, |panel, cx| panel.set_commit_message("update", cx));
        let result = panel.update(visual, |panel, cx| panel.commit(cx));
        assert!(result.is_ok());
        assert_eq!(
            panel.read_with(visual, |panel, _| panel.model().counts.staged),
            0
        );
        assert_eq!(
            panel.read_with(visual, |panel, _| panel.model().commit_message.clone()),
            ""
        );
    }
}
