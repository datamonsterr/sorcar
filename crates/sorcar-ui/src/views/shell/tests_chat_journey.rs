//! Golden desktop chat journey tests (QUAL-024 / CHAT-020) against an isolated runtime and
//! in-process fake SO supervisor.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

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

#[gpui::test]
fn qual_024_chat(cx: &mut TestAppContext) {
    let (_tmp, repo) = init_git_repo();
    let profile = tempfile::tempdir().expect("profile");
    let runtime = ChatTestRuntime::start(
        profile.path(),
        &[("claude-a", "claude", ok_script(CHAT_PROMPT, &[]))],
    );
    let chat_events = runtime.bridge.subscribe("chat");

    let (chat_id, run_id, workspace_path) = {
        let (shell, visual) = launch_shell(cx, profile.path(), &runtime);
        add_project(&repo, visual);

        let workspace = shell.read_with(visual, |shell, _| {
            shell.active_workspace().expect("selected workspace")
        });
        let workspace_path = workspace.path.to_string_lossy().into_owned();

        // Open Chat tab via the Command Palette (Mod+K -> "New Chat" -> Enter).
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
                    cwd: workspace_path.clone(),
                }
            );
            let view = shell.chats.get(&tab.id).expect("chat view").clone();
            (tab.id.clone(), view)
        });

        // Selected active workspace is visible in the chat view.
        assert!(
            visual.debug_bounds("chat-workspace").is_some(),
            "chat-workspace selector should be rendered"
        );
        let ws_text = chat_view.read_with(visual, |v, _| v.cwd.clone());
        assert_eq!(ws_text, workspace_path);

        // Wait for account catalog so `pick-harness-claude` is rendered, then click it.
        let deadline = Instant::now() + WAIT_TIMEOUT;
        while visual.debug_bounds("pick-harness-claude").is_none() {
            assert!(
                Instant::now() < deadline,
                "pick-harness-claude never appeared"
            );
            visual.run_until_parked();
        }
        click(visual, "pick-harness-claude");
        assert_eq!(
            chat_view.read_with(visual, |v, _| v
                .picker
                .harness
                .as_deref()
                .map(str::to_owned)),
            Some("claude".to_string())
        );

        // Focus composer, enter prompt, and click submit.
        let input = chat_view.read_with(visual, |v, _| v.input.clone());
        visual.update(|window, cx| window.focus(&input.read(cx).focus_handle(cx), cx));
        visual.simulate_input(CHAT_PROMPT);
        click(visual, "chat-submit");

        // Optimistic user turn is visible immediately before the assistant reply arrives.
        assert!(
            visual.debug_bounds("chat-item-0").is_some(),
            "optimistic user turn should render immediately on submit"
        );

        // Await causal `chat` finished event from the runtime event bus (no fixed sleep).
        let done_ev =
            await_causal_event(&chat_events, visual, "chat finished", WAIT_TIMEOUT, |ev| {
                ev.get("kind").and_then(Value::as_str) == Some("finished")
            })
            .unwrap_or_else(|err| {
                let state = chat_view.read_with(visual, |v, cx| {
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
        assert_eq!(
            done_ev.get("status").and_then(Value::as_str),
            Some("done"),
            "chat finished with non-done status: {done_ev:?}"
        );
        let chat_id = done_ev
            .get("chatId")
            .and_then(Value::as_str)
            .expect("chatId in status event")
            .to_string();

        // Pump UI until ChatView has drained events and refreshed its view + list.
        let deadline = Instant::now() + WAIT_TIMEOUT;
        loop {
            visual
                .executor()
                .advance_clock(std::time::Duration::from_millis(50));
            visual.run_until_parked();
            let ready = chat_view.read_with(visual, |v, _| {
                v.vm.as_ref()
                    .is_some_and(|vm| vm.status == ChatStatus::Done)
                    && v.chats.iter().any(|c| c.id == chat_id)
            });
            if ready {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "ChatView never reached Done with list entry"
            );
        }

        // Verify SO run has cwd == workspace_path, harness == Codex, isolation == none.
        let runs = runtime
            .tokio
            .block_on(runtime.conn.list_runs(ListRunsParams::default()))
            .expect("list_runs")
            .runs;
        assert_eq!(runs.len(), 1, "expected exactly one SO run: {runs:?}");
        let run_id = runs[0].id.clone();
        let run_view = runtime
            .tokio
            .block_on(runtime.conn.get_run(GetRunParams {
                run: run_id.clone(),
                diff: false,
                diff_stat: false,
                verbose: false,
            }))
            .expect("get_run");
        assert_eq!(run_view.cwd.as_deref(), Some(workspace_path.as_str()));
        assert_eq!(run_view.harness, Some(Harness::Claude));
        assert!(run_view.worktree.is_none() && run_view.branch.is_none());

        // Verify transcript order and existing event presentation: user -> tool(Done) -> assistant.
        chat_view.read_with(visual, |v, _| {
            let vm = v.vm.as_ref().expect("ChatViewModel");
            let lines = transcript_lines(vm);
            let user_idx = vm
                .items
                .iter()
                .position(|i| matches!(i, ItemView::User { text, .. } if text == CHAT_PROMPT))
                .expect("user turn");
            let tool_idx = vm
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
            let assistant_idx = vm
                .items
                .iter()
                .position(|i| matches!(i, ItemView::Assistant { .. }))
                .expect("assistant reply");
            assert!(user_idx < tool_idx && tool_idx < assistant_idx, "{lines:?}");
        });

        // Verify Shell updated TabKind::Chat with chat_id and title.
        shell.read_with(visual, |shell, _| {
            let tab = shell
                .layout
                .panes
                .values()
                .flat_map(|p| p.tabs.iter())
                .find(|t| t.id == tab_id)
                .expect("chat tab in shell");
            assert_eq!(
                tab.kind,
                TabKind::Chat {
                    chat_id: Some(chat_id.clone()),
                    cwd: workspace_path.clone(),
                }
            );
            assert_ne!(tab.title, "Chat", "tab title should reflect chat title");
        });

        (chat_id, run_id, workspace_path)
    };

    // Simulate app restart over the same profile Store, chats.db, and SO supervisor.
    let runtime = runtime.restart();
    let (shell, visual) = launch_shell(cx, profile.path(), &runtime);

    let (tab_title, chat_view) = shell.read_with(visual, |shell, _| {
        let tab = shell.layout.active_tab().expect("restored chat tab");
        assert_eq!(
            tab.kind,
            TabKind::Chat {
                chat_id: Some(chat_id.clone()),
                cwd: workspace_path.clone(),
            }
        );
        let view = shell
            .chats
            .get(&tab.id)
            .expect("restored chat view")
            .clone();
        (tab.title.clone(), view)
    });
    assert!(!tab_title.is_empty() && tab_title != "Chat");

    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        visual.run_until_parked();
        let loaded = chat_view.read_with(visual, |v, _| v.vm.is_some());
        if loaded {
            break;
        }
        assert!(Instant::now() < deadline, "restored ChatView never loaded");
    }

    chat_view.read_with(visual, |v, _| {
        let vm = v.vm.as_ref().expect("restored ChatViewModel");
        assert_eq!(vm.header.harness, "Claude");
        assert!(
            vm.items
                .iter()
                .any(|i| matches!(i, ItemView::User { text, .. } if text == CHAT_PROMPT)),
            "missing user turn in {vm:#?}"
        );
        assert!(
            vm.items
                .iter()
                .any(|i| matches!(i, ItemView::Assistant { .. })),
            "missing assistant reply in {vm:#?}"
        );
    });

    // Verify run association is preserved in chat.show.
    let shown = runtime
        .bridge
        .call("chat.show", json!({ "chat": chat_id }))
        .expect("chat.show after restart");
    assert_eq!(shown["runId"], json!(run_id));
}
