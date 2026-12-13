//! Chat and board tabs opened from the command palette.

use std::sync::Arc;

use gpui::TestAppContext;

use super::Shell;

#[gpui::test]
fn ui_009_palette_opens_chat_and_board_tabs(cx: &mut TestAppContext) {
    use crate::model::bridge::FakeBridge;
    use crate::model::keymap::Action;
    use crate::model::layout::TabKind;
    let (shell, cx) = cx.add_window_view(|_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.set_bridge(Arc::new(FakeBridge::new()), cx);
        shell
    });
    shell.update(cx, |shell, cx| {
        shell.run_keymap_action(Action::NewChat, None, cx);
        shell.run_keymap_action(Action::OpenBoard, None, cx);
        let kinds: Vec<TabKind> = shell
            .layout
            .panes
            .values()
            .flat_map(|p| p.tabs.iter().map(|t| t.kind.clone()))
            .collect();
        assert!(
            kinds
                .iter()
                .any(|k| matches!(k, TabKind::Chat { chat_id: None, .. }))
        );
        assert!(
            kinds
                .iter()
                .any(|k| matches!(k, TabKind::Board { run_id: None }))
        );
        assert_eq!(shell.chats.len(), 1, "chat view created");
        assert_eq!(shell.panels.boards.len(), 1, "board view created");
    });
}

#[gpui::test]
fn acct_015_settings_requests_accounts(cx: &mut TestAppContext) {
    use crate::model::{bridge::FakeBridge, keymap::Action};
    let bridge = Arc::new(FakeBridge::new());
    let (shell, cx) = cx.add_window_view(|_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.set_bridge(bridge.clone(), cx);
        shell
    });
    shell.update(cx, |s, cx| {
        s.run_keymap_action(Action::OpenSettings, None, cx)
    });
    cx.run_until_parked();
    assert_eq!(bridge.calls_to("account.list").len(), 1);
}

#[gpui::test]
fn orch_033_timeline_and_agents_load_only_owned_snapshots(cx: &mut TestAppContext) {
    use crate::model::{bridge::FakeBridge, keymap::Action};
    let bridge = Arc::new(FakeBridge::new());
    let (shell, cx) = cx.add_window_view(|_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.set_bridge(bridge.clone(), cx);
        shell
    });
    for action in [Action::OpenAgents, Action::OpenTimeline] {
        shell.update(cx, |s, cx| s.run_keymap_action(action, None, cx));
        cx.run_until_parked();
    }
    assert_eq!(bridge.calls_to("workers.snapshot").len(), 2);
}

#[gpui::test]
fn orch_034_timeline_needs_two_children_and_enabled_preference(cx: &mut TestAppContext) {
    use crate::model::layout::LayoutTreeExt as _;
    use crate::model::{bridge::FakeBridge, layout::TabKind};
    use serde_json::json;
    let fake = Arc::new(FakeBridge::new());
    let (shell, cx) = cx.add_window_view(|_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.set_bridge(fake.clone(), cx);
        shell
    });
    for (enabled, count) in [(false, 2), (true, 0), (true, 1), (true, 2)] {
        let mut rows = vec![json!({"depth":0})];
        rows.extend((0..count).map(|_| json!({"depth":1})));
        fake.set_default("workers.snapshot", Ok(json!({"rows":rows})));
        shell.update(cx, |s, cx| {
            s.panels.auto_timeline = enabled;
            s.open_chat(Some("chat".into()), ".", cx);
        });
        cx.run_until_parked();
        shell.update(cx, |s, _| {
            assert_eq!(
                matches!(
                    s.layout.active_tab().map(|t| &t.kind),
                    Some(TabKind::Timeline { .. })
                ),
                enabled && count >= 2
            );
        });
    }
}

#[gpui::test]
fn orch_032_worker_chat_observes_existing_run(cx: &mut TestAppContext) {
    use crate::model::{bridge::FakeBridge, layout::TabKind};
    let bridge = Arc::new(FakeBridge::new());
    let (shell, cx) = cx.add_window_view(|_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.set_bridge(bridge.clone(), cx);
        shell
    });
    shell.update(cx, |s, cx| {
        s.open_tab_of(
            "Chat",
            TabKind::WorkerChat {
                run: "worker-2".into(),
            },
            cx,
        )
    });
    cx.run_until_parked();
    let calls = bridge.calls_to("workers.snapshot");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["run"], "worker-2");
    assert!(bridge.calls_to("chat.start").is_empty());
}

#[gpui::test]
fn orch_033_new_tab_menu_opens_timeline(cx: &mut TestAppContext) {
    use crate::model::{keymap::Action, shell::palette::PaletteItem};
    use crate::views::palette::PaletteEvent;
    let (shell, cx) = cx.add_window_view(|_, cx| Shell::new_in(cx));
    shell.update(cx, |s, cx| {
        s.open_tab_menu(None, cx);
        s.handle_palette_event(&PaletteEvent::QueryChanged("timeline".into()), cx);
        assert!(matches!(
            s.palette_items.first(),
            Some(PaletteItem::Command {
                action: Action::OpenTimeline,
                ..
            })
        ));
        s.handle_palette_event(&PaletteEvent::Submit(0), cx);
        assert!(
            s.layout
                .panes
                .values()
                .flat_map(|pane| &pane.tabs)
                .any(|tab| matches!(tab.kind, crate::model::layout::TabKind::Timeline { .. }))
        );
    });
}
