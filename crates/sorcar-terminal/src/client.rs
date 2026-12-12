//! Typed async client of `sorcar-ptyd`, for the UI and the runtime.
//!
//! ```text
//! let mut client = PtydClient::connect_or_spawn(&endpoint, &ptyd_exe, timeout).await?;
//! let mut events = client.take_events();           // live output of attached terminals
//! client.spawn(request).await?;                     // a new PTY, owned by the daemon
//! let attached = client.attach("t1", None).await?;  // scrollback + subscription
//! client.send("t1", Some("ls"), true).await?;
//! ```
//! Dropping the client (or the whole UI) leaves terminals running; reconnect and attach again.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot};

use crate::emulator::GridSnapshot;
use crate::protocol::{
    ClientMessage, ConnReader, ConnWriter, Endpoint, ErrorBody, Event, PROTOCOL_VERSION, Request,
    Response, ServerMessage, SpawnRequest, TerminalInfo, connect, read_frame, write_frame,
};

/// A client-side failure.
#[derive(Debug)]
pub enum ClientError {
    /// Transport failure.
    Io(io::Error),
    /// The daemon refused the request.
    Daemon(ErrorBody),
    /// The connection closed before a response arrived.
    Disconnected,
    /// The daemon answered with an unexpected response.
    Protocol(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "ptyd transport: {e}"),
            Self::Daemon(e) => write!(f, "ptyd: {:?}: {}", e.code, e.message),
            Self::Disconnected => f.write_str("ptyd connection closed"),
            Self::Protocol(m) => write!(f, "ptyd protocol: {m}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Result alias for client calls.
pub type ClientResult<T> = Result<T, ClientError>;

/// A live event of an attached terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalEvent {
    /// The terminal it belongs to.
    pub handle: String,
    /// What happened.
    pub event: Event,
}

/// The answer to [`PtydClient::attach`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attached {
    /// The terminal's current info.
    pub info: TerminalInfo,
    /// Retained output from the requested cursor (all retained output when none).
    pub scrollback: Vec<u8>,
    /// Cursor just past `scrollback`; live events start here.
    pub next_cursor: u64,
    /// Whether output before the retained tail was dropped.
    pub truncated: bool,
}

/// Output read by cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadOutput {
    /// Bytes after the requested cursor.
    pub data: Vec<u8>,
    /// Cursor to pass to the next read.
    pub next_cursor: u64,
    /// Whether some requested bytes were no longer retained.
    pub truncated: bool,
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Response, ErrorBody>>>>>;

/// A connection to `sorcar-ptyd`.
pub struct PtydClient {
    writer: tokio::sync::Mutex<ConnWriter>,
    pending: Pending,
    next_id: AtomicU64,
    events: Option<mpsc::UnboundedReceiver<TerminalEvent>>,
    daemon_pid: u32,
}

impl PtydClient {
    /// Connects to a running daemon and checks the protocol version.
    pub async fn connect(endpoint: &Endpoint) -> ClientResult<Self> {
        let (reader, writer) = connect(endpoint).await?.into_split();
        let pending: Pending = Arc::default();
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        tokio::spawn(read_loop(reader, Arc::clone(&pending), events_tx));
        let mut client = Self {
            writer: tokio::sync::Mutex::new(writer),
            pending,
            next_id: AtomicU64::new(1),
            events: Some(events_rx),
            daemon_pid: 0,
        };
        let request = Request::Hello {
            protocol: PROTOCOL_VERSION,
        };
        match client.call(request).await? {
            Response::Hello { daemon_pid, .. } => client.daemon_pid = daemon_pid,
            other => return Err(unexpected(&other)),
        }
        Ok(client)
    }

    /// Connects, starting a detached `sorcar-ptyd` from `daemon_exe` first if none answers.
    pub async fn connect_or_spawn(
        endpoint: &Endpoint,
        daemon_exe: &Path,
        timeout: Duration,
    ) -> ClientResult<Self> {
        if let Ok(client) = Self::connect(endpoint).await {
            return Ok(client);
        }
        spawn_daemon(daemon_exe, endpoint)?;
        let deadline = Instant::now() + timeout;
        loop {
            match Self::connect(endpoint).await {
                Ok(client) => return Ok(client),
                Err(e) if Instant::now() >= deadline => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(25)).await,
            }
        }
    }

    /// The daemon's process id.
    pub fn daemon_pid(&self) -> u32 {
        self.daemon_pid
    }

    /// Takes the stream of live events of attached terminals (once).
    pub fn take_events(&mut self) -> Option<mpsc::UnboundedReceiver<TerminalEvent>> {
        self.events.take()
    }

    /// Spawns a terminal in the daemon.
    pub async fn spawn(&self, request: SpawnRequest) -> ClientResult<TerminalInfo> {
        match self.call(Request::Spawn(request)).await? {
            Response::Spawned { info } => Ok(info),
            other => Err(unexpected(&other)),
        }
    }

    /// Attaches: returns output since `cursor` and streams live events to [`Self::take_events`].
    pub async fn attach(&self, handle: &str, cursor: Option<u64>) -> ClientResult<Attached> {
        let request = Request::Attach {
            handle: handle.to_owned(),
            cursor,
        };
        match self.call(request).await? {
            Response::Attached {
                info,
                scrollback,
                next_cursor,
                truncated,
            } => Ok(Attached {
                info,
                scrollback,
                next_cursor,
                truncated,
            }),
            other => Err(unexpected(&other)),
        }
    }

    /// Stops live events of `handle` on this connection; the terminal keeps running.
    pub async fn detach(&self, handle: &str) -> ClientResult<()> {
        self.ok(Request::Detach {
            handle: handle.to_owned(),
        })
        .await
    }

    /// Writes raw bytes to the terminal's input.
    pub async fn write(&self, handle: &str, data: &[u8]) -> ClientResult<usize> {
        self.written(Request::Write {
            handle: handle.to_owned(),
            data: data.to_vec(),
        })
        .await
    }

    /// Sends text and/or Enter (`text\r`), returning the bytes written.
    pub async fn send(&self, handle: &str, text: Option<&str>, enter: bool) -> ClientResult<usize> {
        self.written(Request::Send {
            handle: handle.to_owned(),
            text: text.map(str::to_owned),
            enter,
        })
        .await
    }

    /// Resizes the PTY and its emulator.
    pub async fn resize(&self, handle: &str, cols: u16, rows: u16) -> ClientResult<()> {
        self.ok(Request::Resize {
            handle: handle.to_owned(),
            cols,
            rows,
        })
        .await
    }

    /// Reads retained output after `cursor`.
    pub async fn read(&self, handle: &str, cursor: Option<u64>) -> ClientResult<ReadOutput> {
        let request = Request::Read {
            handle: handle.to_owned(),
            cursor,
        };
        match self.call(request).await? {
            Response::Read {
                data,
                next_cursor,
                truncated,
            } => Ok(ReadOutput {
                data,
                next_cursor,
                truncated,
            }),
            other => Err(unexpected(&other)),
        }
    }

    /// Closes a terminal and kills its process tree; its handle can never be spawned again.
    pub async fn close(&self, handle: &str, grace: Duration) -> ClientResult<()> {
        let grace_ms = u64::try_from(grace.as_millis()).unwrap_or(u64::MAX);
        self.ok(Request::Close {
            handle: handle.to_owned(),
            grace_ms,
        })
        .await
    }

    /// Every terminal the daemon owns.
    pub async fn list(&self) -> ClientResult<Vec<TerminalInfo>> {
        match self.call(Request::List).await? {
            Response::List { terminals } => Ok(terminals),
            other => Err(unexpected(&other)),
        }
    }

    /// The terminal's emulator grid.
    pub async fn snapshot(&self, handle: &str) -> ClientResult<GridSnapshot> {
        let request = Request::Snapshot {
            handle: handle.to_owned(),
        };
        match self.call(request).await? {
            Response::Snapshot { snapshot } => {
                serde_json::from_value(snapshot).map_err(|e| ClientError::Protocol(e.to_string()))
            }
            other => Err(unexpected(&other)),
        }
    }

    /// Stops the daemon. `kill_all` ("quit completely") also kills every terminal; without it
    /// the daemon refuses while terminals run.
    pub async fn shutdown(&self, kill_all: bool) -> ClientResult<()> {
        self.ok(Request::Shutdown { kill_all }).await
    }

    async fn ok(&self, request: Request) -> ClientResult<()> {
        match self.call(request).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    async fn written(&self, request: Request) -> ClientResult<usize> {
        match self.call(request).await? {
            Response::Written { bytes_written } => Ok(bytes_written),
            other => Err(unexpected(&other)),
        }
    }

    async fn call(&self, request: Request) -> ClientResult<Response> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .map_err(|_| ClientError::Disconnected)?
            .insert(id, tx);
        let message = ClientMessage::Request { id, request };
        write_frame(&mut *self.writer.lock().await, &message).await?;
        match rx.await {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(body)) => Err(ClientError::Daemon(body)),
            Err(_) => Err(ClientError::Disconnected),
        }
    }
}

async fn read_loop(
    mut reader: ConnReader,
    pending: Pending,
    events: mpsc::UnboundedSender<TerminalEvent>,
) {
    while let Ok(Some(message)) = read_frame::<ServerMessage>(&mut reader).await {
        match message {
            ServerMessage::Response { id, result } => {
                let waiter = pending.lock().ok().and_then(|mut p| p.remove(&id));
                if let Some(waiter) = waiter {
                    let _ = waiter.send(result);
                }
            }
            ServerMessage::Event { handle, event } => {
                let _ = events.send(TerminalEvent { handle, event });
            }
        }
    }
    // Dropping the waiters makes every in-flight call fail with Disconnected.
    if let Ok(mut pending) = pending.lock() {
        pending.clear();
    }
}

fn unexpected(response: &Response) -> ClientError {
    ClientError::Protocol(format!("unexpected response {response:?}"))
}

/// Starts `sorcar-ptyd` detached from the caller: its own process group (unix) or a detached
/// process group (Windows), no inherited stdio, so closing the UI does not end it.
pub fn spawn_daemon(daemon_exe: &Path, endpoint: &Endpoint) -> io::Result<()> {
    let mut command = Command::new(daemon_exe);
    command
        .arg("--endpoint")
        .arg(endpoint.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    let mut child = command.spawn()?;
    // Reap the daemon if it exits while this process lives, so it never lingers as a zombie.
    std::thread::Builder::new()
        .name("sorcar-ptyd-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok(())
}
