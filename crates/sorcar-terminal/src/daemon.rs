//! The `sorcar-ptyd` server (ADR-0002): a detached process that owns every PTY and serves
//! clients over a local socket. Terminals outlive client connections, so the UI can close and
//! reattach later; only `Shutdown { kill_all: true }` ("quit completely") ends them.

mod conn;
mod registry;

use std::collections::HashMap;
use std::io;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::Notify;

pub use registry::SpecBuilder;
use registry::{Registry, Terminal, internal, parent_env};

use crate::protocol::{Endpoint, ErrorBody, Listener, SpawnRequest};
use crate::session::SpawnSpec;
use crate::{env, shell};

/// How long a startup command waits for the shell-ready marker before it is sent anyway.
pub const DEFAULT_READY_TIMEOUT: Duration = Duration::from_secs(5);

/// Shared daemon state.
pub(crate) struct Daemon {
    registry: Mutex<Registry>,
    builder: Box<SpecBuilder>,
    stop: Notify,
}

impl Daemon {
    fn registry(&self) -> Result<MutexGuard<'_, Registry>, ErrorBody> {
        self.registry
            .lock()
            .map_err(|_| internal("registry lock poisoned"))
    }

    fn terminal(&self, handle: &str) -> Result<Arc<Terminal>, ErrorBody> {
        self.registry()?.get(handle)
    }
}

/// Serves `endpoint` until a shutdown request stops the daemon.
pub async fn serve(endpoint: &Endpoint, builder: Box<SpecBuilder>) -> io::Result<()> {
    let mut listener = Listener::bind(endpoint).await?;
    let daemon = Arc::new(Daemon {
        registry: Mutex::new(Registry::default()),
        builder,
        stop: Notify::new(),
    });
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (reader, writer) = accepted?.into_split();
                tokio::spawn(conn::serve(Arc::clone(&daemon), reader, writer));
            }
            () = daemon.stop.notified() => break,
        }
    }
    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(endpoint.path());
    }
    Ok(())
}

/// The default spawn: the request's program, or the user's default shell, with the sorcar
/// terminal environment.
pub fn default_spec(request: &SpawnRequest) -> Result<SpawnSpec, String> {
    let (program, args) = match &request.program {
        Some(program) => (program.clone(), request.args.clone().unwrap_or_default()),
        None => {
            let launch = shell::resolve_default_shell();
            let args = request.args.clone().unwrap_or(launch.args);
            (launch.program.to_string_lossy().into_owned(), args)
        }
    };
    let parent: HashMap<String, String> = parent_env().into_iter().collect();
    let overrides: HashMap<String, String> = request.env.clone().into_iter().collect();
    let env = env::build_pty_environment_with(&parent, &overrides, &request.handle);
    Ok(SpawnSpec {
        program,
        args,
        cwd: request.cwd.clone(),
        env: env.into_iter().collect(),
        cols: request.cols,
        rows: request.rows,
        startup_command: request.startup_command.clone(),
        ready_timeout: DEFAULT_READY_TIMEOUT,
    })
}

/// Entry point of the `sorcar-ptyd` binary: `sorcar-ptyd [--endpoint <socket path | pipe name>]`.
pub fn main_entry() -> ExitCode {
    let endpoint = match parse_endpoint(std::env::args().skip(1)) {
        Ok(endpoint) => endpoint,
        Err(message) => {
            eprintln!("sorcar-ptyd: {message}");
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("sorcar-ptyd: cannot start runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(serve(&endpoint, Box::new(default_spec))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sorcar-ptyd: {endpoint}: {e}");
            ExitCode::FAILURE
        }
    }
}

fn parse_endpoint(mut args: impl Iterator<Item = String>) -> Result<Endpoint, String> {
    let mut endpoint = Endpoint::default_for_user();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--endpoint" => {
                let value = args.next().ok_or("--endpoint needs a value")?;
                endpoint = endpoint_from(&value);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(endpoint)
}

/// An endpoint from its string form: a socket path on unix, a pipe name on Windows.
pub fn endpoint_from(value: &str) -> Endpoint {
    #[cfg(unix)]
    {
        Endpoint::from_path(value)
    }
    #[cfg(windows)]
    {
        Endpoint::from_name(value)
    }
}
