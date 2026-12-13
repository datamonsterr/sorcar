//! Workspace-scoped terminal session retention.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::{TerminalHost, TerminalSession};

/// Keeps terminal handles alive independently of the currently active workspace.
#[derive(Clone)]
pub struct WorkspaceTerminals {
    host: Arc<TerminalHost>,
    sessions: Arc<Mutex<HashMap<String, Vec<TerminalSession>>>>,
}
impl WorkspaceTerminals {
    /// Creates an empty workspace terminal registry using `host` for new PTYs.
    pub fn new(host: Arc<TerminalHost>) -> Self {
        Self {
            host,
            sessions: Arc::default(),
        }
    }

    /// Opens a terminal for `workspace` at `cwd`, retaining it when another workspace is active.
    pub fn open(&self, workspace: impl Into<String>, cwd: impl AsRef<Path>) -> TerminalSession {
        let session = self.host.open(cwd, 80, 24);
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions
                .entry(workspace.into())
                .or_default()
                .push(session.clone());
        }
        session
    }

    /// Returns the retained session handles for a workspace, in open order.
    pub fn sessions(&self, workspace: &str) -> Vec<TerminalSession> {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(workspace).cloned())
            .unwrap_or_default()
    }
}
