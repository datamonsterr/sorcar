//! Process helpers shared by the xtask subcommands.

use std::path::{Path, PathBuf};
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

/// Runs the test command with an empty HOME and hostile Git repository variables, then proves
/// that the decoy repository's HEAD, index, and local config were not changed.
pub(crate) fn cargo_test_hermetic(root: &Path, args: &[&str]) -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|e| format!("cannot create hermetic test home: {e}"))?;
    let home = temp.path().join("home");
    let decoy = temp.path().join("decoy");
    std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&decoy).map_err(|e| e.to_string())?;
    let empty_global = home.join(".gitconfig");
    std::fs::write(&empty_global, "").map_err(|e| e.to_string())?;
    git_clean(&decoy, &["init", "--quiet"], &empty_global)?;
    std::fs::write(decoy.join("sentinel"), "decoy\n").map_err(|e| e.to_string())?;
    git_clean(&decoy, &["add", "sentinel"], &empty_global)?;
    git_clean(
        &decoy,
        &[
            "-c",
            "user.name=Hermetic Test",
            "-c",
            "user.email=hermetic@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "baseline",
        ],
        &empty_global,
    )?;
    let head_before = git_clean(&decoy, &["rev-parse", "HEAD"], &empty_global)?;
    let config_path = decoy.join(".git/config");
    let index_path = decoy.join(".git/index");
    let config_before = std::fs::read(&config_path).map_err(|e| e.to_string())?;
    let index_before = std::fs::read(&index_path).map_err(|e| e.to_string())?;

    let git_dir = decoy.join(".git");
    prebuild_so_test_bins(root, &home, &empty_global, &git_dir, &decoy, &index_path)?;

    let original_home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let cargo_home = std::env::var_os("CARGO_HOME").or_else(|| {
        original_home
            .as_ref()
            .map(|h| std::path::PathBuf::from(h).join(".cargo").into_os_string())
    });
    let rustup_home = std::env::var_os("RUSTUP_HOME").or_else(|| {
        original_home
            .as_ref()
            .map(|h| std::path::PathBuf::from(h).join(".rustup").into_os_string())
    });
    eprintln!(
        "$ cargo {} (empty HOME, hostile Git environment)",
        args.join(" ")
    );
    let mut command = Command::new(cargo_bin());
    command
        .args(args)
        .current_dir(root)
        .env("HOME", &home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty_global)
        .env("GIT_DIR", &git_dir)
        .env("GIT_WORK_TREE", &decoy)
        .env("GIT_INDEX_FILE", &index_path);
    if let Some(path) = cargo_home {
        command.env("CARGO_HOME", path);
    }
    if let Some(path) = rustup_home {
        command.env("RUSTUP_HOME", path);
    }
    let status = command
        .status()
        .map_err(|e| format!("cannot run cargo {}: {e}", args.join(" ")))?;

    let head_after = git_clean(&decoy, &["rev-parse", "HEAD"], &empty_global)?;
    let config_after = std::fs::read(&config_path).map_err(|e| e.to_string())?;
    let index_after = std::fs::read(&index_path).map_err(|e| e.to_string())?;
    if head_before.is_empty()
        || head_after != head_before
        || config_after != config_before
        || index_after != index_before
    {
        return Err("QUAL-041: tests changed the decoy repository HEAD, index, or config under inherited Git environment".into());
    }
    if status.success() {
        Ok(())
    } else {
        Err(format!("`cargo {}` failed ({status})", args.join(" ")))
    }
}

fn git_clean(cwd: &Path, args: &[&str], empty_global: &Path) -> Result<String, String> {
    let output = command("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", empty_global)
        .output()
        .map_err(|e| format!("cannot run git {args:?}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// SO helper binaries are built on first use by integration tests. Build and stamp them before
/// nextest starts its per-test timers so cold CI caches cannot strand unrelated tests on the
/// cross-process build lock.
fn prebuild_so_test_bins(
    root: &Path,
    home: &Path,
    empty_global: &Path,
    git_dir: &Path,
    decoy: &Path,
    index: &Path,
) -> Result<(), String> {
    let original_home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let cargo_home = std::env::var_os("CARGO_HOME").or_else(|| {
        original_home
            .as_ref()
            .map(|home| std::path::PathBuf::from(home).join(".cargo").into_os_string())
    });
    let rustup_home = std::env::var_os("RUSTUP_HOME").or_else(|| {
        original_home
            .as_ref()
            .map(|home| std::path::PathBuf::from(home).join(".rustup").into_os_string())
    });
    let mut metadata_command = command(cargo_bin());
    metadata_command
        .args(["metadata", "--format-version", "1"])
        .current_dir(root)
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", empty_global)
        .env("GIT_DIR", git_dir)
        .env("GIT_WORK_TREE", decoy)
        .env("GIT_INDEX_FILE", index);
    if let Some(home) = &cargo_home {
        metadata_command.env("CARGO_HOME", home);
    }
    if let Some(home) = &rustup_home {
        metadata_command.env("RUSTUP_HOME", home);
    }
    let metadata = metadata_command
        .output()
        .map_err(|e| format!("cannot inspect workspace metadata: {e}"))?;
    if !metadata.status.success() {
        return Err(format!("cargo metadata failed: {}", String::from_utf8_lossy(&metadata.stderr)));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout)
        .map_err(|e| format!("cannot parse workspace metadata: {e}"))?;
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .or_else(|| metadata["target_directory"].as_str().map(PathBuf::from))
        .ok_or_else(|| "workspace metadata omitted target_directory".to_string())?;
    let manifest = metadata["packages"]
        .as_array()
        .and_then(|packages| packages.iter().find(|package| package["name"] == "so-supervisor"))
        .and_then(|package| package["manifest_path"].as_str())
        .ok_or_else(|| "SO supervisor manifest not found in workspace metadata".to_string())?;
    let so_root = Path::new(manifest)
        .ancestors()
        .nth(3)
        .ok_or_else(|| "SO supervisor manifest has no workspace root".to_string())?;
    let support = target_dir.join("so-test-support");
    std::fs::create_dir_all(&support).map_err(|e| e.to_string())?;

    for (package, bin, features) in [
        ("so-harness", "fake-harness", Some("test-support")),
        ("so", "so", None),
    ] {
        let manifest = so_root.join("crates").join(package).join("Cargo.toml");
        let mut build = command(cargo_bin());
        build
            .args(["build", "--manifest-path"])
            .arg(&manifest)
            .args(["--bin", bin, "--message-format=json", "--target-dir"])
            .arg(&support)
            .current_dir(root)
            .env("HOME", home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", empty_global)
            .env("GIT_DIR", git_dir)
            .env("GIT_WORK_TREE", decoy)
            .env("GIT_INDEX_FILE", index);
        if let Some(home) = &cargo_home {
            build.env("CARGO_HOME", home);
        }
        if let Some(home) = &rustup_home {
            build.env("RUSTUP_HOME", home);
        }
        if let Some(features) = features {
            build.args(["--features", features]);
        }
        let output = build
            .output()
            .map_err(|e| format!("cannot build SO fixture {bin}: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "prebuilding SO fixture {bin} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let reported_executable = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .find(|message| {
                message["reason"] == "compiler-artifact"
                    && message["target"]["name"] == bin
            })
            .and_then(|message| message["executable"].as_str().map(PathBuf::from));
        let executable_name = if cfg!(windows) {
            format!("{bin}.exe")
        } else {
            bin.to_string()
        };
        let fallback_dir = std::env::var_os("CARGO_BUILD_TARGET")
            .map(|target| support.join(target).join("debug"))
            .unwrap_or_else(|| support.join("debug"));
        let executable = reported_executable.unwrap_or_else(|| fallback_dir.join(executable_name));
        if !executable.is_file() {
            return Err(format!(
                "cargo build for {bin} produced no executable at {}",
                executable.display()
            ));
        }
        let stamp = match features {
            Some(features) => support.join(format!("{bin}-{features}.stamp")),
            None => support.join(format!("{bin}.stamp")),
        };
        std::fs::write(stamp, format!("{}\n", executable.display()))
            .map_err(|e| format!("cannot stamp SO fixture {bin}: {e}"))?;
    }
    Ok(())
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
