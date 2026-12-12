//! New-account names (ACCT-002) and agent CLI detection (ACCT-012).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use so_core::Harness;

/// The rule SO enforces for account names.
pub const NAME_RULE: &str = "^[a-z][a-z0-9-]{1,31}$";

/// Highest `n` tried for `<harness>-<n>`, as SO does.
const MAX_NUMBERED: u32 = 999;

/// Checks an account name with SO's own rule (`so_core::validate_account_name`): the shape
/// [`NAME_RULE`] and not a reserved name that would shadow a binary (`claude`, `codex`, `agy`,
/// `opencode`, `so`, `superorchestrator`). The error cites the rule.
pub fn check_account_name(name: &str) -> Result<(), String> {
    so_core::validate_account_name(name).map_err(|e| e.to_string())
}

/// Executable file names a command `name` may have in a PATH directory on this platform.
fn candidates(name: &str) -> Vec<String> {
    if cfg!(windows) {
        ["", ".exe", ".cmd", ".bat"]
            .iter()
            .map(|ext| format!("{name}{ext}"))
            .collect()
    } else {
        vec![name.to_string()]
    }
}

/// True when `name` already exists as a command in a PATH directory (the new account's wrapper
/// would shadow it). Mirrors SO's `ensure_no_shadow`: empty PATH entries are ignored. `exists`
/// decides whether a path is an executable file.
pub fn shadows_command(name: &str, path_var: &OsStr, exists: &dyn Fn(&Path) -> bool) -> bool {
    std::env::split_paths(path_var)
        .filter(|dir| !dir.as_os_str().is_empty())
        .any(|dir| candidates(name).iter().any(|c| exists(&dir.join(c))))
}

/// The lowest free `<harness>-<n>` (n from 1): a name is skipped when an account with that
/// name exists, when it is invalid, or when `shadows` says it would shadow a command.
pub fn next_account_name(
    harness: Harness,
    existing: &[&str],
    shadows: &dyn Fn(&str) -> bool,
) -> Option<String> {
    (1..=MAX_NUMBERED)
        .map(|n| format!("{harness}-{n}"))
        .find(|name| {
            !existing.contains(&name.as_str()) && check_account_name(name).is_ok() && !shadows(name)
        })
}

/// Whether an agent CLI is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliStatus {
    /// Found.
    Installed,
    /// Not found.
    Missing,
}

/// Result of looking for an agent CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliProbe {
    /// Installed or missing.
    pub status: CliStatus,
    /// Where it was found.
    pub path: Option<PathBuf>,
    /// Show a warning: only an explicitly configured path that does not exist warns. A bare
    /// name that is simply not on PATH is an agent this host does not have, not a failure.
    pub warn: bool,
}

/// Finds an agent CLI the way Orca's `readAgentCliVersion` does before it runs
/// `--version`. A configured command (`configured`, else the harness `binary`) that is a path
/// is installed when the file exists, and warns when it does not. A bare name is searched in
/// `path_var`; an empty PATH entry means `cwd` and a relative entry is resolved under `cwd`.
/// `exists` is the only file-system access, so callers (and tests) inject it.
pub fn detect_cli(
    binary: &str,
    configured: Option<&str>,
    path_var: &OsStr,
    cwd: &Path,
    exists: &dyn Fn(&Path) -> bool,
) -> CliProbe {
    let command = configured
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .unwrap_or(binary);
    let p = Path::new(command);
    let explicit = p.is_absolute() || command.contains('/') || command.contains('\\');
    if explicit {
        let full = if p.is_absolute() {
            p.to_path_buf()
        } else {
            cwd.join(p)
        };
        let found = exists(&full);
        return CliProbe {
            status: if found {
                CliStatus::Installed
            } else {
                CliStatus::Missing
            },
            path: found.then_some(full),
            warn: !found,
        };
    }
    // An empty PATH entry means the cwd.
    for dir in std::env::split_paths(path_var) {
        let dir = if dir.as_os_str().is_empty() {
            cwd.to_path_buf()
        } else if dir.is_absolute() {
            dir
        } else {
            cwd.join(dir)
        };
        for c in candidates(command) {
            let full = dir.join(c);
            if exists(&full) {
                return CliProbe {
                    status: CliStatus::Installed,
                    path: Some(full),
                    warn: false,
                };
            }
        }
    }
    CliProbe {
        status: CliStatus::Missing,
        path: None,
        warn: false,
    }
}
