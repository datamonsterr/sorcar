use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext};
use serde_json::json;
use sorcar_core::store::Store;
use sorcar_git::Git;

use crate::model::layout::{LayoutTreeExt, TabKind};
use crate::runtime_tests::{TestRuntime, start_ptyd};
use crate::views::{keys, terminal_ptyd::ptyd_surface_factory};

use super::Shell;
use super::tests::{chord_str, focus_shell, init_git_repo};

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Modifiers::default());
    visual.run_until_parked();
}

fn launch_shell<'a>(
    cx: &'a mut TestAppContext,
    directory: &Path,
    runtime: &TestRuntime,
    factory: Option<super::TerminalSurfaceFactory>,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let store =
        Rc::new(Store::open(sorcar_core::paths::db_path(directory)).expect("profile store"));
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.set_bridge(runtime.bridge.clone(), cx);
        if let Some(factory) = factory {
            shell.set_terminal_surface_factory(factory);
        }
        shell.attach_store_in(store, cx);
        shell
    });
    visual.run_until_parked();
    (shell, visual)
}

fn add_project(repo: &Path, visual: &mut VisualTestContext) {
    click(visual, "add-project-button");
    visual.simulate_input(&repo.to_string_lossy());
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
}

#[gpui::test]
fn qual_024_create_workspace(cx: &mut TestAppContext) {
    let (_tmp, repo) = init_git_repo();
    let profile = tempfile::tempdir().expect("profile");
    let runtime = TestRuntime::start(profile.path());
    let (host, _daemon) = runtime
        .tokio
        .block_on(start_ptyd(profile.path(), runtime.bridge.clone()));
    let (shell, visual) = launch_shell(
        cx,
        profile.path(),
        &runtime,
        Some(ptyd_surface_factory(host)),
    );

    add_project(&repo, visual);
    let selector = shell.read_with(visual, |shell, _| {
        format!("new-ws-{}", shell.sidebar_model().groups[0].project.id)
    });
    click(visual, Box::leak(selector.into_boxed_str()));
    visual.simulate_input("task-a");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();

    let workspace = shell.read_with(visual, |shell, cx| {
        let workspace = shell.active_workspace().expect("selected workspace");
        let tab = shell.layout.active_tab().expect("initial terminal tab");
        assert_eq!(
            tab.kind,
            TabKind::Terminal {
                cwd: workspace.path.to_string_lossy().into_owned()
            }
        );
        assert!(
            shell
                .terminal_pane(&tab.id)
                .is_some_and(|pane| pane.read(cx).surface().is_alive())
        );
        workspace
    });
    assert_eq!(
        Git::new(&workspace.path)
            .run(["branch", "--show-current"])
            .unwrap()
            .trim(),
        "task-a"
    );
    let persisted = runtime
        .bridge
        .call("workspace.show", json!({}))
        .expect("runtime active workspace");
    assert_eq!(persisted["id"], workspace.id.as_str());
    let selector = format!("id:{}", workspace.id);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let terminals = runtime
            .bridge
            .call("terminal.list", json!({ "workspace": selector }))
            .expect("workspace terminals");
        if let Some(terminal) = terminals.get(0) {
            assert_eq!(terminal["cwd"], json!(workspace.path));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "terminal was never created in the worktree"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui::test]
fn qual_024_open_terminal(cx: &mut TestAppContext) {
    let (_tmp, repo) = init_git_repo();
    let profile = tempfile::tempdir().expect("profile");
    let runtime = TestRuntime::start(profile.path());
    let (host, _daemon) = runtime
        .tokio
        .block_on(start_ptyd(profile.path(), runtime.bridge.clone()));
    let (shell, visual) = launch_shell(
        cx,
        profile.path(),
        &runtime,
        Some(ptyd_surface_factory(host)),
    );
    add_project(&repo, visual);
    focus_shell(&shell, visual);
    visual.dispatch_action(keys::NewTerminal);
    let terminal = shell.read_with(visual, |shell, _| {
        let id = &shell.layout.active_tab().expect("terminal tab").id;
        shell.terminal_pane(id).unwrap().clone()
    });
    visual.update(|window, cx| window.focus(&terminal.read(cx).focus_handle(cx), cx));
    visual.simulate_keystrokes("e c h o space h i enter");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if terminal.read_with(visual, |terminal, _| {
            terminal.surface().grid().is_some()
                && terminal
                    .surface()
                    .visible_lines()
                    .iter()
                    .any(|line| line.trim() == "hi")
        }) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "terminal grid did not show command output"
        );
        std::thread::sleep(Duration::from_millis(10));
        visual.run_until_parked();
    }
    let terminals = runtime
        .bridge
        .call("terminal.list", json!({}))
        .expect("registered terminal");
    assert_eq!(terminals.as_array().unwrap().len(), 1);
    assert!(terminals[0]["workspace"].is_string());
}

#[gpui::test]
fn qual_024_edit_commit(cx: &mut TestAppContext) {
    let (_tmp, repo) = init_git_repo();
    let git = Git::new(&repo);
    git.run(["config", "user.name", "test"])
        .expect("git user name");
    git.run(["config", "user.email", "test@example.com"])
        .expect("git user email");
    let profile = tempfile::tempdir().expect("profile");
    let runtime = TestRuntime::start(profile.path());
    let (shell, visual) = launch_shell(cx, profile.path(), &runtime, None);

    add_project(&repo, visual);
    click(visual, "explorer-entry-README.md");
    let editor = shell.read_with(visual, |shell, _| {
        let tab = shell.layout.active_tab().expect("editor tab");
        shell.editor_view(&tab.id).expect("editor view").clone()
    });
    visual.update(|window, cx| window.focus(&editor.read(cx).focus_handle(cx), cx));
    visual.simulate_input("edited");
    visual.simulate_keystrokes(&chord_str("Mod+S"));
    assert!(
        std::fs::read_to_string(repo.join("README.md"))
            .unwrap()
            .contains("edited")
    );

    click(visual, "right-tab-source-control");
    click(visual, "stage-README.md");
    click(visual, "commit-message");
    visual.simulate_input("Save the edit");
    click(visual, "Commit");

    assert_eq!(
        git.run(["log", "-1", "--format=%s"]).unwrap().trim(),
        "Save the edit"
    );
    assert!(shell.read_with(visual, |shell, cx| {
        let panel = shell.source_control_panel().expect("source control");
        panel.read(cx).model().rows.is_empty()
    }));
}
