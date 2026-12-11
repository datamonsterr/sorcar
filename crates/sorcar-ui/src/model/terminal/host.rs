//! Dedicated Tokio runtime and `sorcar-ptyd` client.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use sorcar_terminal::client::{ClientError, PtydClient, TerminalEvent};
use sorcar_terminal::protocol::{Endpoint, Event, SpawnRequest, TerminalState};
use tokio::runtime::{Builder, Handle};

use super::session::{SessionState, TerminalSession};

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

/// Errors while connecting to or using the PTY daemon.
#[derive(Debug)]
pub enum HostError {
    /// Daemon connection failed.
    Client(ClientError),
    /// The host runtime thread could not be started.
    Runtime(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Client(error) => write!(formatter, "{error}"),
            Self::Runtime(error) => write!(formatter, "terminal runtime: {error}"),
        }
    }
}
impl std::error::Error for HostError {}

impl From<ClientError> for HostError {
    fn from(error: ClientError) -> Self {
        Self::Client(error)
    }
}

/// PTY connection and async runtime owned by `sorcar-ui` on a dedicated thread.
pub struct TerminalHost {
    handle: Handle,
    client: Arc<PtydClient>,
    sessions: Arc<Mutex<std::collections::HashMap<String, std::sync::Weak<SessionState>>>>,
    runtime_thread: Mutex<Option<JoinHandle<()>>>,
    stop: Mutex<Option<mpsc::Sender<()>>>,
}

impl TerminalHost {
    /// Connect to an already running daemon at `endpoint`.
    pub fn new(endpoint: Endpoint) -> Result<Arc<Self>, HostError> {
        Self::start(endpoint, None)
    }

    /// Connect to a daemon at `endpoint`, starting `daemon_exe` when no daemon answers.
    pub fn connect_or_spawn(
        endpoint: Endpoint,
        daemon_exe: impl AsRef<Path>,
    ) -> Result<Arc<Self>, HostError> {
        Self::start(endpoint, Some(daemon_exe.as_ref().to_path_buf()))
    }

    fn start(
        endpoint: Endpoint,
        daemon_exe: Option<std::path::PathBuf>,
    ) -> Result<Arc<Self>, HostError> {
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let thread = thread::Builder::new()
            .name("sorcar-terminal-host".into())
            .spawn(move || {
                let runtime = match Builder::new_multi_thread()
                    .enable_all()
                    .thread_name("sorcar-terminal-io")
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error.to_string()));
                        return;
                    }
                };
                let connected = runtime.block_on(async {
                    match daemon_exe {
                        Some(exe) => {
                            PtydClient::connect_or_spawn(&endpoint, &exe, Duration::from_secs(5))
                                .await
                        }
                        None => PtydClient::connect(&endpoint).await,
                    }
                });
                let mut client = match connected {
                    Ok(client) => client,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error.to_string()));
                        return;
                    }
                };
                let events = client.take_events();
                let client = Arc::new(client);
                let handle = runtime.handle().clone();
                let sessions = Arc::new(Mutex::new(std::collections::HashMap::new()));
                if let Some(events) = events {
                    runtime.spawn(dispatch_events(events, Arc::clone(&sessions)));
                }
                let _ = ready_tx.send(Ok((handle, Arc::clone(&client), Arc::clone(&sessions))));
                let _ = stop_rx.recv();
                drop(client);
                runtime.shutdown_timeout(Duration::from_secs(1));
            })
            .map_err(|error| HostError::Runtime(error.to_string()))?;

        let (handle, client, sessions) = ready_rx
            .recv()
            .map_err(|error| HostError::Runtime(error.to_string()))?
            .map_err(HostError::Runtime)?;
        Ok(Arc::new(Self {
            handle,
            client,
            sessions,
            runtime_thread: Mutex::new(Some(thread)),
            stop: Mutex::new(Some(stop_tx)),
        }))
    }

    /// Begin a terminal in `cwd` at the requested grid size without blocking the caller.
    pub fn open(self: &Arc<Self>, cwd: impl AsRef<Path>, cols: u16, rows: u16) -> TerminalSession {
        let n = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        let handle = format!("ui-{}-{n}", std::process::id());
        let state = Arc::new(SessionState::new(handle.clone(), cols, rows));
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.insert(handle.clone(), Arc::downgrade(&state));
        }
        let session = TerminalSession::new(Arc::clone(self), Arc::clone(&state));
        let client = Arc::clone(&self.client);
        let cwd = cwd.as_ref().to_path_buf();
        self.handle.spawn(async move {
            let request = SpawnRequest {
                handle: handle.clone(),
                program: None,
                args: None,
                cwd,
                env: Default::default(),
                cols,
                rows,
                startup_command: None,
            };
            match client.spawn(request).await {
                Ok(info) => {
                    state.update_info(info);
                    match client.attach(&handle, None).await {
                        Ok(attached) => {
                            state.feed(&attached.scrollback);
                            if attached.info.state != TerminalState::Running {
                                state.set_alive(false);
                            }
                        }
                        Err(error) => state.set_error(error.to_string()),
                    }
                }
                Err(error) => state.set_error(error.to_string()),
            }
        });
        session
    }

    /// Returns a Tokio handle for scheduling related asynchronous UI integration.
    pub fn runtime_handle(&self) -> &Handle {
        &self.handle
    }

    pub(super) fn client(&self) -> Arc<PtydClient> {
        Arc::clone(&self.client)
    }
}

impl Drop for TerminalHost {
    fn drop(&mut self) {
        if let Ok(mut stop) = self.stop.lock()
            && let Some(stop) = stop.take()
        {
            let _ = stop.send(());
        }
        if let Ok(mut thread) = self.runtime_thread.lock()
            && let Some(thread) = thread.take()
        {
            // The runtime shuts down promptly; PTYs remain owned by ptyd.
            let _ = thread.join();
        }
    }
}

async fn dispatch_events(
    mut events: tokio::sync::mpsc::UnboundedReceiver<TerminalEvent>,
    sessions: Arc<Mutex<std::collections::HashMap<String, std::sync::Weak<SessionState>>>>,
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
