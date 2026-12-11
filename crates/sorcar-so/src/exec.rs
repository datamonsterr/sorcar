//! Launching an agent through `so exec <account> -- <args>` (TERM-014).
//!
//! `so exec` records an interactive session against the account (so SO counts it in the
//! account's `active_runs`), sets the account's credential environment (for example
//! `CODEX_HOME`) and replaces itself with the harness binary.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The argv `[so_exe, "exec", account, "--", args...]`.
pub fn exec_argv(so_exe: &Path, account: &str, args: &[String]) -> Vec<String> {
    let mut argv = vec![
        so_exe.to_string_lossy().into_owned(),
        "exec".to_string(),
        account.to_string(),
        "--".to_string(),
    ];
    argv.extend(args.iter().cloned());
    argv
}

/// A process a terminal can run to start an agent under an SO account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLaunch {
    /// The program to run (the `so` executable).
    pub program: PathBuf,
    /// Its arguments: `exec <account> -- <agent args>`.
    pub args: Vec<String>,
    /// Working directory for the process, if any.
    pub cwd: Option<PathBuf>,
}

impl AccountLaunch {
    /// Launch of `agent_args` (the harness command line, e.g. `["--flag"]`) under `account`.
    pub fn new(so_exe: &Path, account: &str, agent_args: &[String]) -> Self {
        let mut argv = exec_argv(so_exe, account, agent_args);
        argv.remove(0);
        Self {
            program: so_exe.to_path_buf(),
            args: argv,
            cwd: None,
        }
    }

    /// Runs the process in `cwd`.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// The full argv including the program.
    pub fn argv(&self) -> Vec<String> {
        let mut argv = vec![self.program.to_string_lossy().into_owned()];
        argv.extend(self.args.iter().cloned());
        argv
    }

    /// A [`Command`] for `std::process` based launchers.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args);
        if let Some(cwd) = &self.cwd {
            cmd.current_dir(cwd);
        }
        cmd
    }
}
