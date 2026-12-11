//! Exclusive per-profile runtime lock (`runtime.lock`).

use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::PathBuf;

use serde_json::json;

use crate::discovery;
use crate::profile::Profile;
use crate::proto::{ErrorCode, RpcError};

/// Exclusive OS lock guaranteeing a single runtime instance per [`Profile`].
///
/// The lock is released automatically when dropped.
#[derive(Debug)]
pub struct ProfileLock {
    _file: File,
    path: PathBuf,
}

impl ProfileLock {
    /// Acquires the exclusive lock at `profile.lock_path()`.
    ///
    /// Fails with [`ErrorCode::Conflict`] and message
    /// `"sorcar is already running for this profile"` if another runtime holds it.
    pub fn acquire(profile: &Profile) -> Result<Self, RpcError> {
        fs::create_dir_all(profile.dir()).map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!(
                    "failed to create profile dir {}: {e}",
                    profile.dir().display()
                ),
            )
        })?;

        let path = profile.lock_path();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| {
                RpcError::new(
                    ErrorCode::Internal,
                    format!("failed to open {}: {e}", path.display()),
                )
            })?;

        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file, path }),
            Err(TryLockError::WouldBlock) => {
                let err = match discovery::read_raw(profile) {
                    Ok(Some(info)) => RpcError::with_data(
                        ErrorCode::Conflict,
                        "sorcar is already running for this profile",
                        json!({
                            "runtimeId": info.runtime_id,
                            "endpoint": info.endpoint,
                        }),
                    ),
                    _ => RpcError::new(
                        ErrorCode::Conflict,
                        "sorcar is already running for this profile",
                    ),
                };
                Err(err)
            }
            Err(TryLockError::Error(e)) => Err(RpcError::new(
                ErrorCode::Internal,
                format!("failed to lock {}: {e}", path.display()),
            )),
        }
    }

    /// Path to the underlying lock file.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}
