//! Terminal host driven by the application Tokio executor.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use sorcar_terminal::client::{ClientError, PtydClient, TerminalEvent};
use sorcar_terminal::protocol::{Endpoint, Event, TerminalState};
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::model::bridge::{BridgeError, SharedBridge};

use super::session::{SessionState, TerminalSession};

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

/// Errors while connecting to the PTY daemon.
pub type HostError = ClientError;

type Sessions = Arc<Mutex<std::collections::HashMap<String, std::sync::Weak<SessionState>>>>;

#[derive(Debug, thiserror::Error)]
enum TerminalCommandError {
    #[error(transparent)]
    Runtime(#[from] BridgeError),
    #[error(transparent)]
    Daemon(#[from] ClientError),
}

pub(super) enum TerminalInput {
    Write(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

/// PTY data connection and terminal commands backed by the embedded runtime.
pub struct TerminalHost {
    handle: Handle,
    client: Arc<PtydClient>,
    bridge: SharedBridge,
    sessions: Sessions,
    events: Option<JoinHandle<()>>,
}

impl TerminalHost {
    /// Connect to an already running daemon at `endpoint`.
    pub async fn new(
        endpoint: Endpoint,
        handle: Handle,
        bridge: SharedBridge,
    ) -> Result<Arc<Self>, HostError> {
        let client = PtydClient::connect(&endpoint).await?;
        Ok(Self::from_client(client, handle, bridge))
    }

    /// Connect to a daemon at `endpoint`, starting `daemon_exe` when no daemon answers.
    pub async fn connect_or_spawn(
        endpoint: Endpoint,
        daemon_exe: impl AsRef<Path>,
        handle: Handle,
        bridge: SharedBridge,
    ) -> Result<Arc<Self>, HostError> {
        let client =
            PtydClient::connect_or_spawn(&endpoint, daemon_exe.as_ref(), Duration::from_secs(5))
                .await?;
        Ok(Self::from_client(client, handle, bridge))
    }

    fn from_client(mut client: PtydClient, handle: Handle, bridge: SharedBridge) -> Arc<Self> {
        let sessions = Sessions::default();
        let events = client
            .take_events()
            .map(|events| handle.spawn(dispatch_events(events, Arc::clone(&sessions))));
        Arc::new(Self {
            handle,
            client: Arc::new(client),
            bridge,
            sessions,
            events,
        })
    }

    /// Begin a terminal in `cwd` at the requested grid size without blocking the caller.
    pub fn open(self: &Arc<Self>, cwd: impl AsRef<Path>, cols: u16, rows: u16) -> TerminalSession {
        let n = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        let handle = format!("ui-{}-{n}", std::process::id());
        let state = Arc::new(SessionState::new(handle.clone(), cols, rows));
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.insert(handle.clone(), Arc::downgrade(&state));
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let session = TerminalSession::new(Arc::clone(self), Arc::clone(&state), tx);
        let host = Arc::clone(self);
        let directory = cwd.as_ref().to_path_buf();
        self.handle.spawn(async move {
            let result = host.run_session(&state, directory, cols, rows, rx).await;
            if let Err(error) = result {
                state.set_error(error.to_string());
            }
        });
        session
    }

    async fn run_session(
        &self,
        state: &SessionState,
        directory: std::path::PathBuf,
        cols: u16,
        rows: u16,
        mut input: mpsc::UnboundedReceiver<TerminalInput>,
    ) -> Result<(), TerminalCommandError> {
        let handle = &state.handle;
        self.bridge
            .call_async(
                "terminal.create",
                json!({ "handle": handle, "directory": directory, "cols": cols, "rows": rows }),
            )
            .await?;
        let attached = self.client.attach(handle, None).await?;
        let running = attached.info.state == TerminalState::Running;
        state.update_info(attached.info);
        state.feed(&attached.scrollback);
        if !running {
            return Ok(());
        }
        while let Some(input) = input.recv().await {
            let (method, params) = match input {
                TerminalInput::Write(bytes) => (
                    "terminal.send",
                    json!({ "terminal": handle, "bytes": bytes }),
                ),
                TerminalInput::Resize { cols, rows } => (
                    "terminal.resize",
                    json!({ "terminal": handle, "cols": cols, "rows": rows }),
                ),
            };
            self.bridge.call_async(method, params).await?;
        }
        Ok(())
    }

    /// Returns a Tokio handle for scheduling related asynchronous UI integration.
    pub fn runtime_handle(&self) -> &Handle {
        &self.handle
    }
}

impl Drop for TerminalHost {
    fn drop(&mut self) {
        if let Some(events) = &self.events {
            events.abort();
        }
    }
}

async fn dispatch_events(
    mut events: tokio::sync::mpsc::UnboundedReceiver<TerminalEvent>,
    sessions: Sessions,
) {
    while let Some(TerminalEvent { handle, event }) = events.recv().await {
        let state = sessions.lock().ok().and_then(|mut map| {
            map.retain(|_, state| state.strong_count() > 0);
            map.get(&handle).and_then(std::sync::Weak::upgrade)
        });
        if let Some(state) = state {
            match event {
                Event::Output { data, .. } => state.feed(&data),
                Event::Exit { .. } => state.set_alive(false),
                Event::Title { title } => state.set_title(title),
                Event::Cwd { cwd } => state.set_cwd(cwd),
            }
        }
    }
}
