//! GPUI shell tests for editor, diff, quick open, explorer, source control, and file operations.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{Focusable, Modifiers, TestAppContext};
use sorcar_core::ProjectKind;
use sorcar_core::store::Store;

use crate::model::files::TrashBackend;
use crate::model::layout::{CloseError, LayoutTreeExt, TabKind};
use crate::model::shell::workspace_actions::WorkspaceActions;
use crate::views::keys;

use super::tests::{chord_str, focus_shell, init_git_repo};
use super::{RightSidebarTab, Shell};

struct FakeTrash {
    trashed: Arc<Mutex<Vec<PathBuf>>>,
}

impl TrashBackend for FakeTrash {
    fn trash(&self, path: &Path) -> io::Result<()> {
        if let Ok(mut list) = self.trashed.lock() {
            list.push(path.to_path_buf());
        }
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

#[gpui::test]
fn edit_002_close_dirty_editor_tab_refused_others_close(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let dir = tempfile::tempdir().expect("tempdir");
    let clean_path = dir.path().join("clean.txt");
    let dirty_path = dir.path().join("dirty.txt");
    fs::write(&clean_path, "clean").expect("write clean");
    fs::write(&dirty_path, "dirty").expect("write dirty");

    let (shell, visual) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    let clean_id = shell
        .update(visual, |s, cx| s.open_file(&clean_path, false, cx))
        .expect("open clean");
    let dirty_id = shell
        .update(visual, |s, cx| s.open_file(&dirty_path, false, cx))
        .expect("open dirty");
    visual.run_until_parked();

    // Edit dirty tab via EditorView input.
    let editor_focus = shell.read_with(visual, |s, cx| {
        s.editor_view(&dirty_id)
            .expect("editor view")
            .read(cx)
            .focus_handle(cx)
    });
    visual.update(|window, cx| window.focus(&editor_focus, cx));
    visual.run_until_parked();
    visual.simulate_input("!");

    assert!(shell.read_with(visual, |s, cx| {
        s.editor_view(&dirty_id)
            .expect("editor")
            .read(cx)
            .is_dirty()
    }));

    let outcome = shell.update(visual, |s, cx| {
        s.close_tabs(&[clean_id.clone(), dirty_id.clone()], false, cx)
    });
    assert_eq!(outcome.closed, vec![clean_id]);
    assert_eq!(
        outcome.refused,
        vec![(dirty_id.clone(), CloseError::EditorTabHasUnsavedDraft)]
    );
    let inline = shell
        .read_with(visual, |s, _| s.inline_message().map(str::to_owned))
        .expect("inline message shown");
    assert!(
        inline.contains("editor_tab_has_unsaved_draft"),
        "expected code in message, got: {inline}"
    );
    assert!(shell.read_with(visual, |s, _| s.layout.find_tab(&dirty_id).is_some()));

    // Force-close path succeeds.
    let forced = shell.update(visual, |s, cx| s.force_close_tab(&dirty_id, cx));
    assert_eq!(forced.closed, vec![dirty_id.clone()]);
    assert!(shell.read_with(visual, |s, _| s.layout.find_tab(&dirty_id).is_none()));
}

#[gpui::test]
fn edit_010_quick_open_opens_selected_file(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let (_tmp, repo) = init_git_repo();
    fs::create_dir_all(repo.join("src")).expect("src dir");
    fs::write(repo.join("src/target_file.rs"), "fn main() {}\n").expect("write target");
    fs::write(repo.join("other.txt"), "other\n").expect("write other");

    let store = Rc::new(Store::open_in_memory().expect("store"));
    let registered = WorkspaceActions::new(&store)
        .register_project(&repo, ProjectKind::Repo)
        .expect("register");
    store
        .set_active_workspace(Some(&registered.workspaces[0].id))
        .expect("active");

    let store_clone = store.clone();
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut s = Shell::new_in(cx);
        s.attach_store_in(store_clone, cx);
        s
    });
    focus_shell(&shell, visual);

    visual.simulate_keystrokes(&chord_str("Mod+P"));
    visual.simulate_input("target_file");
    visual.simulate_keystrokes("enter");

    let active = shell
        .read_with(visual, |s, _| s.layout.active_tab().cloned())
        .expect("editor tab opened");
    match active.kind {
        TabKind::Editor { path, .. } => assert!(
            path.ends_with("target_file.rs"),
            "expected target_file.rs, got {path}"
        ),
        other => panic!("expected Editor tab, got {other:?}"),
    }
}

#[gpui::test]
fn edit_007_open_already_open_file_focuses_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let a = dir.path().join("a.ts");
    let b = dir.path().join("b.ts");
    fs::write(&a, "const a = 1;").expect("write a");
    fs::write(&b, "const b = 2;").expect("write b");

    let (shell, visual) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    let id_a = shell
        .update(visual, |s, cx| s.open_file(&a, false, cx))
        .expect("open a");
    let _id_b = shell
        .update(visual, |s, cx| s.open_file(&b, false, cx))
        .expect("open b");
    let id_a_again = shell
        .update(visual, |s, cx| s.open_file(&a, false, cx))
        .expect("reopen a");

    assert_eq!(id_a, id_a_again);
    let (count, active) = shell.read_with(visual, |s, _| {
        let count = s.layout.panes["pane-1"].tabs.len();
        let active = s.layout.active_tab().map(|t| t.id.clone());
        (count, active)
    });
    assert_eq!(count, 2, "must not create a duplicate tab");
    assert_eq!(active, Some(id_a));
}

#[gpui::test]
fn edit_007_preview_tab_replaced(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let b = dir.path().join("b.ts");
    let c = dir.path().join("c.ts");
    fs::write(&b, "const b = 1;").expect("write b");
    fs::write(&c, "const c = 2;").expect("write c");

    let (shell, visual) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    let _id_b = shell
        .update(visual, |s, cx| s.open_file(&b, true, cx))
        .expect("preview b");
    let id_c = shell
        .update(visual, |s, cx| s.open_file(&c, true, cx))
        .expect("preview c");

    let tabs = shell.read_with(visual, |s, _| s.layout.panes["pane-1"].tabs.clone());
    assert_eq!(
        tabs.len(),
        1,
        "preview tab c.ts must replace preview tab b.ts"
    );
    assert_eq!(tabs[0].id, id_c);
    assert_eq!(tabs[0].title, "c.ts");
}

#[gpui::test]
fn git_015_view_open_diff_event_opens_diff_tab(cx: &mut TestAppContext) {
    let (_tmp, repo) = init_git_repo();
    fs::write(repo.join("README.md"), "hello\nmodified\n").expect("modify readme");

    let store = Rc::new(Store::open_in_memory().expect("store"));
    let registered = WorkspaceActions::new(&store)
        .register_project(&repo, ProjectKind::Repo)
        .expect("register");
    store
        .set_active_workspace(Some(&registered.workspaces[0].id))
        .expect("active");

    let store_clone = store.clone();
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut s = Shell::new_in(cx);
        s.attach_store_in(store_clone, cx);
        s.set_right_sidebar_tab(RightSidebarTab::SourceControl, cx);
        s
    });
    visual.run_until_parked();

    let row_bounds = visual
        .debug_bounds("diff-row-README.md")
        .expect("source control diff row bounds");
    visual.simulate_click(row_bounds.center(), Modifiers::default());
    visual.run_until_parked();

    let (active_kind, has_diff_view) = shell.read_with(visual, |s, cx| {
        let tab = s.layout.active_tab().expect("diff tab opened");
        let rows = s
            .diff_view(&tab.id)
            .map(|view| view.read(cx).row_count())
            .unwrap_or(0);
        (tab.kind.clone(), rows > 0)
    });
    assert_eq!(
        active_kind,
        TabKind::Diff {
            path: "README.md".into(),
            staged: false,
        }
    );
    assert!(has_diff_view, "DiffView must render non-empty diff rows");
}

#[gpui::test]
fn ui_001_right_sidebar_shows_explorer_and_source_control(cx: &mut TestAppContext) {
    let (_tmp, repo) = init_git_repo();
    fs::write(repo.join("README.md"), "changed\n").expect("modify");

    let store = Rc::new(Store::open_in_memory().expect("store"));
    let registered = WorkspaceActions::new(&store)
        .register_project(&repo, ProjectKind::Repo)
        .expect("register");
    store
        .set_active_workspace(Some(&registered.workspaces[0].id))
        .expect("active");

    let store_clone = store.clone();
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut s = Shell::new_in(cx);
        s.attach_store_in(store_clone, cx);
        s
    });
    visual.run_until_parked();

    assert!(visual.debug_bounds("right-tab-explorer").is_some());
    assert!(visual.debug_bounds("right-tab-source-control").is_some());
    assert!(visual.debug_bounds("explorer-entry-README.md").is_some());

    let sc_tab = visual
        .debug_bounds("right-tab-source-control")
        .expect("source control tab bounds");
    visual.simulate_click(sc_tab.center(), Modifiers::default());
    visual.run_until_parked();

    assert_eq!(
        shell.read_with(visual, |s, _| s.right_sidebar_tab()),
        RightSidebarTab::SourceControl
    );
    assert!(visual.debug_bounds("diff-row-README.md").is_some());
}

#[gpui::test]
fn edit_009_rename_updates_open_tab_path_and_delete_closes_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let old_path = dir.path().join("a.txt");
    let new_path = dir.path().join("b.txt");
    fs::write(&old_path, "keep me").expect("write a.txt");

    let trashed = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let trashed_clone = Arc::clone(&trashed);

    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut s = Shell::new_in(cx);
        s.set_trash_backend(Box::new(FakeTrash {
            trashed: trashed_clone,
        }));
        s
    });

    let tab_id = shell
        .update(visual, |s, cx| s.open_file(&old_path, false, cx))
        .expect("open a.txt");

    shell
        .update(visual, |s, cx| s.rename_file(&old_path, &new_path, cx))
        .expect("rename a.txt -> b.txt");

    assert!(!old_path.exists());
    assert_eq!(
        fs::read_to_string(&new_path).expect("read b.txt"),
        "keep me"
    );
    let (tab_title, tab_path, editor_title) = shell.read_with(visual, |s, cx| {
        let (_, tab) = s.layout.find_tab(&tab_id).expect("renamed tab exists");
        let path = match &tab.kind {
            TabKind::Editor { path, .. } => path.clone(),
            _ => String::new(),
        };
        let ed_title = s
            .editor_view(&tab_id)
            .expect("editor view")
            .read(cx)
            .title()
            .to_owned();
        (tab.title.clone(), path, ed_title)
    });
    assert_eq!(tab_title, "b.txt");
    assert!(tab_path.ends_with("b.txt"));
    assert_eq!(editor_title, "b.txt");

    shell
        .update(visual, |s, cx| s.delete_file(&new_path, cx))
        .expect("delete b.txt to trash");

    assert_eq!(trashed.lock().expect("lock").as_slice(), &[new_path]);
    assert!(shell.read_with(visual, |s, _| s.layout.find_tab(&tab_id).is_none()));
}
