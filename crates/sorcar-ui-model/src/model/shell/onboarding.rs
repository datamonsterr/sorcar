//! First-run SO and account guidance.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
/// Onboarding panel content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnboardingModel {
    /// Panel heading.
    pub title: String,
    /// Explanation of the missing setup requirement.
    pub body: String,
    /// Actions offered in the panel.
    pub actions: Vec<String>,
    so_on_path: bool,
    signed_in_accounts: usize,
}
impl OnboardingModel {
    /// Builds the panel for SO and account availability.
    pub fn new(so_on_path: bool, signed_in_accounts: usize) -> Self {
        let (title, body, actions): (&str, &str, Vec<String>) = if !so_on_path {
            (
                "Install SO",
                "Install the SO command line tool to use chat and orchestration.",
                vec!["Install SO".into()],
            )
        } else if signed_in_accounts == 0 {
            (
                "Connect an account",
                "Import existing account configuration or add an account to get started.",
                vec!["Import scan".into(), "Add account".into()],
            )
        } else {
            (
                "Ready",
                "Your accounts are ready.",
                vec!["Open chat".into()],
            )
        };
        Self {
            title: title.into(),
            body: body.into(),
            actions,
            so_on_path,
            signed_in_accounts,
        }
    }
    /// Returns why chat and orchestration actions are unavailable.
    pub fn disabled_reason(&self) -> Option<&'static str> {
        if !self.so_on_path {
            Some("SO is not installed or is not on PATH")
        } else if self.signed_in_accounts == 0 {
            Some("Add a signed-in account to use chat or orchestration")
        } else {
            None
        }
    }
}
/// Searches PATH for `so` (or `so.exe` on Windows).
pub fn probe_so_binary(path_env: &OsStr) -> Option<PathBuf> {
    let name = if cfg!(windows) { "so.exe" } else { "so" };
    std::env::split_paths(path_env)
        .map(|p| p.join(name))
        .find(|p| is_executable(p))
}
#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}
/// Windows has no executable bit: `so.exe` is runnable when it is a file.
#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}
