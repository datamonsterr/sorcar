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
/// On Windows, the named pipe uses a protected DACL granting `GENERIC_ALL` only to the current
/// user's SID and rejects remote clients.
pub struct Listener {
    #[cfg(unix)]
    inner: tokio::net::UnixListener,
    #[cfg(unix)]
    socket_path: std::path::PathBuf,
    #[cfg(windows)]
    server: interprocess::os::windows::named_pipe::tokio::PipeListener<
        interprocess::os::windows::named_pipe::pipe_mode::Bytes,
        interprocess::os::windows::named_pipe::pipe_mode::Bytes,
    >,
}

impl Listener {
    /// Binds a local IPC listener for `profile` and `runtime_id`.
    ///
    /// On Unix, creates `<dir>/run` with mode `0700` if absent, refuses to start if an existing
    /// socket directory is accessible by group or other (`mode & 0o077 != 0`), removes any stale
    /// socket file, binds `<dir>/run/sorcar.sock`, and sets socket permissions to `0600`.
    ///
    /// On Windows, binds `\\.\pipe\sorcar-<runtime_id>` with `FILE_FLAG_FIRST_PIPE_INSTANCE`,
    /// `PIPE_REJECT_REMOTE_CLIENTS`, and a protected DACL granting `GENERIC_ALL` only to the
    /// current user's SID.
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
            let stream = self.server.accept().await.map_err(|e| {
                RpcError::new(
                    ErrorCode::Internal,
                    format!("named pipe accept failed: {e}"),
                )
            })?;
            Ok(Box::new(stream))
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
fn owner_only_security_descriptor()
-> Result<interprocess::os::windows::security_descriptor::SecurityDescriptor, RpcError> {
    use interprocess::os::windows::security_descriptor::SecurityDescriptor;
    use widestring::U16CString;
    use win_security_identifier::{GetCurrentSid, SecurityIdentifier};

    let sid = SecurityIdentifier::get_current_user_sid().map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to determine current user SID for named pipe DACL: {e}"),
        )
    })?;
    let sddl = format!("D:P(A;;GA;;;{sid})");
    let sddl_wide = U16CString::from_str(&sddl).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to encode named pipe SDDL: {e}"),
        )
    })?;
    SecurityDescriptor::deserialize(&sddl_wide).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to deserialize named pipe security descriptor: {e}"),
        )
    })
}

#[cfg(windows)]
fn bind_windows(runtime_id: &str) -> Result<(Listener, Endpoint), RpcError> {
    use interprocess::os::windows::named_pipe::{PipeListenerOptions, pipe_mode};

    let pipe_name = format!(r"\\.\pipe\sorcar-{runtime_id}");
    let sd = owner_only_security_descriptor()?;
    let server = PipeListenerOptions::new()
        .path(pipe_name.as_str())
        .accept_remote(false)
        .security_descriptor(Some(sd))
        .create_tokio_duplex::<pipe_mode::Bytes>()
        .map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!("failed to bind named pipe {pipe_name}: {e}"),
            )
        })?;

    let endpoint = Endpoint::named_pipe(pipe_name);
    Ok((Listener { server }, endpoint))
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
