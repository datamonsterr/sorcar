//! Tab content integration (Editor, Diff, Terminal, Source Control) and file operations.
use std::collections::BTreeSet;
use std::path::Path;

use gpui::{AnyElement, App, Context, Window, div, prelude::*, rgb};
use std::sync::Arc;

use sorcar_core::ProjectKind;

use super::git_ops::RuntimeGitOps;
use crate::model::editor::{Document, OpenResult};
use crate::model::files::{
    FileModelError, PathChange, create_file as model_create_file, delete_to_trash,
    rename_file as model_rename_file,
};
use crate::model::files::{list_workspace_entries, normalize_path_string, paths_match};
use crate::model::layout::{
    CloseError, CloseOutcome, LayoutTabsExt, LayoutTreeExt, Tab, TabId, TabKind,
};
use crate::model::source_control::{CliGitOps, GitOps};
use crate::views::diff::DiffView;
use crate::views::editor::{DocumentSaved, EditorView};
use crate::views::source_control::{OpenDiff, SourceControlPanel};

use super::{Shell, tab_kind_key};
use crate::views::board::BoardView;
use crate::views::chat::{ChatView, ChatViewEvent};

const NO_RUNTIME: &str = "Runtime not connected";

impl Shell {
    /// Returns the display title for a tab, reflecting live dirty markers for editor tabs.
    pub(crate) fn tab_display_title(&self, tab: &Tab, cx: &App) -> String {
        if let TabKind::Editor { .. } = &tab.kind
            && let Some(editor) = self.editors.get(&tab.id)
        {
            return editor.read(cx).tab_title();
        }
        self.tab_labels
            .get(&format!("{:?}", tab.kind))
            .cloned()
            .unwrap_or_else(|| tab.title.clone())
    }

    /// Renders the active tab's content element inside a pane.
    pub(crate) fn render_active_tab(
        &mut self,
        active_tab: Option<&Tab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tab) = active_tab else {
            return div()
                .p_4()
                .text_color(rgb(self.theme.muted_text))
                .child("Empty pane")
                .into_any_element();
        };

        let key = tab_kind_key(&tab.kind);
        if let Some(custom) = self.tab_contents.get_mut(key) {
            return custom.render_tab(tab, window, cx);
        }

        self.ensure_tab_view(&tab.id, cx);

        match &tab.kind {
            TabKind::Editor { .. } => {
                if let Some(editor) = self.editors.get(&tab.id) {
                    div()
                        .flex_1()
                        .size_full()
                        .child(editor.clone())
                        .into_any_element()
                } else if let Some(msg) = self.editor_placeholders.get(&tab.id) {
                    div()
                        .p_4()
                        .text_color(rgb(self.theme.muted_text))
                        .child(msg.clone())
                        .into_any_element()
                } else {
                    div().p_4().child("Editor").into_any_element()
                }
            }
            TabKind::Diff { .. } => {
                if let Some(diff) = self.diffs.get(&tab.id) {
                    div()
                        .flex_1()
                        .size_full()
                        .child(diff.clone())
                        .into_any_element()
                } else {
                    div().p_4().child("Diff").into_any_element()
                }
            }
            TabKind::Terminal { .. } => {
                if let Some(terminal) = self.terminals.get(&tab.id) {
                    div()
                        .flex_1()
                        .size_full()
                        .child(terminal.clone())
                        .into_any_element()
                } else {
                    div().p_4().child("Terminal starting…").into_any_element()
                }
            }
            TabKind::SourceControl => {
                if let Some(panel) = &self.workspace_reads.source_control {
                    div()
                        .flex_1()
                        .size_full()
                        .child(panel.clone())
                        .into_any_element()
                } else {
                    div().p_4().child("Source Control").into_any_element()
                }
            }
            TabKind::Chat { .. } => match self.chats.get(&tab.id) {
                Some(chat) => div()
                    .flex_1()
                    .size_full()
                    .child(chat.clone())
                    .into_any_element(),
                None => div().p_4().child(NO_RUNTIME).into_any_element(),
            },
            TabKind::WorkerChat { .. } | TabKind::Agents | TabKind::Timeline { .. } => {
                match self.panels.workers.get(&tab.id) {
                    Some(v) => div().size_full().child(v.clone()).into_any_element(),
                    None => div().child(NO_RUNTIME).into_any_element(),
                }
            }
            TabKind::Settings => match self.panels.settings.get(&tab.id) {
                Some(v) => div().size_full().child(v.clone()).into_any_element(),
                None => div().child(NO_RUNTIME).into_any_element(),
            },
            TabKind::Board { .. } => match self.panels.boards.get(&tab.id) {
                Some(board) => div()
                    .flex_1()
                    .size_full()
                    .child(board.clone())
                    .into_any_element(),
                None => div().p_4().child(NO_RUNTIME).into_any_element(),
            },
            TabKind::Placeholder => div()
                .p_4()
                .text_color(rgb(self.theme.muted_text))
                .child("Empty pane")
                .into_any_element(),
        }
    }

    /// Opens a terminal tab in the focused pane and creates its [`TerminalPane`] view.
    pub fn open_terminal(&mut self, cwd: impl Into<String>, cx: &mut Context<Self>) -> TabId {
        let id = self.new_terminal(cwd);
        self.ensure_tab_view(&id, cx);
        cx.notify();
        id
    }

    /// Opens a file in an editor tab following EDIT-007 (reuse open tab, replace preview tab).
    pub fn open_file(
        &mut self,
        path: impl AsRef<Path>,
        preview: bool,
        cx: &mut Context<Self>,
    ) -> Result<TabId, FileModelError> {
        let path_str = normalize_path_string(path.as_ref());

        // Check whether this file is already open in any pane (EDIT-007).
        if let Some((pane_id, existing_id)) = self.find_editor_tab_by_path(&path_str) {
            self.layout.focused_pane = pane_id.clone();
            if let Some(pane) = self.layout.panes.get_mut(&pane_id) {
                pane.active_tab = Some(existing_id.clone());
                if !preview
                    && let Some(tab) = pane.tabs.iter_mut().find(|t| t.id == existing_id)
                    && let TabKind::Editor { preview: p, .. } = &mut tab.kind
                {
                    *p = false;
                }
            }
            self.ensure_tab_view(&existing_id, cx);
            cx.notify();
            return Ok(existing_id);
        }

        // Capture any preview tab that Layout::open_editor will replace so we drop its EditorView.
        let replaced_preview = if preview {
            self.layout
                .panes
                .get(&self.layout.focused_pane)
                .and_then(|pane| {
                    pane.tabs
                        .iter()
                        .find(|t| matches!(t.kind, TabKind::Editor { preview: true, .. }))
                        .map(|t| t.id.clone())
                })
        } else {
            None
        };

        let new_id = self.next_tab_id("editor");
        let tab_id = self.layout.open_editor(path_str, preview, new_id);
        if let Some(old_id) = replaced_preview
            && old_id != tab_id
        {
            self.editors.remove(&old_id);
            self.editor_placeholders.remove(&old_id);
        }

        self.load_editor_for_tab(&tab_id, path.as_ref(), cx);
        cx.notify();
        Ok(tab_id)
    }

    /// Pins a preview editor tab so subsequent preview opens do not replace it.
    pub fn pin_tab(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        for pane in self.layout.panes.values_mut() {
            if let Some(tab) = pane.tabs.iter_mut().find(|t| t.id == tab_id)
                && let TabKind::Editor { preview, .. } = &mut tab.kind
            {
                *preview = false;
                cx.notify();
                return;
            }
        }
    }

    /// Opens a diff tab for `path` (staged or unstaged) built from `model::source_control`.
    pub fn open_diff(
        &mut self,
        path: impl Into<String>,
        staged: bool,
        cx: &mut Context<Self>,
    ) -> TabId {
        let path = path.into();
        let tab_id = self.next_tab_id("diff");
        let title = if staged {
            format!("{path} (staged)")
        } else {
            format!("{path} (diff)")
        };
        let tab = Tab {
            id: tab_id.clone(),
            title,
            kind: TabKind::Diff {
                path: path.clone(),
                staged,
            },
        };
        let focused = self.layout.focused_pane.clone();
        self.layout.open_tab(&focused, tab);
        self.load_diff_for_tab(&tab_id, &path, staged, cx);
        cx.notify();
        tab_id
    }

    /// Closes a single tab, refusing dirty editor tabs unless `force` is true (EDIT-002).
    pub fn close_tab_by_id(
        &mut self,
        tab_id: &str,
        force: bool,
        cx: &mut Context<Self>,
    ) -> CloseOutcome {
        self.close_tabs(&[tab_id.to_owned()], force, cx)
    }

    /// Closes a batch of tabs, refusing dirty editor tabs unless `force` is true (EDIT-002).
    pub fn close_tabs(
        &mut self,
        ids: &[TabId],
        force: bool,
        cx: &mut Context<Self>,
    ) -> CloseOutcome {
        let dirty_ids: BTreeSet<TabId> = self
            .editors
            .iter()
            .filter(|(_, view)| view.read(cx).is_dirty())
            .map(|(id, _)| id.clone())
            .collect();
        let outcome = self
            .layout
            .close_tabs(ids, force, |id| dirty_ids.contains(&id));

        for closed_id in &outcome.closed {
            self.discard_terminal_state(closed_id, cx);
            self.editors.remove(closed_id);
            self.editor_placeholders.remove(closed_id);
            self.diffs.remove(closed_id);
            self.terminals.remove(closed_id);
            self.panels.workers.remove(closed_id);
            self.panels.settings.remove(closed_id);
            self.panels.boards.remove(closed_id);
            self.chats.remove(closed_id);
        }

        if let Some((_, error)) = outcome.refused.first() {
            let code = error.code();
            let msg = match error {
                CloseError::EditorTabHasUnsavedDraft => {
                    format!("{code}: editor tab has unsaved changes (save or force close)")
                }
            };
            self.inline_message = Some(msg.clone());
            self.toasts.failure(code, msg);
        } else if !outcome.closed.is_empty() {
            self.inline_message = None;
            self.toasts
                .success(CloseError::EditorTabHasUnsavedDraft.code());
        }
        cx.notify();
        outcome
    }

    /// Force-closes a tab, discarding unsaved editor drafts.
    pub fn force_close_tab(&mut self, tab_id: &str, cx: &mut Context<Self>) -> CloseOutcome {
        self.close_tab_by_id(tab_id, true, cx)
    }

    /// Renames a file on disk and updates any open editor tabs following it (EDIT-009).
    pub fn rename_file(
        &mut self,
        from: impl AsRef<Path>,
        to: impl AsRef<Path>,
        cx: &mut Context<Self>,
    ) -> Result<PathChange, FileModelError> {
        let change = model_rename_file(from, to)?;
        self.apply_path_change(&change, cx);
        self.refresh_explorer_in(cx);
        cx.notify();
        Ok(change)
    }

    /// Moves a file to trash via the configured [`TrashBackend`] and closes its open tabs (EDIT-009).
    pub fn delete_file(
        &mut self,
        path: impl AsRef<Path>,
        cx: &mut Context<Self>,
    ) -> Result<(), FileModelError> {
        let path = path.as_ref();
        delete_to_trash(path, self.trash_backend.as_ref())?;
        let target = normalize_path_string(path);
        let matching: Vec<TabId> = self
            .layout
            .panes
            .values()
            .flat_map(|pane| pane.tabs.iter())
            .filter_map(|tab| match &tab.kind {
                TabKind::Editor { path: p, .. } if paths_match(p, &target) => Some(tab.id.clone()),
                _ => None,
            })
            .collect();
        if !matching.is_empty() {
            self.close_tabs(&matching, true, cx);
        }
        self.refresh_explorer_in(cx);
        cx.notify();
        Ok(())
    }

    /// Creates a new file on disk, refreshes the explorer, and opens it in the editor (EDIT-009).
    pub fn create_file(
        &mut self,
        path: impl AsRef<Path>,
        cx: &mut Context<Self>,
    ) -> Result<TabId, FileModelError> {
        let full = if path.as_ref().is_absolute() {
            path.as_ref().to_path_buf()
        } else if let Some(root) = self.active_workspace_root() {
            root.join(path.as_ref())
        } else {
            path.as_ref().to_path_buf()
        };
        let created = model_create_file(&full)?;
        self.refresh_explorer_in(cx);
        self.open_file(&created, false, cx)
    }

    /// Applies a [`PathChange`] from a rename to all open editor tabs and their [`EditorView`]s.
    pub fn apply_path_change(&mut self, change: &PathChange, cx: &mut Context<Self>) {
        let from_str = normalize_path_string(&change.from);
        let to_str = normalize_path_string(&change.to);
        let new_title = change
            .to
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&to_str)
            .to_owned();

        let mut updated_ids = Vec::new();
        for pane in self.layout.panes.values_mut() {
            for tab in &mut pane.tabs {
                if let TabKind::Editor { path, .. } = &mut tab.kind
                    && paths_match(path, &from_str)
                {
                    *path = to_str.clone();
                    tab.title = new_title.clone();
                    updated_ids.push(tab.id.clone());
                }
            }
        }
        for id in updated_ids {
            if let Some(editor) = self.editors.get(&id).cloned() {
                editor.update(cx, |view, cx| view.set_path(change.to.clone(), cx));
            }
        }
    }

    pub(crate) fn ensure_tab_view(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.layout.find_tab(tab_id) else {
            return;
        };
        let tab = tab.clone();
        match &tab.kind {
            TabKind::Editor { path, .. } => {
                if !self.editors.contains_key(&tab.id)
                    && !self.editor_placeholders.contains_key(&tab.id)
                {
                    self.load_editor_for_tab(&tab.id, Path::new(path), cx);
                }
            }
            TabKind::Diff { path, staged } => {
                if !self.diffs.contains_key(&tab.id) {
                    self.load_diff_for_tab(&tab.id, path, *staged, cx);
                }
            }
            TabKind::Terminal { .. } => {
                if !self.terminals.contains_key(&tab.id) {
                    let pane = self.make_terminal_pane(&tab, cx);
                    self.terminals.insert(tab.id.clone(), pane);
                }
            }
            TabKind::Chat { chat_id, cwd } => {
                if !self.chats.contains_key(&tab.id)
                    && let Some(bridge) = self.bridge.clone()
                {
                    let (chat_id, cwd) = (chat_id.clone(), cwd.clone());
                    let tab_id = tab.id.clone();
                    let view = cx.new(|cx| ChatView::new(bridge, chat_id, cwd, cx));
                    cx.subscribe(&view, move |shell, _, ev: &ChatViewEvent, cx| match ev {
                        ChatViewEvent::ChatChanged(id) => {
                            shell.set_chat_tab_id(&tab_id, id.clone(), cx);
                            shell.maybe_timeline(&tab_id, id.clone(), cx);
                        }
                        ChatViewEvent::TitleChanged(title) => {
                            shell.set_chat_tab_title(&tab_id, title.clone(), cx);
                        }
                        ChatViewEvent::OpenAccounts => {
                            shell.open_tab_of("Settings", TabKind::Settings, cx);
                        }
                    })
                    .detach();
                    self.chats.insert(tab.id.clone(), view);
                }
            }
            TabKind::WorkerChat { .. }
            | TabKind::Agents
            | TabKind::Timeline { .. }
            | TabKind::Settings => self.ensure_runtime_panel(tab.clone(), cx),
            TabKind::Board { run_id } => {
                if !self.panels.boards.contains_key(&tab.id)
                    && let Some(bridge) = self.bridge.clone()
                {
                    let run_id = run_id.clone();
                    let workspace = self.active_workspace();
                    let view = cx.new(|cx| {
                        let view = BoardView::new(bridge, run_id, cx);
                        match workspace {
                            Some(w) => view.in_workspace(w.path),
                            None => view,
                        }
                    });
                    self.panels.boards.insert(tab.id.clone(), view);
                }
            }
            TabKind::SourceControl | TabKind::Placeholder => {}
        }
    }

    fn load_editor_for_tab(&mut self, tab_id: &str, path: &Path, cx: &mut Context<Self>) {
        match Document::open(path) {
            Ok(OpenResult::Opened(document)) => {
                let view = cx.new(|cx| EditorView::new(*document, cx));
                cx.subscribe(&view, |shell, _, _: &DocumentSaved, cx| {
                    shell.sync_source_control(cx);
                })
                .detach();
                self.editors.insert(tab_id.to_owned(), view);
                self.editor_placeholders.remove(tab_id);
            }
            Ok(OpenResult::Binary { size }) => {
                self.editor_placeholders
                    .insert(tab_id.to_owned(), format!("Binary file ({size} bytes)"));
            }
            Err(err) => {
                self.editor_placeholders
                    .insert(tab_id.to_owned(), format!("Could not open file: {err}"));
            }
        }
    }

    fn load_diff_for_tab(
        &mut self,
        tab_id: &str,
        path: &str,
        staged: bool,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.active_workspace();
        let ops = self.git_ops(workspace.as_ref());
        let view = cx.new(|cx| DiffView::load(path.to_owned(), staged, ops, cx));
        self.diffs.insert(tab_id.to_owned(), view);
    }

    fn git_ops(&self, workspace: Option<&sorcar_core::Workspace>) -> Arc<dyn GitOps> {
        #[cfg(test)]
        if let Some(ops) = &self.workspace_reads.test_git_ops {
            return Arc::clone(ops);
        }
        if let Some(workspace) = workspace {
            Arc::new(RuntimeGitOps::new(workspace, self.bridge.clone()))
        } else {
            Arc::new(CliGitOps::for_path("."))
        }
    }

    /// Rebuilds the Explorer file listing on the background executor.
    pub fn refresh_explorer_in(&mut self, cx: &mut Context<Self>) {
        self.workspace_reads.explorer_task = None;
        let Some(root) = self.active_workspace_root() else {
            self.workspace_reads.explorer_entries.clear();
            return;
        };
        let task = cx.background_spawn(async move { list_workspace_entries(&root) });
        self.workspace_reads.explorer_task = Some(cx.spawn(async move |this, cx| {
            let entries = task.await;
            let _ = this.update(cx, |shell, cx| {
                shell.workspace_reads.explorer_entries = entries;
                cx.notify();
            }); // ignore: the shell was dropped during the background read
        }));
    }

    /// Synchronizes the right-sidebar source-control view for the active workspace.
    pub fn sync_source_control(&mut self, cx: &mut Context<Self>) {
        self.workspace_reads.source_control_dirty = false;
        let workspace = self.active_workspace().filter(|workspace| {
            workspace.is_so_owned()
                || self.sidebar.groups.iter().any(|group| {
                    group.project.id == workspace.project_id
                        && group.project.kind == ProjectKind::Repo
                })
        });

        if self.workspace_reads.source_control_workspace.as_ref()
            == workspace.as_ref().map(|ws| &ws.id)
            && let Some(panel) = &self.workspace_reads.source_control
        {
            panel.update(cx, |panel, cx| panel.refresh(cx));
            return;
        }

        self.workspace_reads.source_control = None;
        self.workspace_reads.source_control_subscription = None;
        self.workspace_reads.source_control_workspace = None;
        let Some(workspace) = workspace else {
            return;
        };
        let ops = self.git_ops(Some(&workspace));
        let panel = cx.new(|cx| SourceControlPanel::load(ops, cx));
        let sub = cx.subscribe(&panel, |this, _, event: &OpenDiff, cx| {
            this.open_diff(event.path.clone(), event.staged, cx);
        });
        self.workspace_reads.source_control = Some(panel);
        self.workspace_reads.source_control_subscription = Some(sub);
        self.workspace_reads.source_control_workspace = Some(workspace.id);
    }
}
