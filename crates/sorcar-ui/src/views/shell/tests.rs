//! GPUI shell tests: layout, drag-and-drop, sidebar, keybindings, palette, and terminal passthrough.

use std::any::Any;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{Focusable, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
use serde_json::json;
use sorcar_core::ProjectKind;
use sorcar_core::store::Store;
use sorcar_git::worktree::CreateOptions;

use crate::model::bridge::FakeBridge;
use crate::model::keymap::{Chord, Platform, to_gpui_keystroke_string};
use crate::model::layout::{LayoutTabsExt, LayoutTreeExt, Tab, TabKind};
use crate::model::shell::sidebar::next_workspace_chord;
use crate::model::shell::so_worktrees::so_workspaces;
use crate::model::shell::workspace_actions::WorkspaceActions;
use crate::views::keys;
use crate::views::terminal_slot::{RecordingSurface, TerminalSurface};

use super::Shell;

#[gpui::test]
fn orch_008_sidebar_marks_so_worktree_read_only(cx: &mut TestAppContext) {
    let fake = FakeBridge::new();
    fake.set_default(
        "orchestration.worker-list",
        Ok(json!([{
            "id":"ctx_a", "taskId":"task_a", "runId":"run_a", "soRunId":"worker_a",
            "soSessionId":null, "status":"dispatched", "soState":"running", "attempt":1,
            "harness":null, "account":null, "model":null, "worktreeMode":"new", "cwd":"/repo",
            "worktree":"/repo/.worktrees/a", "branch":"so/task-a", "warnings":[], "review":false,
            "checks":[], "reviewBlocked":false, "failedChecks":[], "checkResults":[], "result":null,
            "createdAt":1, "finishedAt":null
        }])),
    );
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.set_bridge(Arc::new(fake.clone()), cx);
        shell
    });
    visual.run_until_parked();
    let dispatches: Vec<sorcar_orchestration::model::Dispatch> = serde_json::from_value(json!([{
        "id":"ctx_a", "taskId":"task_a", "runId":"run_a", "soRunId":"worker_a",
        "soSessionId":null, "status":"dispatched", "soState":"running", "attempt":1,
        "harness":null, "account":null, "model":null, "worktreeMode":"new", "cwd":"/repo",
        "worktree":"/repo/.worktrees/a", "branch":"so/task-a", "warnings":[], "review":false,
        "checks":[], "reviewBlocked":false, "failedChecks":[], "checkResults":[], "result":null,
        "createdAt":1, "finishedAt":null
    }]))
    .unwrap();
    assert!(!fake.calls_to("orchestration.worker-list").is_empty());
    let workspaces = so_workspaces("run_a", &dispatches);
    shell.update(visual, |shell, cx| shell.set_so_workspaces(workspaces, cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("ws-row-so:worker_a").is_some());
    assert!(shell.read_with(visual, |shell, _| {
        shell
            .sidebar_model()
            .groups
            .iter()
            .flat_map(|group| &group.rows)
            .any(|row| row.workspace.is_so_owned())
    }));
    let refused = shell.update(visual, |shell, cx| {
        let id = sorcar_core::WorkspaceId("so:worker_a".into());
        shell.remove_workspace(&id, false, cx).is_err()
    });
    assert!(refused);
}

pub(super) fn init_git_repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp dir");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).expect("repo dir");
    let ok = sorcar_git::test_repo::hermetic_git()
        .args(["init", "-b", "main", "-q"])
        .current_dir(&repo)
        .status()
        .expect("git init")
        .success();
    assert!(ok, "git init failed");
    fs::write(repo.join("README.md"), "hello\n").expect("write readme");
    let ok = sorcar_git::test_repo::hermetic_git()
        .args(["add", "README.md"])
        .current_dir(&repo)
        .status()
        .expect("git add")
        .success();
    assert!(ok, "git add failed");
    let ok = sorcar_git::test_repo::hermetic_git()
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@test",
            "commit",
            "-m",
            "initial",
            "-q",
        ])
        .current_dir(&repo)
        .status()
        .expect("git commit")
        .success();
    assert!(ok, "git commit failed");
    (dir, repo)
}

pub(super) fn focus_shell(shell: &gpui::Entity<Shell>, visual: &mut VisualTestContext) {
    let handle = shell.read_with(visual, |s, cx| s.focus_handle(cx));
    visual.update(|window, cx| window.focus(&handle, cx));
    visual.run_until_parked();
}

pub(super) fn chord_str(chord: &str) -> String {
    let platform = Platform::current();
    let parsed = Chord::parse(chord, platform).expect("parse chord");
    to_gpui_keystroke_string(&parsed)
}

#[test]
fn ui_001_shell_has_both_sidebars_and_pane_area() {
    let shell = Shell::new();
    assert!(shell.left_sidebar_visible());
    assert!(shell.right_sidebar_visible());
    assert_eq!(shell.layout.pane_order(), vec!["pane-1"]);
}

#[test]
fn ui_005_switching_workspaces_restores_saved_layout() {
    let mut shell = Shell::new();
    shell.split_right();
    shell.switch_workspace("second");
    assert_eq!(shell.layout.pane_order().len(), 1);
    shell.switch_workspace("default");
    assert_eq!(shell.layout.pane_order().len(), 2);
}

#[gpui::test]
async fn ui_001_window_shows_sidebars_pane_area_and_status_bar(cx: &mut TestAppContext) {
    let (shell, visual) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    visual.run_until_parked();
    assert!(visual.debug_bounds("left-sidebar").is_some());
    assert!(visual.debug_bounds("right-sidebar").is_some());
    assert!(visual.debug_bounds("pane-pane-1").is_some());
    assert!(visual.debug_bounds("status-bar").is_some());
    let state = shell.read_with(visual, |shell, _| {
        (
            shell.left_sidebar_visible(),
            shell.right_sidebar_visible(),
            shell.layout.pane_order().len(),
        )
    });
    assert_eq!(state, (true, true, 1));
}

#[gpui::test]
async fn ui_001_mod_b_and_mod_l_toggle_sidebars(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let (shell, visual) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    focus_shell(&shell, visual);
    visual.simulate_keystrokes(&chord_str("Mod+B"));
    visual.simulate_keystrokes(&chord_str("Mod+L"));
    let visibility = shell.read_with(visual, |shell, _| {
        (shell.left_sidebar_visible(), shell.right_sidebar_visible())
    });
    assert_eq!(visibility, (false, false));
}

#[gpui::test]
fn ui_003_drag_tab_to_right_edge_creates_split(cx: &mut TestAppContext) {
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut s = Shell::new_in(cx);
        s.layout.open_tab(
            "pane-1",
            Tab {
                id: "tab-a".into(),
                title: "A".into(),
                kind: TabKind::Placeholder,
            },
        );
        s.layout.open_tab(
            "pane-1",
            Tab {
                id: "tab-b".into(),
                title: "B".into(),
                kind: TabKind::Placeholder,
            },
        );
        s
    });
    visual.run_until_parked();

    let tab_bounds = visual.debug_bounds("tab-tab-b").expect("tab-b bounds");
    let pane_bounds = visual.debug_bounds("pane-pane-1").expect("pane-1 bounds");
    let drop_point = point(pane_bounds.right() - px(16.0), pane_bounds.center().y);

    visual.simulate_mouse_down(tab_bounds.center(), MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(drop_point, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(drop_point, MouseButton::Left, Modifiers::default());
    visual.run_until_parked();

    let (order, tab_counts) = shell.read_with(visual, |s, _| {
        let order = s.layout.pane_order();
        let counts: Vec<usize> = order
            .iter()
            .map(|id| s.layout.panes[id].tabs.len())
            .collect();
        (order, counts)
    });
    assert_eq!(order.len(), 2, "dragging to right edge must create a split");
    assert_eq!(tab_counts, vec![1, 1]);
}

#[gpui::test]
fn ui_010_sidebar_click_switches_workspace(cx: &mut TestAppContext) {
    let (_tmp, repo) = init_git_repo();
    let profile = tempfile::tempdir().expect("profile");
    let runtime = crate::runtime_tests::TestRuntime::start(profile.path());
    let store = Rc::new(Store::open(sorcar_core::paths::db_path(profile.path())).expect("store"));
    let actions = WorkspaceActions::new(&store);
    let registered = actions
        .register_project(&repo, ProjectKind::Repo)
        .expect("register repo");
    let ws1 = registered.workspaces[0].clone();
    let ws2 = actions
        .create(
            &registered.project,
            CreateOptions {
                name: "feature-b".into(),
                branch: Some("feature-b".into()),
                base: Some("main".into()),
                default_base: None,
                branch_prefix: None,
                worktrees_dir: PathBuf::from("../worktrees"),
            },
        )
        .expect("create worktree");
    store
        .set_active_workspace(Some(&ws1.id))
        .expect("set active");

    let store_clone = store.clone();
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut s = Shell::new_in(cx);
        s.set_bridge(runtime.bridge.clone(), cx);
        s.attach_store_in(store_clone, cx);
        s.split_right();
        s
    });
    visual.run_until_parked();
    assert_eq!(
        shell.read_with(visual, |s, _| s.layout.pane_order().len()),
        2
    );

    let selector: &'static str = Box::leak(format!("ws-row-{}", ws2.id.as_str()).into_boxed_str());
    let row_bounds = visual.debug_bounds(selector).expect("ws2 row bounds");
    visual.simulate_click(row_bounds.center(), Modifiers::default());
    visual.run_until_parked();

    assert_eq!(
        shell.read_with(visual, |s, _| s.active_workspace_id().to_owned()),
        ws2.id.as_str()
    );
    assert_eq!(
        shell.read_with(visual, |s, _| s.layout.pane_order().len()),
        1
    );

    let selector1: &'static str = Box::leak(format!("ws-row-{}", ws1.id.as_str()).into_boxed_str());
    let row1_bounds = visual.debug_bounds(selector1).expect("ws1 row bounds");
    visual.simulate_click(row1_bounds.center(), Modifiers::default());
    visual.run_until_parked();
    assert_eq!(
        shell.read_with(visual, |s, _| s.layout.pane_order().len()),
        2,
        "switching back restores saved 2-pane layout"
    );
}

#[gpui::test]
fn ui_010_mod_shift_down_activates_next_workspace(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let (_tmp, repo) = init_git_repo();
    let profile = tempfile::tempdir().expect("profile");
    let runtime = crate::runtime_tests::TestRuntime::start(profile.path());
    let store = Rc::new(Store::open(sorcar_core::paths::db_path(profile.path())).expect("store"));
    let actions = WorkspaceActions::new(&store);
    let registered = actions
        .register_project(&repo, ProjectKind::Repo)
        .expect("register repo");
    let ws1 = registered.workspaces[0].clone();
    let ws2 = actions
        .create(
            &registered.project,
            CreateOptions {
                name: "next-ws".into(),
                branch: Some("next-ws".into()),
                base: Some("main".into()),
                default_base: None,
                branch_prefix: None,
                worktrees_dir: PathBuf::from("../worktrees"),
            },
        )
        .expect("create worktree");
    store
        .set_active_workspace(Some(&ws1.id))
        .expect("set active");

    let store_clone = store.clone();
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut s = Shell::new_in(cx);
        s.set_bridge(runtime.bridge.clone(), cx);
        s.attach_store_in(store_clone, cx);
        s
    });
    focus_shell(&shell, visual);

    let stroke = to_gpui_keystroke_string(&next_workspace_chord(Platform::current()));
    visual.simulate_keystrokes(&stroke);
    assert_eq!(
        shell.read_with(visual, |s, _| s.active_workspace_id().to_owned()),
        ws2.id.as_str()
    );
    assert_eq!(
        store.get_active_workspace_id().expect("read store"),
        Some(ws2.id)
    );
}

#[gpui::test]
fn ui_006_gpui_bindings_dispatch_split_right(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let (shell, visual) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    focus_shell(&shell, visual);
    visual.simulate_keystrokes(&chord_str("Mod+D"));
    assert_eq!(
        shell.read_with(visual, |s, _| s.layout.pane_order().len()),
        2
    );
}

#[gpui::test]
fn ui_004_mod_shift_t_reopens_closed_terminal(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let (_tmp, repo) = init_git_repo();
    let store = Rc::new(Store::open_in_memory().expect("store"));
    let actions = WorkspaceActions::new(&store);
    let registered = actions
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

    visual.simulate_keystrokes(&chord_str("Mod+T"));
    let opened = shell
        .read_with(visual, |s, _| s.layout.active_tab().cloned())
        .expect("terminal tab opened");
    let expected_title = opened.title.clone();
    let expected_kind = opened.kind.clone();
    assert!(matches!(expected_kind, TabKind::Terminal { .. }));

    visual.simulate_keystrokes(&chord_str("Mod+W"));
    assert!(
        shell
            .read_with(visual, |s, _| s.layout.active_tab().cloned())
            .is_none()
    );

    visual.simulate_keystrokes(&chord_str("Mod+Shift+T"));
    let reopened = shell
        .read_with(visual, |s, _| s.layout.active_tab().cloned())
        .expect("terminal tab reopened");
    assert_eq!(reopened.title, expected_title);
    assert_eq!(reopened.kind, expected_kind);
}

#[gpui::test]
fn ui_009_palette_enter_runs_new_terminal(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let (shell, visual) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    focus_shell(&shell, visual);

    visual.simulate_keystrokes(&chord_str("Mod+K"));
    visual.simulate_input("new term");
    visual.simulate_keystrokes("enter");

    let has_terminal = shell.read_with(visual, |s, _| {
        s.layout
            .panes
            .values()
            .flat_map(|p| p.tabs.iter())
            .any(|tab| matches!(tab.kind, TabKind::Terminal { .. }))
    });
    assert!(
        has_terminal,
        "pressing Enter on 'new term' in palette must create a terminal tab"
    );
}

#[gpui::test]
fn ui_008_focused_terminal_passes_keys_and_ctrl_d_does_not_split(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let captured = Arc::new(Mutex::new(Vec::<u8>::new()));
    let captured_factory = Arc::clone(&captured);

    struct SpySurface {
        inner: RecordingSurface,
        log: Arc<Mutex<Vec<u8>>>,
    }
    impl TerminalSurface for SpySurface {
        fn title(&self) -> String {
            self.inner.title()
        }
        fn write_input(&mut self, bytes: &[u8]) {
            self.inner.write_input(bytes);
            if let Ok(mut guard) = self.log.lock() {
                guard.extend_from_slice(bytes);
            }
        }
        fn resize(&mut self, cols: u16, rows: u16) {
            self.inner.resize(cols, rows);
        }
        fn is_alive(&self) -> bool {
            self.inner.is_alive()
        }
        fn visible_lines(&self) -> Vec<String> {
            self.inner.visible_lines()
        }
    }

    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut s = Shell::new_in(cx);
        s.set_terminal_surface_factory(Arc::new(move |_| {
            Box::new(SpySurface {
                inner: RecordingSurface::new(),
                log: Arc::clone(&captured_factory),
            })
        }));
        s.open_terminal(".", cx);
        s
    });
    visual.run_until_parked();

    let term_focus = shell.read_with(visual, |s, cx| {
        let tab_id = s.layout.active_tab().expect("terminal tab").id.clone();
        s.terminal_pane(&tab_id)
            .expect("terminal pane entity")
            .read(cx)
            .focus_handle(cx)
    });
    visual.update(|window, cx| window.focus(&term_focus, cx));
    visual.run_until_parked();

    visual.simulate_keystrokes("ctrl-c ctrl-d alt-b up down left right shift-enter");

    let pane_count = shell.read_with(visual, |s, _| s.layout.pane_order().len());
    assert_eq!(pane_count, 1, "Ctrl+D in focused terminal must not split");

    let mut expected = Vec::new();
    expected.extend_from_slice(b"\x03");
    expected.extend_from_slice(b"\x04");
    expected.extend_from_slice(b"\x1bb");
    expected.extend_from_slice(b"\x1b[A");
    expected.extend_from_slice(b"\x1b[B");
    expected.extend_from_slice(b"\x1b[D");
    expected.extend_from_slice(b"\x1b[C");
    expected.extend_from_slice(b"\x1b[200~\r\x1b[201~");
    let got = captured.lock().expect("lock").clone();
    assert_eq!(got, expected);

    // Ensure Any downcast still works on TerminalSurface trait object.
    let is_spy = shell.read_with(visual, |s, cx| {
        let tab_id = s.layout.active_tab().expect("terminal tab").id.clone();
        let pane = s.terminal_pane(&tab_id).expect("pane").read(cx);
        (pane.surface() as &dyn Any)
            .downcast_ref::<SpySurface>()
            .is_some()
    });
    assert!(is_spy);
}

#[gpui::test]
fn ui_003_drag_tab_onto_tab_bar_moves_tab_to_pane(cx: &mut TestAppContext) {
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut s = Shell::new_in(cx);
        s.layout.open_tab(
            "pane-1",
            Tab {
                id: "tab-a".into(),
                title: "A".into(),
                kind: TabKind::Placeholder,
            },
        );
        s.layout.open_tab(
            "pane-1",
            Tab {
                id: "tab-b".into(),
                title: "B".into(),
                kind: TabKind::Placeholder,
            },
        );
        s.split_right();
        s
    });
    visual.run_until_parked();

    let second_pane = shell.read_with(visual, |s, _| s.layout.pane_order()[1].clone());
    let tab_bounds = visual.debug_bounds("tab-tab-b").expect("tab-b bounds");
    let bar_selector: &'static str = Box::leak(format!("tab-bar-{second_pane}").into_boxed_str());
    let bar_bounds = visual.debug_bounds(bar_selector).expect("second tab bar");

    visual.simulate_mouse_down(tab_bounds.center(), MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(bar_bounds.center(), MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(bar_bounds.center(), MouseButton::Left, Modifiers::default());
    visual.run_until_parked();

    let counts = shell.read_with(visual, |s, _| {
        (
            s.layout.panes["pane-1"].tabs.len(),
            s.layout.panes[&second_pane].tabs.len(),
        )
    });
    assert_eq!(counts, (1, 1));
}

#[gpui::test]
fn ui_006_shell_handles_zoom_pane_focus_and_save_bindings(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("note.txt");
    fs::write(&file, "init").expect("write");

    let (shell, visual) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    let tab_id = shell
        .update(visual, |s, cx| s.open_file(&file, false, cx))
        .expect("open file");
    visual.run_until_parked();

    // Edit the file via EditorView, then focus Shell and trigger Mod+S to verify Shell routes Save.
    let ed_focus = shell.read_with(visual, |s, cx| {
        s.editor_view(&tab_id)
            .expect("editor")
            .read(cx)
            .focus_handle(cx)
    });
    visual.update(|window, cx| window.focus(&ed_focus, cx));
    visual.run_until_parked();
    visual.simulate_input("!");
    assert!(shell.read_with(visual, |s, cx| {
        s.editor_view(&tab_id).expect("editor").read(cx).is_dirty()
    }));

    focus_shell(&shell, visual);
    visual.simulate_keystrokes(&chord_str("Mod+S"));
    assert!(!shell.read_with(visual, |s, cx| {
        s.editor_view(&tab_id).expect("editor").read(cx).is_dirty()
    }));
    assert_eq!(fs::read_to_string(&file).expect("saved"), "init!");

    // Zoom in twice, then reset.
    visual.simulate_keystrokes(&chord_str("Mod+="));
    visual.simulate_keystrokes(&chord_str("Mod+="));
    assert!(shell.read_with(visual, |s, _| s.zoom_scale() > 1.15));
    visual.simulate_keystrokes(&chord_str("Mod+0"));
    assert!((shell.read_with(visual, |s, _| s.zoom_scale()) - 1.0).abs() < 0.01);

    // Split and cycle pane focus with Mod+] and Mod+[.
    visual.simulate_keystrokes(&chord_str("Mod+D"));
    let second = shell.read_with(visual, |s, _| s.layout.focused_pane.clone());
    visual.simulate_keystrokes(&chord_str("Mod+BracketLeft"));
    let first = shell.read_with(visual, |s, _| s.layout.focused_pane.clone());
    assert_ne!(first, second);
    visual.simulate_keystrokes(&chord_str("Mod+BracketRight"));
    assert_eq!(
        shell.read_with(visual, |s, _| s.layout.focused_pane.clone()),
        second
    );
}
