//! Chat and board tabs opened from the command palette.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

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
        assert_eq!(shell.boards.len(), 1, "board view created");
    });
}
