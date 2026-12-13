//! The `sorcar-ptyd` server (ADR-0002): a detached process that owns every PTY and serves
//! clients over a local socket. Terminals outlive client connections, so the UI can close and
//! reattach later; only `Shutdown { kill_all: true }` ("quit completely") ends them.

mod conn;
mod registry;

use std::io;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::Notify;

pub use registry::SpecBuilder;
use registry::{Registry, Terminal, internal};

use crate::launch::{self, LaunchContext, LaunchRequest};
use crate::protocol::{Endpoint, ErrorBody, Listener, SpawnRequest};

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

/// Serves `endpoint` until a shutdown request or (on Unix) removal of its socket stops the daemon.
pub async fn serve(endpoint: &Endpoint, builder: Box<SpecBuilder>) -> io::Result<()> {
    let mut listener = Listener::bind(endpoint).await?;
    #[cfg(unix)]
    let bound_socket_identity = socket_identity(endpoint)?;
    let daemon = Arc::new(Daemon {
        registry: Mutex::new(Registry::default()),
        builder,
        stop: Notify::new(),
    });
    #[cfg(unix)]
    let socket_removal = async {
        let mut endpoint_check = tokio::time::interval_at(
            tokio::time::Instant::now() + std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(1),
        );
        loop {
            endpoint_check.tick().await;
            if socket_identity(endpoint).ok() != Some(bound_socket_identity) {
                break;
            }
        }
    };
    #[cfg(windows)]
    let socket_removal = std::future::pending::<()>();
    #[cfg(unix)]
    tokio::pin!(socket_removal);
    #[cfg(windows)]
    tokio::pin!(socket_removal);
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (reader, writer) = accepted?.into_split();
                tokio::spawn(conn::serve(Arc::clone(&daemon), reader, writer));
            }
            () = daemon.stop.notified() => break,
            () = &mut socket_removal => break,
        }
    }
    #[cfg(unix)]
    {
        if socket_identity(endpoint).ok() == Some(bound_socket_identity) {
            let _ = std::fs::remove_file(endpoint.path());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn socket_identity(endpoint: &Endpoint) -> io::Result<(u64, u64)> {
    let metadata = std::fs::metadata(endpoint.path())?;
    Ok((metadata.dev(), metadata.ino()))
}

/// Spawns through [`launch::build_spawn_spec`]: the request's program or the user's default
/// shell, the sorcar terminal environment and shell integration (ready marker, OSC 7, CLI on
/// PATH), with wrapper files under `ctx.integration_dir`.
pub fn launch_builder(ctx: LaunchContext) -> Box<SpecBuilder> {
    Box::new(move |request: &SpawnRequest| {
        let launch = LaunchRequest {
            handle: request.handle.clone(),
            cwd: request.cwd.clone(),
            cols: request.cols,
            rows: request.rows,
            program: request.program.clone(),
            args: request.args.clone(),
            env: request.env.clone(),
            startup_command: request.startup_command.clone(),
        };
        launch::build_spawn_spec(&launch, &ctx).map_err(|e| e.to_string())
    })
}

/// The launch context of a daemon serving `endpoint`: integration files next to the socket (or
/// in the temp dir), and the bundled `sorcar` CLI from `SORCAR_CLI_DIR` or the daemon's own
/// directory.
pub fn host_launch_context(endpoint: &Endpoint) -> LaunchContext {
    #[cfg(unix)]
    let state_dir = endpoint
        .path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(windows)]
    let state_dir = {
        let _ = endpoint;
        std::env::temp_dir().join("sorcar-ptyd")
    };
    let mut ctx = LaunchContext::for_current_host(state_dir.join("shell-integration"));
    ctx.sorcar_cli_dir = std::env::var_os("SORCAR_CLI_DIR")
        .map(PathBuf::from)
        .or_else(bundled_cli_dir);
    ctx
}

fn bundled_cli_dir() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let cli = if cfg!(windows) {
        "sorcar.exe"
    } else {
        "sorcar"
    };
    dir.join(cli).is_file().then_some(dir)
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
    match runtime.block_on(serve(
        &endpoint,
        launch_builder(host_launch_context(&endpoint)),
    )) {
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
