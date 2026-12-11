//! The daemon's terminals: one PTY session, output log and emulator per handle.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread;
use std::time::Duration;

use tokio::sync::broadcast;

use crate::emulator::Emulator;
use crate::output::{OutputLog, ReadResult};
use crate::protocol::{ErrorBody, ErrorCode, Event, SpawnRequest, TerminalInfo, TerminalState};
use crate::session::{ExitInfo, PtySession, SpawnSpec};

/// Scrollback lines kept by each terminal's emulator.
const SCROLLBACK_LINES: usize = 10_000;
/// Events buffered per terminal for slow subscribers before they lag (they can resync by Read).
const EVENT_CAPACITY: usize = 4096;

/// Builds a [`SpawnSpec`] from a spawn request. Injected so tests and the launch layer can
/// decide shells, environment and shell integration.
pub type SpecBuilder = dyn Fn(&SpawnRequest) -> Result<SpawnSpec, String> + Send + Sync;

/// State shared between the PTY reader thread and request handlers.
pub(crate) struct Shared {
    pub(crate) log: OutputLog,
    pub(crate) emulator: Emulator,
    pub(crate) info: TerminalInfo,
}

/// One live terminal.
pub(crate) struct Terminal {
    pub(crate) session: Arc<PtySession>,
    pub(crate) shared: Arc<Mutex<Shared>>,
    pub(crate) events: broadcast::Sender<Event>,
}

impl Terminal {
    pub(crate) fn lock(&self) -> Result<MutexGuard<'_, Shared>, ErrorBody> {
        self.shared
            .lock()
            .map_err(|_| internal("terminal state lock poisoned"))
    }

    /// Current info, with the live foreground process filled in.
    pub(crate) fn info(&self) -> Result<TerminalInfo, ErrorBody> {
        let mut info = self.lock()?.info.clone();
        if info.state == TerminalState::Running {
            info.foreground_pid = self.session.foreground_pid();
        }
        Ok(info)
    }
}

/// All terminals of the daemon plus tombstones of closed handles.
#[derive(Default)]
pub(crate) struct Registry {
    terminals: HashMap<String, Arc<Terminal>>,
    closed: HashSet<String>,
}

impl Registry {
    pub(crate) fn get(&self, handle: &str) -> Result<Arc<Terminal>, ErrorBody> {
        if let Some(terminal) = self.terminals.get(handle) {
            return Ok(Arc::clone(terminal));
        }
        if self.closed.contains(handle) {
            return Err(error(
                ErrorCode::Closed,
                format!("terminal {handle} is closed"),
            ));
        }
        Err(error(ErrorCode::NotFound, format!("no terminal {handle}")))
    }

    pub(crate) fn all(&self) -> Vec<Arc<Terminal>> {
        let mut list: Vec<_> = self.terminals.values().cloned().collect();
        list.sort_by_key(|t| t.session.pid());
        list
    }

    pub(crate) fn live_count(&self) -> usize {
        self.terminals
            .values()
            .filter(|t| {
                t.lock()
                    .map(|s| s.info.state == TerminalState::Running)
                    .unwrap_or(false)
            })
            .count()
    }

    /// Removes a terminal and remembers its handle so a later spawn for it is refused.
    pub(crate) fn close(&mut self, handle: &str) -> Result<Arc<Terminal>, ErrorBody> {
        let terminal = self.get(handle)?;
        self.terminals.remove(handle);
        self.closed.insert(handle.to_owned());
        Ok(terminal)
    }

    /// Removes every terminal (for shutdown).
    pub(crate) fn drain(&mut self) -> Vec<Arc<Terminal>> {
        let list: Vec<_> = self.terminals.drain().map(|(_, t)| t).collect();
        self.closed.extend(
            list.iter()
                .filter_map(|t| t.lock().ok().map(|s| s.info.handle.clone())),
        );
        list
    }

    /// Spawns a PTY for `request`. Refuses a handle that is live or was closed.
    pub(crate) fn spawn(
        &mut self,
        request: &SpawnRequest,
        builder: &SpecBuilder,
    ) -> Result<TerminalInfo, ErrorBody> {
        let handle = request.handle.clone();
        if self.terminals.contains_key(&handle) {
            return Err(error(
                ErrorCode::AlreadyExists,
                format!("terminal {handle} exists"),
            ));
        }
        if self.closed.contains(&handle) {
            return Err(error(
                ErrorCode::Closed,
                format!("terminal {handle} was closed; spawn refused"),
            ));
        }
        let spec = builder(request).map_err(|m| error(ErrorCode::SpawnFailed, m))?;
        let terminal = start(handle.clone(), spec)?;
        let info = terminal.info()?;
        self.terminals.insert(handle, Arc::new(terminal));
        Ok(info)
    }
}

fn start(handle: String, spec: SpawnSpec) -> Result<Terminal, ErrorBody> {
    let info = TerminalInfo {
        handle: handle.clone(),
        pid: None,
        foreground_pid: None,
        cwd: spec.cwd.clone(),
        cols: spec.cols,
        rows: spec.rows,
        state: TerminalState::Running,
        title: None,
    };
    let shared = Arc::new(Mutex::new(Shared {
        log: OutputLog::new(),
        emulator: Emulator::new(spec.cols.into(), spec.rows.into(), SCROLLBACK_LINES),
        info,
    }));
    let (events, _) = broadcast::channel(EVENT_CAPACITY);
    let (reply_tx, reply_rx) = mpsc::channel::<Vec<u8>>();

    let on_output = {
        let shared = Arc::clone(&shared);
        let events = events.clone();
        move |bytes: &[u8]| {
            let Ok(mut state) = shared.lock() else { return };
            let cursor = state.log.read(None).next_cursor;
            state.log.append(bytes);
            state.emulator.feed(bytes);
            for reply in state.emulator.take_replies() {
                let _ = reply_tx.send(reply);
            }
            // Broadcast under the lock so an attach (snapshot + subscribe) never misses or
            // duplicates a chunk.
            let _ = events.send(Event::Output {
                cursor,
                data: bytes.to_vec(),
            });
            let title = state.emulator.title().map(str::to_owned);
            if title.is_some() && title != state.info.title {
                state.info.title.clone_from(&title);
                if let Some(title) = title {
                    let _ = events.send(Event::Title { title });
                }
            }
            if let Some(cwd) = state.emulator.cwd().map(PathBuf::from)
                && cwd != state.info.cwd
            {
                state.info.cwd = cwd.clone();
                let _ = events.send(Event::Cwd { cwd });
            }
        }
    };
    let on_exit = {
        let shared = Arc::clone(&shared);
        let events = events.clone();
        move |exit: ExitInfo| {
            if let Ok(mut state) = shared.lock() {
                state.info.state = TerminalState::Exited { code: exit.code };
                state.info.foreground_pid = None;
                let _ = events.send(Event::Exit { code: exit.code });
            }
        }
    };
    let session = PtySession::spawn(spec, on_output, on_exit)
        .map_err(|e| error(ErrorCode::SpawnFailed, e.to_string()))?;
    let session = Arc::new(session);
    if let Ok(mut state) = shared.lock() {
        state.info.pid = session.pid();
    }
    // Emulator answers to terminal queries (DSR, DA, colours) go back to the program, like a
    // real terminal; they are never rendered into the grid.
    let writer = Arc::clone(&session);
    thread::Builder::new()
        .name("sorcar-ptyd-replies".into())
        .spawn(move || {
            for reply in reply_rx {
                if writer.write(&reply).is_err() {
                    break;
                }
            }
        })
        .map_err(|e| internal(&e.to_string()))?;
    Ok(Terminal {
        session,
        shared,
        events,
    })
}

/// Reads the log and subscribes to live events atomically.
pub(crate) fn attach(
    terminal: &Terminal,
    cursor: Option<u64>,
) -> Result<(TerminalInfo, ReadResult, broadcast::Receiver<Event>), ErrorBody> {
    let state = terminal.lock()?;
    let read = state.log.read(cursor);
    let receiver = terminal.events.subscribe();
    drop(state);
    Ok((terminal.info()?, read, receiver))
}

/// Closes a session off the async runtime.
pub(crate) async fn close_session(terminal: Arc<Terminal>, grace: Duration) {
    let session = Arc::clone(&terminal.session);
    let _ = tokio::task::spawn_blocking(move || session.close(grace)).await;
}

/// The environment the daemon inherited, as a map.
pub(crate) fn parent_env() -> BTreeMap<String, String> {
    std::env::vars().collect()
}

pub(crate) fn error(code: ErrorCode, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code,
        message: message.into(),
    }
}

pub(crate) fn internal(message: &str) -> ErrorBody {
    error(ErrorCode::Internal, message)
}
