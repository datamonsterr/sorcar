//! In-process PTY sessions. The daemon can wrap this API without coupling it to Tokio.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, ExitStatus, MasterPty, PtySize, native_pty_system};

mod barrier;

pub use barrier::{ReadyDecision, SHELL_READY_MARKER_PREFIX, ShellReadyBarrier};

type OutputCallback = Arc<Mutex<Box<dyn Fn(&[u8]) + Send>>>;

/// Complete configuration used to start a PTY child.
#[derive(Clone, Debug)]
pub struct SpawnSpec {
    /// Executable to run.
    pub program: String,
    /// Arguments passed to the executable.
    pub args: Vec<String>,
    /// Initial working directory.
    pub cwd: PathBuf,
    /// Complete child environment, replacing inherited variables.
    pub env: BTreeMap<String, String>,
    /// Initial terminal width in columns.
    pub cols: u16,
    /// Initial terminal height in rows.
    pub rows: u16,
    /// Command sent once the shell-ready marker arrives or the timeout expires.
    pub startup_command: Option<String>,
    /// Maximum time to wait for the shell-ready marker.
    pub ready_timeout: Duration,
}

/// Final process status, reported exactly once after output is drained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitInfo {
    /// Numeric process exit code, when reported by the PTY backend.
    pub code: Option<i32>,
    /// Human-readable terminating signal, when applicable.
    pub signal: Option<String>,
}

/// Current lifecycle state of a PTY session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionState {
    /// The process has not reported its exit yet.
    Running,
    /// The process exited and output delivery completed.
    Exited(ExitInfo),
}

/// Errors produced by PTY session operations.
#[derive(Debug)]
pub enum SessionError {
    /// PTY setup, input or resize failed.
    Io(std::io::Error),
    /// The process or PTY backend could not be created.
    Spawn(String),
    /// The child has exited and no more input is accepted.
    Exited,
    /// A shared session lock was poisoned.
    LockPoisoned,
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "PTY I/O failed: {error}"),
            Self::Spawn(error) => write!(formatter, "PTY spawn failed: {error}"),
            Self::Exited => formatter.write_str("PTY session has exited"),
            Self::LockPoisoned => formatter.write_str("PTY session lock was poisoned"),
        }
    }
}

impl std::error::Error for SessionError {}

/// A live, in-process PTY session.
pub struct PtySession {
    pid: Option<u32>,
    /// `None` once the child has exited: the waiter releases it (see `spawn`).
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    state: Arc<(Mutex<SessionState>, Condvar)>,
    #[cfg(unix)]
    session_id: Option<i32>,
}

impl PtySession {
    /// Start a PTY and deliver output and exit notifications on worker threads.
    #[expect(
        clippy::too_many_lines,
        reason = "QUAL-010: existing long function; split it when it next changes"
    )]
    pub fn spawn(
        spec: SpawnSpec,
        on_output: impl Fn(&[u8]) + Send + 'static,
        on_exit: impl Fn(ExitInfo) + Send + 'static,
    ) -> Result<Self, SessionError> {
        let system = native_pty_system();
        let pair = system
            .openpty(PtySize {
                rows: spec.rows,
                cols: spec.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| SessionError::Spawn(error.to_string()))?;
        let mut command = CommandBuilder::new(&spec.program);
        command.args(&spec.args);
        command.cwd(&spec.cwd);
        command.env_clear();
        for (key, value) in &spec.env {
            command.env(key, value);
        }
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| SessionError::Spawn(error.to_string()))?;
        let pid = child.process_id();
        // portable-pty runs the child under setsid(), so its pid is the session id.
        #[cfg(unix)]
        let session_id = pid.and_then(|pid| i32::try_from(pid).ok());
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| SessionError::Spawn(error.to_string()))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|error| SessionError::Spawn(error.to_string()))?;
        let master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>> =
            Arc::new(Mutex::new(Some(pair.master)));
        let writer = Arc::new(Mutex::new(writer));
        let state = Arc::new((Mutex::new(SessionState::Running), Condvar::new()));
        let output_callback: OutputCallback = Arc::new(Mutex::new(Box::new(on_output)));
        let barrier = spec
            .startup_command
            .map(|command| Arc::new((Mutex::new(ShellReadyBarrier::new(command)), Condvar::new())));

        if let Some(barrier_state) = barrier.as_ref() {
            let barrier_state = Arc::clone(barrier_state);
            let writer = Arc::clone(&writer);
            let output_callback = Arc::clone(&output_callback);
            let timeout = spec.ready_timeout;
            thread::spawn(move || {
                let (lock, changed) = &*barrier_state;
                if let Ok(barrier) = lock.lock() {
                    let (mut barrier, _) =
                        match changed
                            .wait_timeout_while(barrier, timeout, |barrier| barrier.is_pending())
                        {
                            Ok(result) => result,
                            Err(_) => return,
                        };
                    let decision = barrier.timeout_decision();
                    if !decision.output.is_empty() {
                        notify_output(&output_callback, &decision.output);
                    }
                    if let Some(data) = decision.startup_input {
                        write_bytes(&writer, &data);
                    }
                }
            });
        }

        let reader_barrier = barrier.clone();
        let reader_writer = Arc::clone(&writer);
        let reader_output = Arc::clone(&output_callback);
        let reader_thread = thread::Builder::new()
            .name("sorcar-pty-reader".into())
            .spawn(move || {
                let mut buffer = [0_u8; 8192];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(count) => {
                            let chunk = &buffer[..count];
                            if let Some(barrier_state) = reader_barrier.as_ref() {
                                if let Ok(mut barrier) = barrier_state.0.lock() {
                                    let decision = barrier.ingest(chunk);
                                    if let Some(command) = decision.startup_input {
                                        write_bytes(&reader_writer, &command);
                                    }
                                    if !decision.output.is_empty() {
                                        notify_output(&reader_output, &decision.output);
                                    }
                                    if decision.ready {
                                        barrier_state.1.notify_all();
                                    }
                                }
                            } else {
                                notify_output(&reader_output, chunk);
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                if let Some(barrier_state) = reader_barrier.as_ref()
                    && let Ok(mut barrier) = barrier_state.0.lock()
                {
                    let pending = barrier.finish();
                    if !pending.is_empty() {
                        notify_output(&reader_output, &pending);
                    }
                }
            })
            .map_err(SessionError::Io)?;

        let wait_state = Arc::clone(&state);
        let wait_master = Arc::clone(&master);
        thread::Builder::new()
            .name("sorcar-pty-waiter".into())
            .spawn(move || {
                let result = child.wait();
                // Release the PTY master before draining the reader: a Windows ConPTY reader
                // reaches EOF only after ClosePseudoConsole, which runs when the master drops,
                // so joining first would never report the exit. The reader keeps its own
                // handle and still drains the remaining output.
                if let Ok(mut master) = wait_master.lock() {
                    master.take();
                }
                let _ = reader_thread.join();
                let exit = result.map(exit_info).unwrap_or(ExitInfo {
                    code: None,
                    signal: None,
                });
                if let Ok(mut current) = wait_state.0.lock() {
                    *current = SessionState::Exited(exit.clone());
                    wait_state.1.notify_all();
                }
                on_exit(exit);
            })
            .map_err(SessionError::Io)?;

        Ok(Self {
            pid,
            master,
            writer,
            state,
            #[cfg(unix)]
            session_id,
        })
    }

    /// Write bytes to the PTY, rejecting input after the exit notification.
    pub fn write(&self, bytes: &[u8]) -> Result<usize, SessionError> {
        if !matches!(self.state(), SessionState::Running) {
            return Err(SessionError::Exited);
        }
        let mut writer = self.writer.lock().map_err(|_| SessionError::LockPoisoned)?;
        writer.write(bytes).map_err(SessionError::Io)
    }

    /// Resize the PTY to the requested column and row dimensions (a no-op once exited).
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), SessionError> {
        let master = self.master.lock().map_err(|_| SessionError::LockPoisoned)?;
        // An exited session has released its PTY; there is nothing left to resize.
        let Some(master) = master.as_ref() else {
            return Ok(());
        };
        master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| SessionError::Spawn(error.to_string()))
    }

    /// Return the child process identifier when the backend provides one.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// The PTY's foreground process group leader (the running job, or the shell when idle).
    /// Unix only; `None` on Windows or when the PTY is gone.
    pub fn foreground_pid(&self) -> Option<u32> {
        #[cfg(unix)]
        {
            let master = self.master.lock().ok()?;
            master
                .as_ref()?
                .process_group_leader()
                .and_then(|pid| u32::try_from(pid).ok())
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    /// Read the process lifecycle state.
    pub fn state(&self) -> SessionState {
        self.state
            .0
            .lock()
            .map(|state| state.clone())
            .unwrap_or(SessionState::Running)
    }

    /// Terminate the PTY process tree, escalating to a hard kill after `grace`.
    pub fn close(&self, grace: Duration) -> Result<(), SessionError> {
        #[cfg(unix)]
        {
            if let Some(session_id) = self.session_id {
                signal_session_tree(session_id, nix::sys::signal::Signal::SIGHUP);
                signal_session_tree(session_id, nix::sys::signal::Signal::SIGTERM);
            }
        }
        #[cfg(windows)]
        if let Some(pid) = self.pid {
            let _ = Command::new("taskkill")
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .status();
        }
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline {
            if matches!(self.state(), SessionState::Exited(_)) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(10));
        }
        #[cfg(unix)]
        if let Some(session_id) = self.session_id {
            signal_session_tree(session_id, nix::sys::signal::Signal::SIGKILL);
        }
        #[cfg(windows)]
        if let Some(pid) = self.pid {
            let _ = Command::new("taskkill")
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .status();
        }
        let wait_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < wait_deadline {
            if matches!(self.state(), SessionState::Exited(_)) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}

fn write_bytes(writer: &Arc<Mutex<Box<dyn Write + Send>>>, bytes: &[u8]) {
    if let Ok(mut writer) = writer.lock() {
        let _ = writer.write_all(bytes);
        let _ = writer.flush();
    }
}

fn notify_output(callback: &OutputCallback, bytes: &[u8]) {
    if let Ok(callback) = callback.lock() {
        callback(bytes);
    }
}

fn exit_info(status: ExitStatus) -> ExitInfo {
    ExitInfo {
        code: Some(status.exit_code() as i32),
        signal: status.signal().map(str::to_owned),
    }
}

#[cfg(unix)]
fn signal_session_tree(session_id: i32, signal: nix::sys::signal::Signal) {
    use nix::sys::signal::{kill, killpg};
    use nix::unistd::Pid;

    let (pids, groups) = session_processes(session_id);
    for group in groups {
        let _ = killpg(Pid::from_raw(group), signal);
    }
    for pid in pids {
        let _ = kill(Pid::from_raw(pid), signal);
    }
}

/// Every process descending from the session leader, plus their process groups. Uses only the
/// `pid`, `ppid` and `pgid` ps keywords, which Linux and macOS both support.
#[cfg(unix)]
fn session_processes(session_id: i32) -> (Vec<i32>, Vec<i32>) {
    let Ok(output) = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,pgid="])
        .output()
    else {
        return (vec![session_id], vec![session_id]);
    };
    let rows: Vec<(i32, i32, i32)> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse::<i32>().ok()?;
            let ppid = fields.next()?.parse::<i32>().ok()?;
            let pgid = fields.next()?.parse::<i32>().ok()?;
            Some((pid, ppid, pgid))
        })
        .collect();
    let mut pids = vec![session_id];
    let mut index = 0;
    while index < pids.len() {
        let parent = pids[index];
        for (pid, ppid, _) in &rows {
            if *ppid == parent && !pids.contains(pid) {
                pids.push(*pid);
            }
        }
        index += 1;
    }
    let own_group = nix::unistd::getpgrp().as_raw();
    let mut groups: Vec<i32> = rows
        .iter()
        .filter(|(pid, _, _)| pids.contains(pid))
        .map(|(_, _, pgid)| *pgid)
        .filter(|pgid| *pgid > 1 && *pgid != own_group)
        .collect();
    groups.push(session_id);
    groups.sort_unstable();
    groups.dedup();
    (pids, groups)
}
