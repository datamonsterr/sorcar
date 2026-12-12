//! Terminal scrollback persisted across host reboots (no gpui).

use serde::{Deserialize, Serialize};
use sorcar_core::store::Store;

/// Maximum scrollback lines kept per terminal tab.
pub const MAX_SAVED_LINES: usize = 2000;

/// Last known cwd and scrollback of one terminal tab.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTerminal {
    /// Last known working directory; empty when unknown.
    pub cwd: String,
    /// Last scrollback lines, oldest first.
    pub lines: Vec<String>,
}

impl SavedTerminal {
    /// Builds a bounded record: trailing blank lines are dropped and only the newest
    /// [`MAX_SAVED_LINES`] lines are kept.
    pub fn capture(cwd: impl Into<String>, mut lines: Vec<String>) -> Self {
        while lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
        let excess = lines.len().saturating_sub(MAX_SAVED_LINES);
        lines.drain(..excess);
        Self {
            cwd: cwd.into(),
            lines,
        }
    }
    /// App-state key for a workspace's terminal tab.
    pub fn key(workspace: &str, tab_id: &str) -> String {
        format!("ui.terminal.{workspace}.{tab_id}")
    }
    /// Writes this record under the tab's key.
    pub fn save(
        &self,
        store: &Store,
        workspace: &str,
        tab_id: &str,
    ) -> sorcar_core::error::Result<()> {
        store.set_app_state_json(&Self::key(workspace, tab_id), self)
    }
    /// Reads the record for a tab, if one was saved.
    pub fn load(store: &Store, workspace: &str, tab_id: &str) -> Option<Self> {
        store
            .get_app_state_json(&Self::key(workspace, tab_id))
            .ok()
            .flatten()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn capture_bounds_and_trims() {
        let lines: Vec<String> = (0..2500)
            .map(|i| format!("l{i}"))
            .chain([String::new()])
            .collect();
        let saved = SavedTerminal::capture("/x", lines);
        assert_eq!(saved.lines.len(), MAX_SAVED_LINES);
        assert_eq!(saved.lines.last().map(String::as_str), Some("l2499"));
        assert_eq!(saved.lines.first().map(String::as_str), Some("l500"));
    }

    #[test]
    fn roundtrips_through_store() {
        let store = Store::open_in_memory().unwrap();
        let saved = SavedTerminal::capture("/proj", vec!["a".into(), "b".into()]);
        saved.save(&store, "ws", "terminal-1").unwrap();
        assert_eq!(SavedTerminal::load(&store, "ws", "terminal-1"), Some(saved));
        assert_eq!(SavedTerminal::load(&store, "ws", "terminal-2"), None);
    }
}
