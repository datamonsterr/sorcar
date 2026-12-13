//! Editor locations.
use super::Shell;
use crate::model::files::{build_exclude_path_prefixes, paths_match};
use crate::model::layout::{TabId, TabKind};
use std::path::PathBuf;
impl Shell {
    pub(crate) fn quick_open_location(&self) -> Option<(PathBuf, Vec<String>)> {
        let root = self.active_workspace_root()?;
        let root_str = root.to_string_lossy();
        let other_paths: Vec<_> = self
            .sidebar
            .groups
            .iter()
            .flat_map(|g| g.rows.iter())
            .map(|r| r.workspace.path.to_string_lossy())
            .collect();
        let other_refs: Vec<&str> = other_paths.iter().map(|p| p.as_ref()).collect();
        let exclude_prefixes = build_exclude_path_prefixes(&root_str, &other_refs);
        Some((root, exclude_prefixes))
    }

    pub(super) fn find_editor_tab_by_path(&self, target: &str) -> Option<(String, TabId)> {
        for (pane_id, pane) in &self.layout.panes {
            for tab in &pane.tabs {
                if let TabKind::Editor { path, .. } = &tab.kind
                    && paths_match(path, target)
                {
                    return Some((pane_id.clone(), tab.id.clone()));
                }
            }
        }
        None
    }
}
