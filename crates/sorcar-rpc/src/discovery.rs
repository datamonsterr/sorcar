//! Runtime discovery file (`runtime.json`) read/write and liveness verification.

use std::fs::{self, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::profile::Profile;
use crate::proto::{ErrorCode, RpcError};

/// Transport kind of a runtime endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EndpointKind {
    /// Unix domain socket.
    Unix,
    /// Windows named pipe.
    NamedPipe,
}

/// Transport endpoint advertised in `runtime.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    /// Transport mechanism.
    pub kind: EndpointKind,
    /// Socket path or named pipe name.
    pub path: String,
}

impl Endpoint {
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

/// Runtime discovery metadata written to `runtime.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    /// Unique identifier for this runtime instance.
    pub runtime_id: String,
    /// Process ID of the runtime (informational; liveness uses the profile lock).
    pub pid: u32,
    /// IPC endpoint clients should connect to.
    pub endpoint: Endpoint,
    /// Authentication token required on every RPC request.
    pub auth_token: String,
    /// Startup timestamp in Unix milliseconds.
    pub started_at: u64,
}

/// Atomically writes `runtime.json` (temp file + rename) with mode `0600` on Unix.
pub fn write(profile: &Profile, info: &RuntimeInfo) -> Result<(), RpcError> {
    fs::create_dir_all(profile.dir()).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!(
                "failed to create profile dir {}: {e}",
                profile.dir().display()
            ),
        )
    })?;

    let target = profile.runtime_json();
    let tmp_name = format!("runtime.json.tmp.{}", Uuid::new_v4().simple());
    let tmp_path = profile.dir().join(tmp_name);
    let payload = serde_json::to_vec_pretty(info).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to serialize runtime info: {e}"),
        )
    })?;

    if let Err(err) = write_temp_file(&tmp_path, &payload) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, &target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(RpcError::new(
            ErrorCode::Internal,
            format!(
                "failed to rename {} to {}: {err}",
                tmp_path.display(),
                target.display()
            ),
        ));
    }

    Ok(())
}

fn write_temp_file(path: &Path, payload: &[u8]) -> Result<(), RpcError> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(path).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to create temp runtime file {}: {e}", path.display()),
        )
    })?;

    file.write_all(payload).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to write temp runtime file {}: {e}", path.display()),
        )
    })?;

    file.sync_all().map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("failed to sync temp runtime file {}: {e}", path.display()),
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(|e| {
            RpcError::new(
                ErrorCode::Internal,
                format!("failed to chmod {}: {e}", path.display()),
            )
        })?;
    }

    Ok(())
}

/// Removes `runtime.json` if present.
pub fn remove(profile: &Profile) -> Result<(), RpcError> {
    match fs::remove_file(profile.runtime_json()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(RpcError::new(
            ErrorCode::Internal,
            format!("failed to remove {}: {e}", profile.runtime_json().display()),
        )),
    }
}

/// Reads `runtime.json` only if the profile lock is actively held by a live runtime.
///
/// Returns [`ErrorCode::NotRunning`] with message `"sorcar is not running"` when
/// `runtime.json` is absent or when nobody holds `runtime.lock`.
pub fn read_live(profile: &Profile) -> Result<RuntimeInfo, RpcError> {
    let runtime_path = profile.runtime_json();
    if !runtime_path.exists() {
        return Err(RpcError::new(
            ErrorCode::NotRunning,
            "sorcar is not running",
        ));
    }

    let lock_path = profile.lock_path();
    let lock_file = match OpenOptions::new().read(true).write(true).open(&lock_path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(RpcError::new(
                ErrorCode::NotRunning,
                "sorcar is not running",
            ));
        }
        Err(e) => {
            return Err(RpcError::new(
                ErrorCode::Internal,
                format!("failed to open {}: {e}", lock_path.display()),
            ));
        }
    };

    match lock_file.try_lock() {
        Ok(()) => {
            // Lock is unheld: stale discovery file from a dead runtime. Release immediately.
            drop(lock_file);
            Err(RpcError::new(
                ErrorCode::NotRunning,
                "sorcar is not running",
            ))
        }
        Err(TryLockError::WouldBlock) => {
            // Lock is held by a live runtime.
            read_raw(profile)?
                .ok_or_else(|| RpcError::new(ErrorCode::NotRunning, "sorcar is not running"))
        }
        Err(TryLockError::Error(e)) => Err(RpcError::new(
            ErrorCode::Internal,
            format!("failed to probe runtime lock {}: {e}", lock_path.display()),
        )),
    }
}

/// Best-effort read and parse of `runtime.json` without verifying liveness.
pub(crate) fn read_raw(profile: &Profile) -> Result<Option<RuntimeInfo>, RpcError> {
    let path = profile.runtime_json();
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(RpcError::new(
                ErrorCode::Internal,
                format!("failed to read {}: {e}", path.display()),
            ));
        }
    };
    let info: RuntimeInfo = serde_json::from_slice(&bytes).map_err(|e| {
        RpcError::new(
            ErrorCode::Internal,
            format!("invalid JSON in {}: {e}", path.display()),
        )
    })?;
    Ok(Some(info))
}
