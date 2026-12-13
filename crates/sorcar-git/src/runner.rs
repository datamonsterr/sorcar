//! The single place that spawns `git`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use sorcar_core::{CoreError, ErrorCode};

/// Variables that point git at a repository other than the one in its working directory.
/// Git exports several of them to hooks, so a test or tool started from a hook (the pre-push
/// gate) would otherwise read and write the outer repository instead of its own temp repo.
pub const REPO_ENV_VARS: [&str; 9] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_PREFIX",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
];

/// A `git` command with [`REPO_ENV_VARS`] removed, so it acts on the repository found from its
/// working directory. Every `git` spawn in sorcar, tests included, starts here.
pub fn git_command() -> Command {
    let mut cmd = Command::new("git");
    for var in REPO_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd
}

/// A failed git invocation.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// `git` could not be started.
    #[error("could not run git: {0}")]
    Spawn(#[from] std::io::Error),
    /// `git` exited non-zero.
    #[error("git {args} failed ({code:?}): {stderr}")]
    Failed {
        /// Arguments, space-joined, for diagnostics.
        args: String,
        /// Exit code, if any.
        code: Option<i32>,
        /// Trimmed stderr (falls back to stdout when stderr is empty).
        stderr: String,
    },
}

impl GitError {
    /// Stderr of a failed command, empty for spawn failures.
    pub fn stderr(&self) -> &str {
        match self {
            Self::Failed { stderr, .. } => stderr,
            Self::Spawn(_) => "",
        }
    }
}

impl From<GitError> for CoreError {
    fn from(e: GitError) -> Self {
        CoreError::new(ErrorCode::Git, e.to_string())
    }
}

/// Runs git commands in one working directory.
#[derive(Debug, Clone)]
pub struct Git {
    cwd: PathBuf,
}

impl Git {
    /// A runner whose commands run in `cwd`.
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self { cwd: cwd.into() }
    }

    /// The working directory.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    fn command<I, S>(&self, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        #[cfg(test)]
        let mut cmd = crate::test_repo::hermetic_git();
        #[cfg(not(test))]
        let mut cmd = git_command();
        cmd.current_dir(&self.cwd)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("LC_ALL", "C")
            .stdin(Stdio::null());
        cmd
    }

    /// Runs git and returns the raw output whatever the exit status.
    pub fn output<I, S>(&self, args: I) -> Result<Output, GitError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Ok(self.command(args).output()?)
    }

    /// Runs git, failing on a non-zero exit; returns stdout bytes.
    pub fn run_bytes<I, S>(&self, args: I) -> Result<Vec<u8>, GitError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let args: Vec<_> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
        let out = self.output(&args)?;
        if out.status.success() {
            return Ok(out.stdout);
        }
        let mut stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if stderr.is_empty() {
            stderr = String::from_utf8_lossy(&out.stdout).trim().to_string();
        }
        Err(GitError::Failed {
            args: args
                .iter()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
            code: out.status.code(),
            stderr,
        })
    }

    /// Runs git, failing on a non-zero exit; returns stdout as (lossy) UTF-8.
    pub fn run<I, S>(&self, args: I) -> Result<String, GitError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Ok(String::from_utf8_lossy(&self.run_bytes(args)?).into_owned())
    }

    /// Like [`Git::run`] but trims trailing whitespace (for single-value queries).
    pub fn run_trimmed<I, S>(&self, args: I) -> Result<String, GitError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Ok(self.run(args)?.trim_end().to_string())
    }

    /// Runs git with `stdin` piped from `input`; fails on non-zero exit.
    pub fn run_with_stdin<I, S>(&self, args: I, input: &[u8]) -> Result<Vec<u8>, GitError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        use std::io::Write;
        let args: Vec<_> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
        let mut child = self
            .command(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        // Write stdin on a thread so a child that produces lots of output (or exits early,
        // like a rejecting hook) can never deadlock us; a broken pipe just means git stopped
        // reading, and its exit status reports the real failure.
        let writer = child.stdin.take().map(|mut stdin| {
            let input = input.to_vec();
            std::thread::spawn(move || match stdin.write_all(&input) {
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                other => other,
            })
        });
        let out = child.wait_with_output()?;
        if let Some(handle) = writer {
            handle
                .join()
                .map_err(|_| std::io::Error::other("stdin writer thread panicked"))??;
        }
        if out.status.success() {
            return Ok(out.stdout);
        }
        Err(GitError::Failed {
            args: args
                .iter()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::test_repo::TestRepo;

    #[test]
    fn stdin_larger_than_a_pipe_buffer_is_not_a_deadlock_or_broken_pipe() {
        let r = TestRepo::with_commit();
        let big = vec![b'x'; 4 << 20];
        let out = r
            .runner()
            .run_with_stdin(["hash-object", "--stdin"], &big)
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out).trim().len(), 40);
        // A command that never reads stdin and fails: the git error wins, not BrokenPipe.
        let err = r
            .runner()
            .run_with_stdin(["rev-parse", "--verify", "nope"], &big)
            .unwrap_err();
        assert!(matches!(err, crate::GitError::Failed { .. }), "{err:?}");
    }
}
