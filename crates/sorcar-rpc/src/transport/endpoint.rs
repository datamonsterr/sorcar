use std::fmt;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Transport kind of a local IPC endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EndpointKind {
    /// Unix domain socket.
    Unix,
    /// Windows named pipe.
    NamedPipe,
}

/// Local IPC endpoint, parameterized by its path representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint<P> {
    /// Transport mechanism.
    pub kind: EndpointKind,
    /// Socket path or named pipe name.
    pub path: P,
}

impl Endpoint<String> {
    /// Constructs a Unix domain socket endpoint.
    pub fn unix(path: impl Into<String>) -> Self {
        Self {
            kind: EndpointKind::Unix,
            path: path.into(),
        }
    }

    /// Constructs a Windows named pipe endpoint.
    pub fn named_pipe(path: impl Into<String>) -> Self {
        Self {
            kind: EndpointKind::NamedPipe,
            path: path.into(),
        }
    }
}

/// An endpoint with a native filesystem path on Unix or a pipe name on Windows.
#[cfg(unix)]
pub type LocalEndpoint = Endpoint<PathBuf>;
/// An endpoint with a native filesystem path on Unix or a pipe name on Windows.
#[cfg(windows)]
pub type LocalEndpoint = Endpoint<String>;

impl LocalEndpoint {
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
                return Self::from_path(
                    PathBuf::from(runtime_dir).join("sorcar").join("ptyd.sock"),
                );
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
            Self::from_path(
                std::env::temp_dir()
                    .join(format!("sorcar-{sanitized}"))
                    .join("ptyd.sock"),
            )
        }
        #[cfg(windows)]
        {
            let user = std::env::var("USERNAME")
                .ok()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "default".to_owned());
            let sanitized = sanitize_component(&user);
            Self::from_name(format!("sorcar-ptyd-{sanitized}"))
        }
    }

    /// Creates a Unix socket [`Endpoint`] from a filesystem path.
    #[cfg(unix)]
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        Self {
            kind: EndpointKind::Unix,
            path: path.into(),
        }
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
        Self::named_pipe(full)
    }

    /// Returns the full Windows named-pipe name for this endpoint.
    #[cfg(windows)]
    pub fn name(&self) -> &str {
        &self.path
    }
}

impl<P: AsRef<Path>> fmt::Display for Endpoint<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.path.as_ref().display().fmt(f)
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
