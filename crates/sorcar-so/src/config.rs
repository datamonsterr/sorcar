//! How to reach the SO daemon.

use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use so_core::Paths;
use so_supervisor::transport::Endpoint;
use so_supervisor::{DaemonProcess, spawn_daemon_process};

use crate::SoError;

/// Client name sent in `hello`.
pub const DEFAULT_CLIENT_NAME: &str = "sorcar";

/// How long first use may take to connect and complete `hello` (RPC-013).
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

type Spawner = Arc<dyn Fn() -> io::Result<()> + Send + Sync>;

/// Everything needed to reach (and, if absent, start) the per-user SO daemon.
#[derive(Clone)]
pub struct SoConfig {
    /// Unix socket path, or the named pipe on Windows.
    pub endpoint: Endpoint,
    /// SO's config directory; the Operator token lives under it.
    pub paths: Paths,
    /// The `so` executable used to autostart the daemon (`so daemon`).
    pub so_exe: PathBuf,
    /// Client name sent in `hello`.
    pub client_name: String,
    /// Working directory sent in `hello`.
    pub cwd: PathBuf,
    /// Upper bound for connect + `hello` (the daemon may need to start first).
    pub connect_timeout: Duration,
    spawner: Option<Spawner>,
}

impl fmt::Debug for SoConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SoConfig")
            .field("endpoint", &self.endpoint)
            .field("paths", &self.paths)
            .field("so_exe", &self.so_exe)
            .field("client_name", &self.client_name)
            .field("cwd", &self.cwd)
            .field("connect_timeout", &self.connect_timeout)
            .field("custom_spawner", &self.spawner.is_some())
            .finish()
    }
}

impl SoConfig {
    /// Resolves the endpoint and config directory exactly as SO does
    /// (`SO_SOCKET`, `SO_CONFIG_DIR`, XDG, ...); `so` is looked up on `PATH`.
    pub fn from_env() -> Result<Self, SoError> {
        #[cfg(unix)]
        let endpoint = Endpoint::for_client();
        #[cfg(windows)]
        let endpoint = so_core::env::get("SOCKET")
            .map(Endpoint::new)
            .map_or_else(Endpoint::for_client, Ok);
        let endpoint = endpoint.map_err(|e| SoError::Other(e.to_string()))?;
        let paths = Paths::resolve().map_err(|e| SoError::Other(e.to_string()))?;
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Ok(Self::new(endpoint, paths, PathBuf::from("so"), cwd))
    }

    /// Explicit values; client name and connect timeout take their defaults.
    pub fn new(endpoint: Endpoint, paths: Paths, so_exe: PathBuf, cwd: PathBuf) -> Self {
        Self {
            endpoint,
            paths,
            so_exe,
            client_name: DEFAULT_CLIENT_NAME.to_string(),
            cwd,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            spawner: None,
        }
    }

    /// Replaces the autostart step (default: run `<so_exe> daemon`). The callback only has to
    /// make the daemon start listening; SO polls the socket for up to 5 s afterwards.
    #[must_use]
    pub fn with_spawner(
        mut self,
        spawn: impl Fn() -> io::Result<()> + Send + Sync + 'static,
    ) -> Self {
        self.spawner = Some(Arc::new(spawn));
        self
    }

    /// Sets the client name sent in `hello`.
    #[must_use]
    pub fn with_client_name(mut self, name: impl Into<String>) -> Self {
        self.client_name = name.into();
        self
    }

    /// Sets the connect + `hello` timeout.
    #[must_use]
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// The endpoint rendered for messages.
    pub fn socket_display(&self) -> String {
        self.endpoint.as_path().display().to_string()
    }

    /// Starts the daemon (custom spawner or `so daemon`).
    pub(crate) fn spawn(&self) -> io::Result<Option<DaemonProcess>> {
        match &self.spawner {
            Some(f) => f().map(|()| None),
            None => spawn_daemon_process(&self.so_exe, &self.paths.config_dir).map(Some),
        }
    }
}
