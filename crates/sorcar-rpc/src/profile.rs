//! User profile directory and runtime file path resolution.

use std::path::{Path, PathBuf};

use crate::proto::{ErrorCode, RpcError};

/// Environment variable overriding the default sorcar data directory.
pub const SORCAR_HOME_ENV: &str = "SORCAR_HOME";

/// A sorcar user data profile owning runtime state files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Root directory of this profile.
    pub dir: PathBuf,
}

impl Profile {
    /// Resolves the active profile from `SORCAR_HOME` if set and non-empty, else `dirs::data_dir()/sorcar`.
    pub fn resolve() -> Result<Self, RpcError> {
        if let Some(home) = std::env::var_os(SORCAR_HOME_ENV)
            && !home.is_empty()
        {
            return Ok(Self::at(PathBuf::from(home)));
        }
        let base = dirs::data_dir().ok_or_else(|| {
            RpcError::new(
                ErrorCode::Internal,
                "Cannot determine user data directory for sorcar profile",
            )
        })?;
        Ok(Self::at(base.join("sorcar")))
    }

    /// Creates a profile rooted at `path`.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { dir: path.into() }
    }

    /// Root directory of this profile.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Path to `runtime.json`.
    pub fn runtime_json(&self) -> PathBuf {
        self.dir.join("runtime.json")
    }

    /// Path to `runtime.lock`.
    pub fn lock_path(&self) -> PathBuf {
        self.dir.join("runtime.lock")
    }

    /// Path to the Unix socket directory (`<dir>/run`).
    pub fn socket_dir(&self) -> PathBuf {
        self.dir.join("run")
    }

    /// Path to the Unix domain socket (`<dir>/run/sorcar.sock`).
    pub fn socket_path(&self) -> PathBuf {
        self.socket_dir().join("sorcar.sock")
    }
}
