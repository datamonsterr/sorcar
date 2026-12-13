//! Terminal pane creation with scrollback restore after the PTY is gone (TERM-010).

use gpui::{App, AppContext as _, Context, Entity};

use super::Shell;
use crate::model::layout::{Tab, TabKind};
use crate::model::terminal::SavedTerminal;
use crate::views::terminal_slot::{RecordingSurface, TerminalPane};

impl Shell {
    /// Builds the pane for a terminal tab. When the store holds a saved record for the tab, the
    /// surface factory is asked for a fresh shell in the saved cwd and the saved scrollback is
    /// shown read-only above it.
    pub(crate) fn make_terminal_pane(
        &self,
        tab: &Tab,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalPane> {
        let saved = self
            .store
            .as_ref()
            .and_then(|store| SavedTerminal::load(store, &self.workspace_id, &tab.id));
        let mut spawn_tab = tab.clone();
        if let Some(saved) = &saved
            && !saved.cwd.is_empty()
            && let TabKind::Terminal { cwd } = &mut spawn_tab.kind
        {
            *cwd = saved.cwd.clone();
        }
        let surface = self
            .make_terminal_surface(&spawn_tab)
            .unwrap_or_else(|| Box::new(RecordingSurface::new()));
        let sink = self.store.clone().map(|store| {
            let (workspace, tab_id) = (self.workspace_id.clone(), tab.id.clone());
            move |record: &SavedTerminal| {
                if let Err(error) = record.save(&store, &workspace, &tab_id) {
                    eprintln!("could not persist terminal {tab_id}: {error}");
                }
            }
        });
        cx.new(|cx| {
            let mut pane = TerminalPane::new(surface, cx);
            if let Some(saved) = saved {
                pane.set_restored(saved);
            }
            if let Some(sink) = sink {
                pane.set_persist_sink(sink);
            }
            pane
        })
    }

    /// Writes every open terminal's cwd and scrollback to the store immediately.
    pub fn persist_terminals(&self, cx: &mut App) {
        let panes: Vec<_> = self.terminals.values().cloned().collect();
        for pane in panes {
            pane.update(cx, |pane, _| {
                pane.try_persist(true);
            });
        }
    }

    /// Forgets saved state of a terminal tab that was closed on purpose.
    pub(crate) fn discard_terminal_state(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(pane) = self.terminals.get(tab_id) {
            pane.update(cx, |pane, _| pane.discard_persistence());
        }
        if let Some(store) = &self.store
            && let Err(error) =
                store.remove_app_state(&SavedTerminal::key(&self.workspace_id, tab_id))
        {
            self.inline_message = Some(error.to_string());
        }
    }
}
