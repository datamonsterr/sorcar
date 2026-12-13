//! Async byte streams and listeners for local IPC.

use std::fmt;
use std::io;
#[cfg(unix)]
use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

#[cfg(windows)]
use interprocess::os::windows::{
    named_pipe::{
        PipeListenerOptions,
        pipe_mode::Bytes,
        tokio::{DuplexPipeStream, PipeListener},
    },
    security_descriptor::SecurityDescriptor,
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

pub use super::endpoint::LocalEndpoint;
use super::{BoxedStream, EndpointKind};

#[cfg(windows)]
type BytePipe = DuplexPipeStream<Bytes>;

/// Async listener for a Unix domain socket or a Windows named pipe.
#[derive(Debug)]
pub struct Listener {
    #[cfg(unix)]
    inner: tokio::net::UnixListener,
    #[cfg(windows)]
    inner: PipeListener<Bytes, Bytes>,
    #[cfg(windows)]
    terminal_pipe: bool,
}

impl Listener {
    /// Binds a ptyd endpoint. On Unix, prepares its parent directory and replaces only stale
    /// sockets. The caller is responsible for removing the socket at shutdown.
    pub async fn bind(endpoint: &LocalEndpoint) -> io::Result<Self> {
        match endpoint.kind {
            #[cfg(unix)]
            EndpointKind::Unix => bind_ptyd_socket(endpoint.path()).await,
            #[cfg(windows)]
            EndpointKind::NamedPipe => Self::bind_windows(endpoint.name(), None),
            _ => Err(unsupported_endpoint()),
        }
    }

    #[cfg(unix)]
    pub(super) fn bind_unix(path: &Path) -> io::Result<Self> {
        let inner = tokio::net::UnixListener::bind(path)?;
        Ok(Self { inner })
    }

    #[cfg(windows)]
    pub(super) fn bind_windows(
        name: &str,
        security: Option<SecurityDescriptor>,
    ) -> io::Result<Self> {
        let name = widestring::U16CString::from_str(name)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
        let terminal_pipe = security.is_none();
        let mut options = PipeListenerOptions::new()
            .path(name.as_ucstr())
            .accept_remote(false)
            .security_descriptor(security);
        if terminal_pipe {
            // Match the buffer sizes of Tokio's default ServerOptions.
            options = options
                .input_buffer_size_hint(65536)
                .output_buffer_size_hint(65536);
        }
        let inner = options.create_tokio_duplex::<Bytes>()?;
        Ok(Self {
            inner,
            terminal_pipe,
        })
    }

    /// Accepts the next incoming connection.
    pub async fn accept(&mut self) -> io::Result<Connection> {
        #[cfg(unix)]
        let (inner, _) = self.inner.accept().await?;
        #[cfg(windows)]
        let inner: BoxedStream = {
            let stream = self.inner.accept().await?;
            if self.terminal_pipe {
                Box::new(TerminalPipe(stream))
            } else {
                Box::new(stream)
            }
        };
        Ok(Connection { inner })
    }
}

fn unsupported_endpoint() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "unsupported local endpoint kind",
    )
}

/// Connects to a ptyd endpoint. On Windows, retries while its pipe reports that it is busy.
pub async fn connect(endpoint: &LocalEndpoint) -> io::Result<Connection> {
    match endpoint.kind {
        #[cfg(unix)]
        EndpointKind::Unix => connect_unix(endpoint.path()).await,
        #[cfg(windows)]
        EndpointKind::NamedPipe => {
            let delays = std::iter::repeat_n(Some(Duration::from_millis(20)), 100).chain([None]);
            connect_windows(endpoint.name(), delays).await
        }
        _ => Err(unsupported_endpoint()),
    }
}

#[cfg(unix)]
pub(super) async fn connect_unix(path: &Path) -> io::Result<Connection> {
    let inner = tokio::net::UnixStream::connect(path).await?;
    Ok(Connection { inner })
}

#[cfg(windows)]
pub(super) async fn connect_windows(
    name: &str,
    delays: impl IntoIterator<Item = Option<Duration>>,
) -> io::Result<Connection> {
    use tokio::net::windows::named_pipe::ClientOptions;

    const ERROR_PIPE_BUSY: i32 = 231;

    for delay in delays {
        match ClientOptions::new().open(name) {
            Ok(stream) => {
                return Ok(Connection {
                    inner: Box::new(stream),
                });
            }
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => match delay {
                Some(delay) => tokio::time::sleep(delay).await,
                None => return Err(err),
            },
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::from_raw_os_error(ERROR_PIPE_BUSY))
}

/// Bidirectional async byte stream for a local IPC connection.
pub struct Connection {
    #[cfg(unix)]
    inner: tokio::net::UnixStream,
    #[cfg(windows)]
    inner: BoxedStream,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection").finish_non_exhaustive()
    }
}

impl Connection {
    pub(super) fn into_boxed(self) -> BoxedStream {
        #[cfg(unix)]
        {
            Box::new(self.inner)
        }
        #[cfg(windows)]
        {
            self.inner
        }
    }

    /// Splits the connection into independent read and write halves.
    pub fn into_split(self) -> (ConnReader, ConnWriter) {
        #[cfg(unix)]
        {
            self.inner.into_split()
        }
        #[cfg(windows)]
        {
            tokio::io::split(self)
        }
    }
}

/// Read half of a local connection.
#[cfg(unix)]
pub type ConnReader = tokio::net::unix::OwnedReadHalf;
/// Read half of a local connection.
#[cfg(windows)]
pub type ConnReader = tokio::io::ReadHalf<Connection>;
/// Write half of a local connection.
#[cfg(unix)]
pub type ConnWriter = tokio::net::unix::OwnedWriteHalf;
/// Write half of a local connection.
#[cfg(windows)]
pub type ConnWriter = tokio::io::WriteHalf<Connection>;

impl AsyncRead for Connection {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Connection {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

// Ptyd used Tokio's unbuffered pipe stream. Keep its immediate flush and drop behavior:
// frame writes must not wait for the peer to read them, and teardown must close the pipe.
#[cfg(windows)]
struct TerminalPipe(BytePipe);

#[cfg(windows)]
impl Drop for TerminalPipe {
    fn drop(&mut self) {
        self.0.assume_flushed();
    }
}

#[cfg(windows)]
impl AsyncRead for TerminalPipe {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
    }
}

#[cfg(windows)]
impl AsyncWrite for TerminalPipe {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[cfg(unix)]
async fn bind_ptyd_socket(path: &Path) -> io::Result<Listener> {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let existed = parent.exists();
        std::fs::create_dir_all(parent)?;
        let perms = std::fs::Permissions::from_mode(0o700);
        if !existed {
            std::fs::set_permissions(parent, perms)?;
        } else {
            // Best-effort tighten perms on existing user-owned parent directories; ignore
            // PermissionDenied for shared directories like /tmp.
            if let Err(err) = std::fs::set_permissions(parent, perms)
                && err.kind() != io::ErrorKind::PermissionDenied
            {
                return Err(err);
            }
        }
    }

    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.file_type().is_socket() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("non-socket path already exists: {}", path.display()),
                ));
            }
            let probe = tokio::time::timeout(Duration::from_millis(500), connect_unix(path)).await;
            match probe {
                Ok(Ok(_)) | Err(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        format!("socket already in use: {}", path.display()),
                    ));
                }
                Ok(Err(_)) => match std::fs::remove_file(path) {
                    Ok(()) => {}
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(err) => return Err(err),
                },
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    Listener::bind_unix(path)
}

#[cfg(all(test, unix))]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    use super::*;

    #[tokio::test]
    async fn qual_003_unix_endpoint_preserves_non_utf8_path() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(OsStr::from_bytes(b"ptyd-\xff.sock"));
        let endpoint = LocalEndpoint::from_path(&path);

        // Endpoint construction must preserve the original Unix path bytes even on
        // filesystems that reject non-UTF-8 socket names (for example, macOS).
        assert_eq!(
            endpoint.path.as_os_str().as_bytes(),
            path.as_os_str().as_bytes()
        );

        #[cfg(target_os = "linux")]
        {
            let mut listener = Listener::bind(&endpoint).await?;

            let (client, accepted) = tokio::try_join!(connect(&endpoint), listener.accept())?;
            drop((client, accepted));
            drop(listener);
            assert!(path.exists());
        }
        Ok(())
    }
}
