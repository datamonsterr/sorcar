//! Temporary repositories for tests. Config is pinned so tests behave the same on Linux, macOS
//! and Windows (no autocrlf, fixed identity, `main` as the initial branch).

use std::process::Command;

const NAME: &str = "Sorcar Test";
const EMAIL: &str = "test@sorcar.invalid";
// Git for Windows also recognizes this path as the null device.
const NULL_DEVICE: &str = "/dev/null";

/// A Git command for tests with repository overrides, ambient config and identity masked.
pub fn hermetic_git() -> Command {
    let mut cmd = crate::runner::git_command();
    cmd.env_remove("GIT_TEMPLATE_DIR")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", NULL_DEVICE)
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", "core.attributesFile")
        .env("GIT_CONFIG_VALUE_0", NULL_DEVICE)
        .env("GIT_CONFIG_KEY_1", "core.excludesFile")
        .env("GIT_CONFIG_VALUE_1", NULL_DEVICE)
        .env("GIT_AUTHOR_NAME", NAME)
        .env("GIT_AUTHOR_EMAIL", EMAIL)
        .env("GIT_COMMITTER_NAME", NAME)
        .env("GIT_COMMITTER_EMAIL", EMAIL);
    cmd
}

/// Runs a fake harness shell step with the same Git environment as [`hermetic_git`].
#[cfg(unix)]
pub fn hermetic_git_shell(command: &str) -> String {
    let cmd = hermetic_git();
    let mut script = String::from("git() (\n");
    for (key, value) in cmd.get_envs() {
        let key = key.to_string_lossy();
        match value {
            Some(value) => {
                let value = value.to_string_lossy().replace('\'', "'\\''");
                script.push_str(&format!("export {key}='{value}'\n"));
            }
            None => script.push_str(&format!("unset {key}\n")),
        }
    }
    script.push_str("command git \"$@\"\n)\n");
    script.push_str(command);
    script
}

#[cfg(test)]
use std::path::{Path, PathBuf};

#[cfg(test)]
use crate::Git;

/// A throwaway repository; deleted on drop.
#[cfg(test)]
pub(crate) struct TestRepo {
    /// Owns the temp directory.
    pub dir: tempfile::TempDir,
    /// Path of the repository (inside `dir`, under `repo/`).
    pub path: PathBuf,
}

#[cfg(test)]
impl TestRepo {
    /// `git init -b main` with pinned config and no commits.
    pub(crate) fn empty() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        // Canonicalise so paths compare equal to what git prints (macOS /private, Windows 8.3).
        let root = dunce(dir.path());
        let path = root.join("repo");
        std::fs::create_dir_all(&path).expect("mkdir");
        let repo = Self { dir, path };
        repo.git(&["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", NAME),
            ("user.email", EMAIL),
            ("core.autocrlf", "false"),
            ("core.safecrlf", "false"),
            ("commit.gpgsign", "false"),
            ("tag.gpgsign", "false"),
            ("core.quotepath", "false"),
        ] {
            repo.git(&["config", k, v]);
        }
        repo
    }

    /// A repository with one commit containing `README.md`.
    pub(crate) fn with_commit() -> Self {
        let repo = Self::empty();
        repo.write("README.md", "hello\n");
        repo.git(&["add", "README.md"]);
        repo.git(&["commit", "-q", "-m", "init"]);
        repo
    }

    /// A runner rooted at the repository.
    pub(crate) fn runner(&self) -> Git {
        Git::new(&self.path)
    }

    /// Runs git in the repository, panicking on failure; returns trimmed stdout.
    pub(crate) fn git(&self, args: &[&str]) -> String {
        self.runner().run_trimmed(args).expect("git")
    }

    /// Writes a file relative to the repository root, creating parent folders.
    pub(crate) fn write(&self, rel: &str, contents: &str) {
        let p = self.path.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).expect("mkdir");
        }
        std::fs::write(p, contents).expect("write");
    }

    /// Reads a file relative to the repository root.
    pub(crate) fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path.join(rel)).expect("read")
    }

    /// Stages everything and commits with `msg`; returns the new HEAD sha.
    pub(crate) fn commit_all(&self, msg: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", msg]);
        self.git(&["rev-parse", "HEAD"])
    }
}

/// Canonical path without the Windows `\\?\` prefix.
#[cfg(test)]
pub(crate) fn dunce(p: &Path) -> PathBuf {
    let c = std::fs::canonicalize(p).expect("canonicalize");
    let s = c.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_repo_has_a_commit() {
        let r = TestRepo::with_commit();
        assert_eq!(r.git(&["rev-list", "--count", "HEAD"]), "1");
    }
}
