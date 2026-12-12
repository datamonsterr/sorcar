//! Process helpers shared by the xtask subcommands.

use std::path::Path;
use std::process::{Command, Stdio};

/// Variables that point git at a repository other than the one in its working directory. Git
/// exports several of them to hooks, so the gate run from `pre-push` would otherwise hand them
/// to every test, and a test's temp-repo `git` would write into this repository.
pub(crate) const GIT_REPO_ENV_VARS: [&str; 9] = [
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

/// A command for `program` with [`GIT_REPO_ENV_VARS`] removed. Every child xtask starts
/// (cargo, git, systemctl, ...) is built here.
pub(crate) fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    for var in GIT_REPO_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd
}

/// Runs `cargo <args>` in `root`, streaming output. Errors if it fails to start or exits non-zero.
pub(crate) fn cargo(root: &Path, args: &[&str]) -> Result<(), String> {
    eprintln!("$ cargo {}", args.join(" "));
    let status = command(cargo_bin())
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("cannot run cargo {}: {e}", args.join(" ")))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`cargo {}` failed ({status})", args.join(" ")))
    }
}

/// Runs `cargo <args>` in `root` and returns its stdout. Stderr is passed through.
pub(crate) fn cargo_output(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = command(cargo_bin())
        .args(args)
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cannot run cargo {}: {e}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "`cargo {}` failed ({})",
            args.join(" "),
            output.status
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("non-UTF-8 output from cargo: {e}"))
}

/// True when `cargo <subcommand> --version` runs successfully, i.e. the plugin is installed.
pub(crate) fn cargo_has(subcommand: &str) -> bool {
    command(cargo_bin())
        .args([subcommand, "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// True when `rustup` reports `target` as installed for the active toolchain.
pub(crate) fn rust_target_installed(target: &str) -> bool {
    command("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .is_ok_and(|o| {
            o.status.success()
                && String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .any(|l| l.trim() == target)
        })
}

/// True when `program` is found in a `PATH` directory.
pub(crate) fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path)
            .any(|dir| dir.join(program).is_file() || dir.join(format!("{program}.exe")).is_file())
    })
}

/// True when running under CI (GitHub Actions sets `CI=true`).
pub(crate) fn in_ci() -> bool {
    std::env::var("CI").is_ok_and(|v| !v.is_empty() && v != "false" && v != "0")
}

fn cargo_bin() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn children_do_not_inherit_git_repo_variables() {
        let cmd = command("git");
        let removed: Vec<_> = cmd
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for var in GIT_REPO_ENV_VARS {
            assert!(removed.iter().any(|r| r == var), "{var} is not removed");
        }
    }
}
