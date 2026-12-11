//! Cross-platform local IPC transport (Unix domain socket / Windows named pipe).

use tokio::io::{AsyncRead, AsyncWrite};

use crate::discovery::{Endpoint, EndpointKind};
use crate::profile::Profile;
use crate::proto::{ErrorCode, RpcError};

/// Combined async read/write stream trait for IPC connections.
pub trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}

/// Type-erased async IPC stream returned by [`Listener::accept`] and [`connect`].
pub type BoxedStream = Box<dyn AsyncStream>;

/// Platform-native IPC listener bound for a [`Profile`].
///
/// On Windows, the named pipe uses the default DACL without unsafe security descriptor APIs;
/// the default pipe DACL only grants other users read access and every RPC request requires the
/// runtime authentication token.
pub struct Listener {
    #[cfg(unix)]
    inner: tokio::net::UnixListener,
    #[cfg(unix)]
    socket_path: std::path::PathBuf,
    #[cfg(windows)]
    server: tokio::net::windows::named_pipe::NamedPipeServer,
    #[cfg(windows)]
    pipe_name: String,
}

impl Listener {
    /// Binds a local IPC listener for `profile` and `runtime_id`.
    ///
    /// On Unix, creates `<dir>/run` with mode `0700` if absent, refuses to start if an existing
    /// socket directory is accessible by group or other (`mode & 0o077 != 0`), removes any stale
    /// socket file, binds `<dir>/run/sorcar.sock`, and sets socket permissions to `0600`.
    ///
    /// On Windows, binds `\\.\pipe\sorcar-<runtime_id>` with `first_pipe_instance(true)` and
    /// `reject_remote_clients(true)`. The default pipe DACL only grants other users read access
    /// and every request needs the auth token.
    pub fn bind(profile: &Profile, runtime_id: &str) -> Result<(Self, Endpoint), RpcError> {
        #[cfg(unix)]
        {
            let _ = runtime_id;
            bind_unix(profile)
        }
        #[cfg(windows)]
        {
            let _ = profile;
            bind_windows(runtime_id)
        }
    }

    /// Accepts the next incoming IPC connection.
    pub async fn accept(&mut self) -> Result<BoxedStream, RpcError> {
        #[cfg(unix)]
        {
            let (stream, _addr) = self.inner.accept().await.map_err(|e| {
                RpcError::new(ErrorCode::Internal, format!("socket accept failed: {e}"))
            })?;
            Ok(Box::new(stream))
        }
        #[cfg(windows)]
        {
            use tokio::net::windows::named_pipe::ServerOptions;
            self.server.connect().await.map_err(|e| {
                RpcError::new(
                    ErrorCode::Internal,
                    format!("named pipe accept failed: {e}"),
                )
            })?;
            let next = ServerOptions::new()
                .reject_remote_clients(true)
                .create(&self.pipe_name)
                .map_err(|e| {
                    RpcError::new(
                        ErrorCode::Internal,
                        format!(
                            "failed to create next pipe instance {}: {e}",
                            self.pipe_name
                        ),
                    )
                })?;
            let connected = std::mem::replace(&mut self.server, next);
            Ok(Box::new(connected))
        }
    }
}

#[cfg(unix)]
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

#[cfg(unix)]
fn bind_unix(profile: &Profile) -> Result<(Listener, Endpoint), RpcError> {
    use std::fs::{self, DirBuilder};
    use std::io;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    fs::create_dir_all(profile.dir()).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!(
                "failed to create profile dir {}: {e}",
                profile.dir().display()
            ),
        )
    })?;

    let sock_dir = profile.socket_dir();
    match fs::symlink_metadata(&sock_dir) {
        Ok(meta) => {
            if !meta.is_dir() {
                return Err(RpcError::new(
                    ErrorCode::InvalidArgument,
                    format!("socket path {} is not a directory", sock_dir.display()),
                ));
            }
            let mode = meta.permissions().mode();
            if mode & 0o077 != 0 {
                return Err(RpcError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "socket directory {} is accessible by group or other; run chmod 700 {}",
                        sock_dir.display(),
                        sock_dir.display()
                    ),
                ));
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            DirBuilder::new()
                .mode(0o700)
                .create(&sock_dir)
                .map_err(|err| {
                    RpcError::new(
                        ErrorCode::Internal,
                        format!(
                            "failed to create socket directory {}: {err}",
                            sock_dir.display()
                        ),
                    )
                })?;
            fs::set_permissions(&sock_dir, fs::Permissions::from_mode(0o700)).map_err(|err| {
                RpcError::new(
                    ErrorCode::Internal,
                    format!("failed to chmod {}: {err}", sock_dir.display()),
                )
            })?;
        }
        Err(e) => {
            return Err(RpcError::new(
                ErrorCode::Internal,
                format!("failed to stat {}: {e}", sock_dir.display()),
            ));
        }
    }

    let socket_path = profile.socket_path();
    match fs::remove_file(&socket_path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(RpcError::new(
                ErrorCode::Internal,
                format!(
                    "failed to remove stale socket {}: {e}",
                    socket_path.display()
                ),
            ));
        }
    }

    let listener = tokio::net::UnixListener::bind(&socket_path).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to bind socket {}: {e}", socket_path.display()),
        )
    })?;

    fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600)).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to chmod socket {}: {e}", socket_path.display()),
        )
    })?;

    let endpoint = Endpoint::unix(socket_path.to_string_lossy().into_owned());
    Ok((
        Listener {
            inner: listener,
            socket_path,
        },
        endpoint,
    ))
}

#[cfg(windows)]
fn bind_windows(runtime_id: &str) -> Result<(Listener, Endpoint), RpcError> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let pipe_name = format!(r"\\.\pipe\sorcar-{runtime_id}");
    // No unsafe custom security descriptor: default pipe DACL only grants other users read access,
    // and every request must carry the runtime auth token.
    let server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&pipe_name)
        .map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!("failed to bind named pipe {pipe_name}: {e}"),
            )
        })?;

    let endpoint = Endpoint::named_pipe(pipe_name.clone());
    Ok((Listener { server, pipe_name }, endpoint))
}

/// Connects to a running runtime's IPC [`Endpoint`].
pub async fn connect(endpoint: &Endpoint) -> Result<BoxedStream, RpcError> {
    match endpoint.kind {
        EndpointKind::Unix => connect_unix(&endpoint.path).await,
        EndpointKind::NamedPipe => connect_windows(&endpoint.path).await,
    }
}

#[cfg(unix)]
async fn connect_unix(path: &str) -> Result<BoxedStream, RpcError> {
    let stream = tokio::net::UnixStream::connect(path).await.map_err(|_| {
        RpcError::new(
            ErrorCode::RuntimeUnavailable,
            "Cannot reach the sorcar runtime",
        )
    })?;
    Ok(Box::new(stream))
}

#[cfg(not(unix))]
async fn connect_unix(_path: &str) -> Result<BoxedStream, RpcError> {
    Err(RpcError::new(
        ErrorCode::RuntimeUnavailable,
        "Unix domain sockets are not supported on this platform",
    ))
}

#[cfg(windows)]
async fn connect_windows(pipe_name: &str) -> Result<BoxedStream, RpcError> {
    use std::time::Duration;
    use tokio::net::windows::named_pipe::ClientOptions;

    const ERROR_PIPE_BUSY: i32 = 231;

    for _ in 0..50 {
        match ClientOptions::new().open(pipe_name) {
            Ok(client) => return Ok(Box::new(client)),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(_) => break,
        }
    }

    Err(RpcError::new(
        ErrorCode::RuntimeUnavailable,
        "Cannot reach the sorcar runtime",
    ))
}

#[cfg(not(windows))]
async fn connect_windows(_pipe_name: &str) -> Result<BoxedStream, RpcError> {
    Err(RpcError::new(
        ErrorCode::RuntimeUnavailable,
        "Windows named pipes are not supported on this platform",
    ))
}
