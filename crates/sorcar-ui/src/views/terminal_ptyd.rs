//! `sorcar-ptyd` backed implementation of the terminal pane surface.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use sorcar_terminal::emulator::GridSnapshot;

use crate::model::layout::{Tab, TabKind};
use crate::model::terminal::{TerminalHost, TerminalSession, WorkspaceTerminals};
use crate::views::shell::TerminalSurfaceFactory;
use crate::views::terminal_slot::TerminalSurface;

/// PTY daemon session exposed to the terminal pane.
pub struct PtydSurface {
    session: TerminalSession,
}
impl PtydSurface {
    /// Creates a surface for an already opened session.
    pub fn new(session: TerminalSession) -> Self {
        Self { session }
    }
    /// Returns the model session used by this surface.
    pub fn session(&self) -> &TerminalSession {
        &self.session
    }
}
impl TerminalSurface for PtydSurface {
    fn title(&self) -> String {
        self.session.title()
    }
    fn write_input(&mut self, bytes: &[u8]) {
        let _ = self.session.write_input(bytes.to_vec()); // ignore: a stopped terminal cannot receive input
    }
    fn resize(&mut self, cols: u16, rows: u16) {
        let _ = self.session.resize(cols, rows); // ignore: a stopped terminal has no grid to resize
    }
    fn is_alive(&self) -> bool {
        self.session.is_alive()
    }
    fn error(&self) -> Option<String> {
        self.session.error()
    }
    fn visible_lines(&self) -> Vec<String> {
        self.session.visible_lines()
    }
    fn grid(&self) -> Option<GridSnapshot> {
        self.session.grid()
    }
    fn history_lines(&self) -> Vec<String> {
        let mut lines = self.session.scrollback();
        lines.extend(self.session.visible_lines());
        lines
    }
    fn cwd(&self) -> Option<PathBuf> {
        Some(self.session.cwd()).filter(|cwd| !cwd.as_os_str().is_empty())
    }
}

/// Creates the factory accepted by [`crate::views::shell::Shell::set_terminal_surface_factory`].
///
/// The shell tab carries its cwd but no workspace id, so this factory uses the cwd's lossless
/// path string as the workspace key. Callers that manage sessions directly can use
/// [`WorkspaceTerminals::open`] with their canonical workspace id instead.
pub fn ptyd_surface_factory(host: Arc<TerminalHost>) -> TerminalSurfaceFactory {
    let workspaces = WorkspaceTerminals::new(host);
    let sessions = Arc::new(Mutex::new(std::collections::HashMap::<
        String,
        TerminalSession,
    >::new()));
    Arc::new(move |tab: &Tab| {
        if let Ok(sessions) = sessions.lock()
            && let Some(session) = sessions.get(&tab.id)
        {
            return Box::new(PtydSurface::new(session.clone()));
        }
        let cwd = match &tab.kind {
            TabKind::Terminal { cwd } => PathBuf::from(cwd),
            _ => PathBuf::from("."),
        };
        let key = cwd.to_string_lossy().into_owned();
        let session = workspaces.open(key, cwd);
        if let Ok(mut sessions) = sessions.lock() {
            sessions.insert(tab.id.clone(), session.clone());
        }
        Box::new(PtydSurface::new(session))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sorcar_rpc::profile::Profile;
    use sorcar_runtime::{RuntimeBuilder, RuntimeHandle};
    use std::time::{Duration, Instant};

    async fn host(
        dir: &tempfile::TempDir,
    ) -> (
        Arc<TerminalHost>,
        tokio::task::JoinHandle<std::io::Result<()>>,
        RuntimeHandle,
    ) {
        let runtime = RuntimeBuilder::new(Profile::at(dir.path()))
            .with_terminals()
            .expect("terminal module")
            .start()
            .await
            .expect("runtime");
        let handle = tokio::runtime::Handle::current();
        let bridge = crate::runtime_tests::bridge(handle.clone(), &runtime);
        let (host, server) = crate::runtime_tests::start_ptyd(dir.path(), bridge).await;
        (host, server, runtime)
    }

    fn wait_until(mut predicate: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if predicate() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            predicate(),
            "condition did not become true within 10 seconds"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ws_012_switch_preserves_each_workspace_terminal() {
        let dir_a = tempfile::tempdir().expect("workspace A");
        let dir_b = tempfile::tempdir().expect("workspace B");
        let daemon_dir = tempfile::tempdir().expect("daemon directory");
        let (host, server, runtime) = host(&daemon_dir).await;
        let workspaces = WorkspaceTerminals::new(Arc::clone(&host));
        let a = workspaces.open("A", dir_a.path());
        wait_until(|| a.error().is_some() || a.cwd() == dir_a.path());
        assert!(a.is_alive());
        #[cfg(unix)]
        let marker = "echo a-marker\n";
        #[cfg(windows)]
        let marker = "echo a-marker\r";
        a.write_input(marker.as_bytes().to_vec())
            .expect("queue input");
        wait_until(|| {
            a.scrollback()
                .iter()
                .chain(a.visible_lines().iter())
                .any(|line| line.contains("a-marker"))
        });
        let b = workspaces.open("B", dir_b.path());
        wait_until(|| b.error().is_some() || b.cwd() == dir_b.path());
        assert_ne!(a.handle(), b.handle());
        assert_eq!(b.cwd(), dir_b.path());
        assert!(b.is_alive());
        let a_again = workspaces
            .sessions("A")
            .into_iter()
            .next()
            .expect("A terminal retained");
        assert_eq!(a_again.handle(), a.handle());
        assert!(a_again.is_alive());
        assert!(
            a_again
                .scrollback()
                .iter()
                .chain(a_again.visible_lines().iter())
                .any(|line| line.contains("a-marker"))
        );
        drop((a, b, a_again, workspaces, host));
        server.abort();
        runtime.shutdown().await.expect("runtime shutdown");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ui_008_ptyd_surface_writes_reach_pty() {
        let dir = tempfile::tempdir().expect("workspace");
        let daemon_dir = tempfile::tempdir().expect("daemon directory");
        let (host, server, runtime) = host(&daemon_dir).await;
        let session = host.open(dir.path(), 80, 24);
        let mut surface = PtydSurface::new(session.clone());
        wait_until(|| session.is_alive() && session.cwd() == dir.path());
        #[cfg(unix)]
        surface.write_input(b"echo hi\n");
        #[cfg(windows)]
        surface.write_input(b"echo hi\r");
        wait_until(|| {
            surface
                .visible_lines()
                .iter()
                .any(|line| line.contains("hi"))
        });
        drop((surface, session, host));
        server.abort();
        runtime.shutdown().await.expect("runtime shutdown");
    }
}
