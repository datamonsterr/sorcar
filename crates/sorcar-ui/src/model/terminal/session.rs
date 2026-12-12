//! Shared terminal state updated from daemon events.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use sorcar_terminal::client::PtydClient;
use sorcar_terminal::emulator::{Emulator, GridSnapshot};
use sorcar_terminal::protocol::{TerminalInfo, TerminalState};

use super::TerminalHost;

/// Error returned when an operation cannot be scheduled on the host runtime.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalSessionError(String);
impl std::fmt::Display for TerminalSessionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}
impl std::error::Error for TerminalSessionError {}

/// Emulator and metadata shared by session clones and the event dispatcher.
pub(super) struct SessionState {
    pub(super) handle: String,
    inner: Mutex<SessionInner>,
    changed: AtomicU64,
}
struct SessionInner {
    emulator: Emulator,
    alive: bool,
    title: Option<String>,
    cwd: PathBuf,
    cols: u16,
    rows: u16,
    error: Option<String>,
}

impl SessionState {
    pub(super) fn new(handle: String, cols: u16, rows: u16) -> Self {
        Self {
            handle,
            inner: Mutex::new(SessionInner {
                emulator: Emulator::new(cols.into(), rows.into(), 10_000),
                alive: true,
                title: None,
                cwd: PathBuf::new(),
                cols,
                rows,
                error: None,
            }),
            changed: AtomicU64::new(0),
        }
    }
    fn changed(&self) {
        self.changed.fetch_add(1, Ordering::Release);
    }
    pub(super) fn feed(&self, bytes: &[u8]) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.emulator.feed(bytes);
        }
        self.changed();
    }
    pub(super) fn set_alive(&self, alive: bool) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.alive = alive;
        }
        self.changed();
    }
    pub(super) fn update_info(&self, info: TerminalInfo) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.alive = info.state == TerminalState::Running;
            inner.title = info.title;
            inner.cwd = info.cwd;
            inner.cols = info.cols;
            inner.rows = info.rows;
        }
        self.changed();
    }
    pub(super) fn set_title(&self, title: String) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.title = Some(title);
        }
        self.changed();
    }
    pub(super) fn set_cwd(&self, cwd: PathBuf) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.cwd = cwd;
        }
        self.changed();
    }
    pub(super) fn set_error(&self, error: String) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.error = Some(error);
            inner.alive = false;
        }
        self.changed();
    }
}

/// Cloneable handle for a daemon-owned terminal and its local emulator state.
#[derive(Clone)]
pub struct TerminalSession {
    host: Arc<TerminalHost>,
    state: Arc<SessionState>,
}
impl TerminalSession {
    pub(super) fn new(host: Arc<TerminalHost>, state: Arc<SessionState>) -> Self {
        Self { host, state }
    }

    /// Stable daemon handle identifier.
    pub fn handle(&self) -> &str {
        &self.state.handle
    }
    /// Current change counter; the shell should poll it and notify the pane when it changes.
    pub fn change_version(&self) -> u64 {
        self.state.changed.load(Ordering::Acquire)
    }
    /// Whether the daemon reports the child process as running.
    pub fn is_alive(&self) -> bool {
        self.state
            .inner
            .lock()
            .map(|inner| inner.alive)
            .unwrap_or(false)
    }
    /// Emulator title, falling back to the daemon's last known title and then "Terminal".
    pub fn title(&self) -> String {
        self.state
            .inner
            .lock()
            .ok()
            .and_then(|inner| {
                inner
                    .emulator
                    .title()
                    .map(str::to_owned)
                    .or_else(|| inner.title.clone())
            })
            .unwrap_or_else(|| "Terminal".into())
    }
    /// Current visible screen lines.
    pub fn visible_lines(&self) -> Vec<String> {
        self.state
            .inner
            .lock()
            .map(|inner| inner.emulator.visible_text())
            .unwrap_or_default()
    }
    /// Styled snapshot of the visible screen (scrollback text is omitted to keep repaints cheap).
    pub fn grid(&self) -> Option<GridSnapshot> {
        let inner = self.state.inner.lock().ok()?;
        let mut snapshot = inner.emulator.snapshot();
        snapshot.scrollback = Vec::new();
        Some(snapshot)
    }
    /// Retained emulator scrollback lines, oldest first.
    pub fn scrollback(&self) -> Vec<String> {
        self.state
            .inner
            .lock()
            .map(|inner| inner.emulator.scrollback_text())
            .unwrap_or_default()
    }
    /// Current working directory reported by spawn metadata or OSC 7.
    pub fn cwd(&self) -> PathBuf {
        self.state
            .inner
            .lock()
            .map(|inner| inner.cwd.clone())
            .unwrap_or_default()
    }
    /// Latest asynchronous daemon or transport error, if any.
    pub fn error(&self) -> Option<String> {
        self.state
            .inner
            .lock()
            .ok()
            .and_then(|inner| inner.error.clone())
    }

    /// Queue raw bytes for the PTY. The operation never blocks the UI caller.
    pub fn write_input(&self, bytes: impl Into<Vec<u8>>) -> Result<(), TerminalSessionError> {
        let bytes = bytes.into();
        let handle = self.handle().to_owned();
        let client = self.client();
        let state = Arc::clone(&self.state);
        self.host.runtime_handle().spawn(async move {
            if let Err(error) = client.write(&handle, &bytes).await {
                state.set_error(error.to_string());
            }
        });
        Ok(())
    }

    /// Queue a PTY resize.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), TerminalSessionError> {
        if let Ok(mut inner) = self.state.inner.lock() {
            inner.cols = cols;
            inner.rows = rows;
            inner.emulator.resize(cols.into(), rows.into());
        }
        self.state.changed();
        let handle = self.handle().to_owned();
        let client = self.client();
        let state = Arc::clone(&self.state);
        self.host.runtime_handle().spawn(async move {
            if let Err(error) = client.resize(&handle, cols, rows).await {
                state.set_error(error.to_string());
            }
        });
        Ok(())
    }

    fn client(&self) -> Arc<PtydClient> {
        self.host.client()
    }
}
