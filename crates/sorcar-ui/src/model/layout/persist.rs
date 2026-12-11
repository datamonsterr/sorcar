use super::Layout;
use serde::{Deserialize, Serialize};
use sorcar_core::store::Store;
use std::collections::BTreeMap;

/// Workspace layouts persisted as JSON in the core app-state store.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceLayouts {
    /// Active layout per workspace identifier.
    pub layouts: BTreeMap<String, Layout>,
    /// Currently selected workspace.
    pub active_workspace: Option<String>,
}
impl WorkspaceLayouts {
    /// Saves a workspace's current layout.
    pub fn save_active(&mut self, workspace: impl Into<String>, layout: Layout) {
        let id = workspace.into();
        self.active_workspace = Some(id.clone());
        self.layouts.insert(id, layout);
    }
    /// Selects a workspace and returns its saved layout.
    pub fn switch_to(&mut self, workspace: &str) -> Option<&Layout> {
        self.active_workspace = Some(workspace.to_owned());
        self.layouts.get(workspace)
    }
    /// Writes this map under an app-state key.
    pub fn persist(&self, store: &Store, key: &str) -> sorcar_core::error::Result<()> {
        store.set_app_state_json(key, self)
    }
    /// Reads this map from an app-state key.
    pub fn restore(store: &Store, key: &str) -> sorcar_core::error::Result<Option<Self>> {
        store.get_app_state_json(key)
    }
}
