//! Golden desktop chat journey tests (QUAL-024 / CHAT-020) against an isolated runtime and
//! in-process fake SO supervisor.
#![cfg(unix)]
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

use gpui::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use so_core::Harness;
use so_core::proto::{GetRunParams, ListRunsParams};
use sorcar_agents::status::ChatStatus;
use sorcar_agents::tools::ToolState;
use sorcar_agents::view::ItemView;
use sorcar_core::store::Store;
use sorcar_so::testing::{WAIT_TIMEOUT, ok_script};

use crate::chat_runtime_tests::{ChatTestRuntime, await_causal_event};
use crate::model::chat::transcript_lines;
use crate::model::layout::{LayoutTreeExt, TabKind};
use crate::views::chat::ChatView;
use crate::views::keys;

use super::Shell;
use super::tests::{chord_str, focus_shell, init_git_repo};

const CHAT_PROMPT: &str = "Explain this project";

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
    runtime: &ChatTestRuntime,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    cx.update(|cx| cx.bind_keys(keys::all_bindings()));
    let store =
        Rc::new(Store::open(sorcar_core::paths::db_path(directory)).expect("profile store"));
    let (shell, visual) = cx.add_window_view(|_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.set_bridge(runtime.bridge.clone(), cx);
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

struct OpenChat<'a> {
    shell: Entity<Shell>,
    chat_view: Entity<ChatView>,
    visual: &'a mut VisualTestContext,
    tab_id: String,
    workspace_path: String,
}

fn open_and_submit<'a>(
    cx: &'a mut TestAppContext,
    repo: &Path,
    profile: &Path,
    runtime: &ChatTestRuntime,
) -> OpenChat<'a> {
    let (shell, visual) = launch_shell(cx, profile, runtime);
    add_project(repo, visual);
    let workspace_path = shell
        .read_with(visual, |shell, _| {
            shell.active_workspace().expect("selected workspace")
        })
        .path
        .to_string_lossy()
        .into_owned();
    focus_shell(&shell, visual);
    visual.simulate_keystrokes(&chord_str("Mod+K"));
    visual.run_until_parked();
    visual.simulate_input("New Chat");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    let (tab_id, chat_view) = shell.read_with(visual, |shell, _| {
        let tab = shell.layout.active_tab().expect("active chat tab");
        assert_eq!(
            tab.kind,
            TabKind::Chat {
                chat_id: None,
                cwd: workspace_path.clone()
            }
        );
        (
            tab.id.clone(),
            shell.chats.get(&tab.id).expect("chat view").clone(),
        )
    });
    assert!(visual.debug_bounds("chat-workspace").is_some());
    assert_eq!(
        chat_view.read_with(visual, |v, _| v.cwd.clone()),
        workspace_path
    );
    select_harnesses(visual, &chat_view);
    let input = chat_view.read_with(visual, |v, _| v.input.clone());
    visual.update(|window, cx| window.focus(&input.read(cx).focus_handle(cx), cx));
    visual.simulate_input(CHAT_PROMPT);
    click(visual, "chat-submit");
    assert!(visual.debug_bounds("chat-item-0").is_some());
    OpenChat {
        shell,
        chat_view,
        visual,
        tab_id,
        workspace_path,
    }
}

fn select_harnesses(visual: &mut VisualTestContext, chat_view: &Entity<ChatView>) {
    let deadline = Instant::now() + WAIT_TIMEOUT;
    while visual.debug_bounds("pick-harness-claude").is_none()
        || visual.debug_bounds("pick-harness-codex").is_none()
    {
        assert!(
            Instant::now() < deadline,
            "Claude and Codex harness choices never appeared"
        );
        visual.run_until_parked();
    }
    click(visual, "pick-harness-claude");
    assert_eq!(
        chat_view.read_with(visual, |v, _| v.picker.harness.clone()),
        Some("claude".into())
    );
    click(visual, "pick-harness-codex");
    assert_eq!(
        chat_view.read_with(visual, |v, _| v.picker.harness.clone()),
        Some("codex".into())
    );
}

fn wait_for_done(open: &mut OpenChat<'_>, events: &std::sync::mpsc::Receiver<Value>) -> String {
    let done = await_causal_event(events, open.visual, "chat finished", WAIT_TIMEOUT, |ev| {
        ev.get("kind").and_then(Value::as_str) == Some("finished")
    })
    .unwrap_or_else(|err| {
        let state = open.chat_view.read_with(open.visual, |v, cx| {
            format!(
                "chat_id={:?} pending={:?} banner={:?} vm_status={:?} draft={:?}",
                v.chat_id,
                v.pending_user,
                v.banner(),
                v.vm.as_ref().map(|m| m.status),
                v.draft(cx),
            )
        });
        panic!("{err}; {state}");
    });
    assert_eq!(done.get("status").and_then(Value::as_str), Some("done"));
    done.get("chatId")
        .and_then(Value::as_str)
        .expect("chatId in status event")
        .to_string()
}

fn wait_for_view_done(open: &mut OpenChat<'_>, chat_id: &str) {
    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        open.visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(50));
        open.visual.run_until_parked();
        if open.chat_view.read_with(open.visual, |v, _| {
            v.vm.as_ref()
                .is_some_and(|vm| vm.status == ChatStatus::Done)
                && v.chats.iter().any(|c| c.id == chat_id)
        }) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "ChatView never reached Done with list entry"
        );
    }
}

fn verify_run(runtime: &ChatTestRuntime, workspace_path: &str) -> String {
    let runs = runtime
        .tokio
        .block_on(runtime.conn.list_runs(ListRunsParams::default()))
        .expect("list_runs")
        .runs;
    assert_eq!(runs.len(), 1, "expected exactly one SO run: {runs:?}");
    let run_id = runs[0].id.clone();
    let run = runtime
        .tokio
        .block_on(runtime.conn.get_run(GetRunParams {
            run: run_id.clone(),
            diff: false,
            diff_stat: false,
            verbose: false,
        }))
        .expect("get_run");
    assert_eq!(run.cwd.as_deref(), Some(workspace_path));
    assert_eq!(run.harness, Some(Harness::Codex));
    assert!(run.worktree.is_none() && run.branch.is_none());
    run_id
}

fn verify_transcript(open: &OpenChat<'_>) {
    open.chat_view.read_with(open.visual, |v, _| {
        let vm = v.vm.as_ref().expect("ChatViewModel");
        let lines = transcript_lines(vm);
        let user = vm
            .items
            .iter()
            .position(|i| matches!(i, ItemView::User { text, .. } if text == CHAT_PROMPT))
            .expect("user turn");
        let tool = vm
            .items
            .iter()
            .position(|i| {
                matches!(
                    i,
                    ItemView::Tool {
                        state: ToolState::Done,
                        ..
                    }
                )
            })
            .expect("done tool row");
        let assistant = vm
            .items
            .iter()
            .position(
                |i| matches!(i, ItemView::Assistant { text, .. } if text == "Project summary."),
            )
            .expect("assistant reply");
        assert_eq!(
            vm.items
                .iter()
                .filter(|i| matches!(i, ItemView::Assistant { .. }))
                .count(),
            1
        );
        assert!(user < tool && tool < assistant, "{lines:?}");
    });
}

fn verify_tab(open: &OpenChat<'_>, chat_id: &str) {
    open.shell.read_with(open.visual, |shell, _| {
        let tab = shell
            .layout
            .panes
            .values()
            .flat_map(|p| p.tabs.iter())
            .find(|t| t.id == open.tab_id)
            .expect("chat tab in shell");
        assert_eq!(
            tab.kind,
            TabKind::Chat {
                chat_id: Some(chat_id.to_string()),
                cwd: open.workspace_path.clone(),
            }
        );
        assert_ne!(tab.title, "Chat", "tab title should reflect chat title");
    });
}

fn verify_restored(
    cx: &mut TestAppContext,
    profile: &Path,
    runtime: &ChatTestRuntime,
    chat_id: &str,
    run_id: &str,
    workspace_path: &str,
) {
    let (shell, visual) = launch_shell(cx, profile, runtime);
    let (title, view) = shell.read_with(visual, |shell, _| {
        let tab = shell.layout.active_tab().expect("restored chat tab");
        assert_eq!(
            tab.kind,
            TabKind::Chat {
                chat_id: Some(chat_id.to_string()),
                cwd: workspace_path.to_string(),
            }
        );
        (
            tab.title.clone(),
            shell
                .chats
                .get(&tab.id)
                .expect("restored chat view")
                .clone(),
        )
    });
    assert!(!title.is_empty() && title != "Chat");
    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        visual.run_until_parked();
        if view.read_with(visual, |v, _| v.vm.is_some()) {
            break;
        }
        assert!(Instant::now() < deadline, "restored ChatView never loaded");
    }
    view.read_with(visual, |v, _| {
        let vm = v.vm.as_ref().expect("restored ChatViewModel");
        assert_eq!(vm.header.harness, "Codex");
        assert!(
            vm.items
                .iter()
                .any(|i| matches!(i, ItemView::User { text, .. } if text == CHAT_PROMPT))
        );
        assert!(
            vm.items.iter().any(
                |i| matches!(i, ItemView::Assistant { text, .. } if text == "Project summary.")
            )
        );
    });
    let shown = runtime
        .bridge
        .call("chat.show", json!({ "chat": chat_id }))
        .expect("chat.show after restart");
    assert_eq!(shown["runId"], json!(run_id));
}

#[gpui::test]
fn qual_024_chat(cx: &mut TestAppContext) {
    let (_tmp, repo) = init_git_repo();
    let profile = tempfile::tempdir().expect("profile");
    let env = sorcar_so::testing::SoTestEnv::new();
    env.write_account("claude-a", "claude", 4, &ok_script(CHAT_PROMPT, &[]));
    env.write_codex_account("codex-a", 4, &crate::chat_runtime_tests::codex_script());
    let runtime = ChatTestRuntime::start_with_env(profile.path(), env);
    let events = runtime.bridge.subscribe("chat");
    let (chat_id, run_id, workspace_path) = {
        let mut open = open_and_submit(cx, &repo, profile.path(), &runtime);
        let chat_id = wait_for_done(&mut open, &events);
        wait_for_view_done(&mut open, &chat_id);
        let run_id = verify_run(&runtime, &open.workspace_path);
        verify_transcript(&open);
        verify_tab(&open, &chat_id);
        (chat_id, run_id, open.workspace_path.clone())
    };
    let runtime = runtime.restart();
    verify_restored(
        cx,
        profile.path(),
        &runtime,
        &chat_id,
        &run_id,
        &workspace_path,
    );
}

#[gpui::test]
fn qual_024_orchestrate(cx: &mut TestAppContext) {
    use crate::views::board::BoardView;
    let (_tmp, repo) = init_git_repo();
    let profile = tempfile::tempdir().expect("profile");
    let env = sorcar_so::testing::SoTestEnv::new();
    // Leave the turn open until supervisor shutdown so the worktree remains inspectable.
    let script = crate::chat_runtime_tests::codex_script();
    env.write_codex_account(
        "codex-a",
        1,
        &script.lines().take(5).collect::<Vec<_>>().join("\n"),
    );
    let runtime = ChatTestRuntime::start_with_env(profile.path(), env);
    let (board, visual) = cx.add_window_view(|_, cx| {
        BoardView::new(runtime.bridge.clone(), None, cx).in_workspace(repo.clone())
    });
    visual.run_until_parked();
    let input = |text: &str, visual: &mut VisualTestContext| {
        board.update(visual, |v, cx| {
            v.input.update(cx, |i, cx| i.reset(text, "", cx))
        });
    };
    click(visual, "board-new-orchestration");
    input("Ship the search improvements", visual);
    click(visual, "board-create-orchestration");
    let card = |title: &str, visual: &mut VisualTestContext| {
        board.read_with(visual, |v, _| {
            v.snapshot()
                .expect("board")
                .board
                .columns
                .iter()
                .flat_map(|c| &c.cards)
                .find(|c| c.title == title)
                .cloned()
                .unwrap_or_else(|| panic!("missing {title}: {:?}", v.notice))
        })
    };
    click(visual, "board-add-task");
    input("Add fixtures", visual);
    click(visual, "board-create-task");
    let dep = card("Add fixtures", visual);
    assert_eq!(dep.display, "ready");
    click(visual, "board-add-task");
    input("Implement parser", visual);
    board.update(visual, |v, cx| v.toggle_dependency(&dep.task_id, cx));
    click(visual, "board-create-task");
    let task = card("Implement parser", visual);
    assert_eq!(task.display, "pending");
    assert_eq!(task.deps[0].task_id, dep.task_id);
    runtime
        .bridge
        .call(
            "orchestration.task-update",
            json!({"id":dep.task_id,"status":"completed","result":"fixtures added"}),
        )
        .expect("complete dependency");
    board.update(visual, |v, cx| v.refresh(cx));
    visual.run_until_parked();
    assert_eq!(card("Implement parser", visual).display, "ready");
    board.update(visual, |v, cx| {
        v.open_card(&task.task_id, cx);
        v.choose_dispatch(&task.task_id, cx);
    });
    visual.run_until_parked();
    click(visual, "board-harness-codex");
    click(visual, "board-dispatch-confirm");
    let deadline = Instant::now() + WAIT_TIMEOUT;
    let dispatch = loop {
        board.update(visual, |v, cx| v.refresh(cx));
        visual.run_until_parked();
        if let Some(d) = card("Implement parser", visual).live_dispatch
            && d.worktree.is_some()
        {
            break d;
        }
        assert!(
            Instant::now() < deadline,
            "{:?}",
            board.read_with(visual, |v, _| v.notice.clone())
        );
    };
    assert_eq!(dispatch.harness.as_deref(), Some("codex"));
    let worker = Path::new(dispatch.worktree.as_deref().unwrap());
    assert!(worker.join("README.md").exists());
    assert_ne!(worker, repo);
    board.update(visual, |v, cx| {
        v.open_card(&task.task_id, cx);
        v.choose_dispatch(&task.task_id, cx);
        v.refresh(cx);
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("board-harness-codex").is_none());
    verify_single_worker(&runtime, &repo, &dispatch.so_run_id);
}

fn verify_single_worker(runtime: &ChatTestRuntime, repo: &Path, run_id: &str) {
    let runs = runtime
        .tokio
        .block_on(runtime.conn.list_runs(ListRunsParams::default()))
        .unwrap()
        .runs;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, run_id);
    let snapshot = runtime
        .bridge
        .call("workers.snapshot", json!({"run":run_id}))
        .expect("Board workers");
    assert_eq!(snapshot["rows"][0]["run"]["id"], run_id);
    assert_eq!(snapshot["rows"].as_array().unwrap().len(), 1);
    let trees = sorcar_git::test_repo::hermetic_git()
        .args(["worktree", "list", "--porcelain"])
        .current_dir(repo)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&trees.stdout)
            .matches("worktree ")
            .count(),
        2
    );
}

#[path = "tests_chat_control.rs"]
mod tests_chat_control;
