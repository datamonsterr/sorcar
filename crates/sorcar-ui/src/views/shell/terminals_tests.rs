//! TERM-010: scrollback restore after the PTY host is gone.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::TestAppContext;
use sorcar_core::store::Store;

use super::Shell;
use crate::model::layout::{LayoutTreeExt, TabKind};
use crate::views::terminal_slot::{RecordingSurface, TerminalSurface};

#[gpui::test]
fn term_010_reopen_after_host_loss_shows_readonly_scrollback_and_respawns_in_last_cwd(
    cx: &mut TestAppContext,
) {
    let store = Rc::new(Store::open_in_memory().unwrap());

    // First run: a live terminal reports cwd /proj/sub and some output, then the host dies.
    {
        let store = Rc::clone(&store);
        let (shell, visual) = cx.add_window_view(move |_, cx| {
            let mut shell = Shell::new_in(cx);
            shell.attach_store(store);
            shell.set_terminal_surface_factory(Arc::new(|_| {
                let mut surface = RecordingSurface::new();
                surface.set_lines(vec!["$ make".into(), "build ok".into(), String::new()]);
                surface.set_cwd("/proj/sub");
                Box::new(surface)
            }));
            shell.open_terminal("/proj", cx);
            shell
        });
        visual.run_until_parked();
        visual.update(|_, cx| {
            let panes: Vec<_> = shell.read(cx).terminals.values().cloned().collect();
            for pane in panes {
                pane.update(cx, |pane, _| {
                    pane.try_persist(true);
                });
            }
        });
    }

    // Reopen: the old session is gone; the factory is asked for a shell in the saved cwd.
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked_factory = Arc::clone(&asked);
    let store_b = Rc::clone(&store);
    let (shell, visual) = cx.add_window_view(move |_, cx| {
        let mut shell = Shell::new_in(cx);
        shell.attach_store(store_b);
        shell.set_terminal_surface_factory(Arc::new(move |tab| {
            if let TabKind::Terminal { cwd } = &tab.kind {
                asked_factory.lock().unwrap().push(cwd.clone());
            }
            Box::new(RecordingSurface::new())
        }));
        shell.open_terminal("/proj", cx);
        shell
    });
    visual.run_until_parked();

    assert_eq!(*asked.lock().unwrap(), vec!["/proj/sub".to_owned()]);
    visual.read(|cx| {
        let shell = shell.read(cx);
        let tab_id = shell.layout.active_tab().unwrap().id.clone();
        let pane = shell.terminal_pane(&tab_id).unwrap().read(cx);
        let restored = pane.restored().expect("restored scrollback");
        assert_eq!(restored.lines, vec!["$ make", "build ok"]);
        let surface = (pane.surface() as &dyn std::any::Any)
            .downcast_ref::<RecordingSurface>()
            .unwrap();
        assert!(
            surface.written().is_empty(),
            "restored text never reaches the PTY"
        );
        assert!(surface.is_alive());
    });
}
