//! Async local IPC transport for `sorcar-ptyd` (Unix domain sockets and Windows named pipes).

use std::fmt;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
#[cfg(any(unix, windows))]
use std::time::Duration;

#[cfg(unix)]
use std::path::{Path, PathBuf};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Local IPC endpoint address for `sorcar-ptyd`.
///
/// On Unix, this wraps a Unix domain socket path. On Windows, this wraps a
/// named pipe path (`\\.\pipe\...`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    #[cfg(unix)]
    path: PathBuf,
    #[cfg(windows)]
    name: String,
}

impl Endpoint {
    /// Returns the default per-user endpoint for `sorcar-ptyd`.
    ///
    /// - Unix: `$XDG_RUNTIME_DIR/sorcar/ptyd.sock` when `XDG_RUNTIME_DIR` is set
    ///   and non-empty, otherwise `<temp_dir>/sorcar-<$USER>/ptyd.sock`.
    /// - Windows: `\\.\pipe\sorcar-ptyd-<USERNAME>`.
    pub fn default_for_user() -> Self {
        #[cfg(unix)]
        {
            if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR")
                && !runtime_dir.is_empty()
            {
                return Self {
                    path: PathBuf::from(runtime_dir).join("sorcar").join("ptyd.sock"),
                };
            }
            let user = std::env::var("USER")
                .ok()
                .filter(|value| !value.is_empty())
                .or_else(|| {
                    std::env::var("LOGNAME")
                        .ok()
                        .filter(|value| !value.is_empty())
                })
                .unwrap_or_else(|| "default".to_owned());
            let sanitized = sanitize_component(&user);
            Self {
                path: std::env::temp_dir()
                    .join(format!("sorcar-{sanitized}"))
                    .join("ptyd.sock"),
            }
        }
        #[cfg(windows)]
        {
            let user = std::env::var("USERNAME")
                .ok()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "default".to_owned());
            let sanitized = sanitize_component(&user);
            Self {
                name: format!(r"\\.\pipe\sorcar-ptyd-{sanitized}"),
            }
        }
    }

    /// Creates a Unix socket [`Endpoint`] from a filesystem path.
    #[cfg(unix)]
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Returns the Unix socket path for this endpoint.
    #[cfg(unix)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Creates a Windows named-pipe [`Endpoint`] from a pipe name or full `\\.\pipe\...` path.
    #[cfg(windows)]
    pub fn from_name(name: impl AsRef<str>) -> Self {
        let raw = name.as_ref();
        let full = if raw.starts_with(r"\\.\pipe\") || raw.starts_with(r"\\?\pipe\") {
            raw.to_owned()
        } else {
            format!(r"\\.\pipe\{raw}")
        };
        Self { name: full }
    }

    /// Returns the full Windows named-pipe name for this endpoint.
    #[cfg(windows)]
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        #[cfg(unix)]
        {
            write!(f, "{}", self.path.display())
        }
        #[cfg(windows)]
        {
            f.write_str(&self.name)
        }
    }
}

fn sanitize_component(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | '\0' => '_',
            _ => ch,
        })
        .collect();
    if cleaned.is_empty() {
        "default".to_owned()
    } else {
        cleaned
    }
}

/// Async local IPC listener bound to an [`Endpoint`].
#[derive(Debug)]
pub struct Listener {
    #[cfg(unix)]
    inner: tokio::net::UnixListener,
    #[cfg(windows)]
    endpoint: Endpoint,
    #[cfg(windows)]
    current: tokio::net::windows::named_pipe::NamedPipeServer,
}

impl Listener {
    /// Binds a new listener at `endpoint`.
    ///
    /// On Unix, creates the parent directory with `0700` permissions if needed,
    /// probes any existing socket file, removes it only when connecting fails,
    /// and returns [`io::ErrorKind::AddrInUse`] if a live daemon answers.
    pub async fn bind(endpoint: &Endpoint) -> io::Result<Self> {
        #[cfg(unix)]
        {
            bind_unix(endpoint.path()).await
        }
        #[cfg(windows)]
        {
            bind_windows(endpoint)
        }
    }

    /// Accepts the next incoming client connection.
    pub async fn accept(&mut self) -> io::Result<Connection> {
        #[cfg(unix)]
        {
            let (stream, _) = self.inner.accept().await?;
            Ok(Connection::from_unix(stream))
        }
        #[cfg(windows)]
        {
            use tokio::net::windows::named_pipe::ServerOptions;

            self.current.connect().await?;
            // Create the next listening instance before handing off the connected one so
            // concurrent clients never observe NotFound between accepts.
            let next = ServerOptions::new().create(self.endpoint.name())?;
            let connected = std::mem::replace(&mut self.current, next);
            Ok(Connection::from_windows_server(connected))
        }
    }
}

#[cfg(unix)]
async fn bind_unix(path: &Path) -> io::Result<Listener> {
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
            let probe = tokio::time::timeout(
                Duration::from_millis(500),
                tokio::net::UnixStream::connect(path),
            )
            .await;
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

    let inner = tokio::net::UnixListener::bind(path)?;
    Ok(Listener { inner })
}

#[cfg(windows)]
fn bind_windows(endpoint: &Endpoint) -> io::Result<Listener> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let current = ServerOptions::new()
        .first_pipe_instance(true)
        .create(endpoint.name())?;
    Ok(Listener {
        endpoint: endpoint.clone(),
        current,
    })
}

/// Connects as a client to an existing listener at `endpoint`.
///
/// On Windows, retries transiently when the server reports `ERROR_PIPE_BUSY`.
pub async fn connect(endpoint: &Endpoint) -> io::Result<Connection> {
    #[cfg(unix)]
    {
        let stream = tokio::net::UnixStream::connect(endpoint.path()).await?;
        Ok(Connection::from_unix(stream))
    }
    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ClientOptions;

        // Win32 ERROR_PIPE_BUSY (231) without pulling in windows-sys.
        const ERROR_PIPE_BUSY: i32 = 231;
        const MAX_BUSY_RETRIES: usize = 100;
        const RETRY_DELAY: Duration = Duration::from_millis(20);

        let mut attempts = 0;
        loop {
            match ClientOptions::new().open(endpoint.name()) {
                Ok(client) => return Ok(Connection::from_windows_client(client)),
                Err(err)
                    if err.raw_os_error() == Some(ERROR_PIPE_BUSY)
                        && attempts < MAX_BUSY_RETRIES =>
                {
                    attempts += 1;
                    tokio::time::sleep(RETRY_DELAY).await;
                }
                Err(err) => return Err(err),
            }
        }
    }
}

/// Bidirectional async byte stream for a single client/daemon IPC connection.
#[derive(Debug)]
pub struct Connection {
    #[cfg(unix)]
    inner: tokio::net::UnixStream,
    #[cfg(windows)]
    inner: WindowsPipe,
}

#[cfg(windows)]
#[derive(Debug)]
enum WindowsPipe {
    Server(tokio::net::windows::named_pipe::NamedPipeServer),
    Client(tokio::net::windows::named_pipe::NamedPipeClient),
}

impl Connection {
    #[cfg(unix)]
    fn from_unix(inner: tokio::net::UnixStream) -> Self {
        Self { inner }
    }

    #[cfg(windows)]
    fn from_windows_server(server: tokio::net::windows::named_pipe::NamedPipeServer) -> Self {
        Self {
            inner: WindowsPipe::Server(server),
        }
    }

    #[cfg(windows)]
    fn from_windows_client(client: tokio::net::windows::named_pipe::NamedPipeClient) -> Self {
        Self {
            inner: WindowsPipe::Client(client),
        }
    }

    /// Splits this connection into independent read and write halves.
    pub fn into_split(self) -> (ConnReader, ConnWriter) {
        #[cfg(unix)]
        {
            let (reader, writer) = self.inner.into_split();
            (
                ConnReader {
                    inner: Box::pin(reader),
                },
                ConnWriter {
                    inner: Box::pin(writer),
                },
            )
        }
        #[cfg(windows)]
        {
            let (reader, writer) = tokio::io::split(self);
            (
                ConnReader {
                    inner: Box::pin(reader),
                },
                ConnWriter {
                    inner: Box::pin(writer),
                },
            )
        }
    }
}

impl AsyncRead for Connection {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        #[cfg(unix)]
        {
            Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
        }
        #[cfg(windows)]
        {
            match &mut self.get_mut().inner {
                WindowsPipe::Server(server) => Pin::new(server).poll_read(cx, buf),
                WindowsPipe::Client(client) => Pin::new(client).poll_read(cx, buf),
            }
        }
    }
}

impl AsyncWrite for Connection {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        #[cfg(unix)]
        {
            Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
        }
        #[cfg(windows)]
        {
            match &mut self.get_mut().inner {
                WindowsPipe::Server(server) => Pin::new(server).poll_write(cx, buf),
                WindowsPipe::Client(client) => Pin::new(client).poll_write(cx, buf),
            }
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        #[cfg(unix)]
        {
            Pin::new(&mut self.get_mut().inner).poll_write_vectored(cx, bufs)
        }
        #[cfg(windows)]
        {
            match &mut self.get_mut().inner {
                WindowsPipe::Server(server) => Pin::new(server).poll_write_vectored(cx, bufs),
                WindowsPipe::Client(client) => Pin::new(client).poll_write_vectored(cx, bufs),
            }
        }
    }

    fn is_write_vectored(&self) -> bool {
        #[cfg(unix)]
        {
            self.inner.is_write_vectored()
        }
        #[cfg(windows)]
        {
            match &self.inner {
                WindowsPipe::Server(server) => server.is_write_vectored(),
                WindowsPipe::Client(client) => client.is_write_vectored(),
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        #[cfg(unix)]
        {
            Pin::new(&mut self.get_mut().inner).poll_flush(cx)
        }
        #[cfg(windows)]
        {
            match &mut self.get_mut().inner {
                WindowsPipe::Server(server) => Pin::new(server).poll_flush(cx),
                WindowsPipe::Client(client) => Pin::new(client).poll_flush(cx),
            }
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        #[cfg(unix)]
        {
            Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
        }
        #[cfg(windows)]
        {
            match &mut self.get_mut().inner {
                WindowsPipe::Server(server) => Pin::new(server).poll_shutdown(cx),
                WindowsPipe::Client(client) => Pin::new(client).poll_shutdown(cx),
            }
        }
    }
}

/// Read half of a [`Connection`] returned by [`Connection::into_split`].
pub struct ConnReader {
    inner: Pin<Box<dyn AsyncRead + Send>>,
}

impl fmt::Debug for ConnReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnReader").finish_non_exhaustive()
    }
}

impl AsyncRead for ConnReader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.get_mut().inner.as_mut().poll_read(cx, buf)
    }
}

/// Write half of a [`Connection`] returned by [`Connection::into_split`].
pub struct ConnWriter {
    inner: Pin<Box<dyn AsyncWrite + Send>>,
}

impl fmt::Debug for ConnWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnWriter").finish_non_exhaustive()
    }
}

impl AsyncWrite for ConnWriter {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.get_mut().inner.as_mut().poll_write(cx, buf)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.get_mut().inner.as_mut().poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().inner.as_mut().poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().inner.as_mut().poll_shutdown(cx)
    }
}
