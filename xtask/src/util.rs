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
pub(crate) fn cargo_test_hermetic(
    root: &Path,
    args: &[&str],
    prebuild_so_fixtures: bool,
) -> Result<(), String> {
    let sandbox = TestSandbox::new()?;
    let head_before = sandbox.prepare_decoy()?;
    precompile_test_binaries(root, args, &sandbox)?;
    #[cfg(unix)]
    if prebuild_so_fixtures {
        prebuild_so_test_bins(root, &sandbox)?;
    }
    #[cfg(not(unix))]
    let _ = prebuild_so_fixtures;

    eprintln!(
        "$ cargo {} (empty HOME, hostile Git environment)",
        args.join(" ")
    );
    let mut command = Command::new(cargo_bin());
    sandbox.configure(&mut command);
    command.args(args).current_dir(root);
    let status = command
        .status()
        .map_err(|e| format!("cannot run cargo {}: {e}", args.join(" ")))?;

    sandbox.verify_decoy(&head_before)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`cargo {}` failed ({status})", args.join(" ")))
    }
}

struct TestSandbox {
    _temp: tempfile::TempDir,
    home: PathBuf,
    decoy: PathBuf,
    empty_global: PathBuf,
    git_dir: PathBuf,
    index: PathBuf,
    config: PathBuf,
    cargo_home: Option<std::ffi::OsString>,
    rustup_home: Option<std::ffi::OsString>,
}

struct DecoySnapshot {
    head: String,
    config: Vec<u8>,
    index: Vec<u8>,
}

impl TestSandbox {
    fn new() -> Result<Self, String> {
        let temp =
            tempfile::tempdir().map_err(|e| format!("cannot create hermetic test home: {e}"))?;
        let home = temp.path().join("home");
        let decoy = temp.path().join("decoy");
        std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&decoy).map_err(|e| e.to_string())?;
        let empty_global = home.join(".gitconfig");
        std::fs::write(&empty_global, "").map_err(|e| e.to_string())?;
        let original_home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        let cargo_home = std::env::var_os("CARGO_HOME").or_else(|| {
            original_home
                .as_ref()
                .map(|h| PathBuf::from(h).join(".cargo").into_os_string())
        });
        let rustup_home = std::env::var_os("RUSTUP_HOME").or_else(|| {
            original_home
                .as_ref()
                .map(|h| PathBuf::from(h).join(".rustup").into_os_string())
        });
        Ok(Self {
            _temp: temp,
            home,
            git_dir: decoy.join(".git"),
            index: decoy.join(".git/index"),
            config: decoy.join(".git/config"),
            empty_global,
            decoy,
            cargo_home,
            rustup_home,
        })
    }

    fn configure(&self, command: &mut Command) {
        command
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.empty_global)
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", &self.decoy)
            .env("GIT_INDEX_FILE", &self.index);
        if let Some(home) = &self.cargo_home {
            command.env("CARGO_HOME", home);
        }
        if let Some(home) = &self.rustup_home {
            command.env("RUSTUP_HOME", home);
        }
    }

    fn prepare_decoy(&self) -> Result<DecoySnapshot, String> {
        git_clean(&self.decoy, &["init", "--quiet"], &self.empty_global)?;
        std::fs::write(self.decoy.join("sentinel"), "decoy\n").map_err(|e| e.to_string())?;
        git_clean(&self.decoy, &["add", "sentinel"], &self.empty_global)?;
        git_clean(
            &self.decoy,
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
            &self.empty_global,
        )?;
        Ok(DecoySnapshot {
            head: git_clean(&self.decoy, &["rev-parse", "HEAD"], &self.empty_global)?,
            config: std::fs::read(&self.config).map_err(|e| e.to_string())?,
            index: std::fs::read(&self.index).map_err(|e| e.to_string())?,
        })
    }

    fn verify_decoy(&self, expected: &DecoySnapshot) -> Result<(), String> {
        let head = git_clean(&self.decoy, &["rev-parse", "HEAD"], &self.empty_global)?;
        if expected.head.is_empty()
            || head != expected.head
            || std::fs::read(&self.config).map_err(|e| e.to_string())? != expected.config
            || std::fs::read(&self.index).map_err(|e| e.to_string())? != expected.index
        {
            return Err("QUAL-041: tests changed the decoy repository HEAD, index, or config under inherited Git environment".into());
        }
        Ok(())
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
fn precompile_test_binaries(
    root: &Path,
    args: &[&str],
    sandbox: &TestSandbox,
) -> Result<(), String> {
    let compile_args = cargo_test_no_run_args(args);
    let mut compile = command(cargo_bin());
    sandbox.configure(&mut compile);
    compile.args(&compile_args).current_dir(root);
    let status = compile
        .status()
        .map_err(|e| format!("cannot precompile test binaries: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "cargo {} failed ({status})",
            compile_args.join(" ")
        ))
    }
}

fn cargo_test_no_run_args(args: &[&str]) -> Vec<String> {
    let mut compile = vec!["test".to_string(), "--no-run".to_string()];
    let mut index = if args.first() == Some(&"nextest") {
        2
    } else {
        1
    };
    while index < args.len() {
        match args[index] {
            "--workspace" | "--locked" | "--lib" | "--bins" => {
                compile.push(args[index].to_string());
            }
            "-p" if index + 1 < args.len() => {
                compile.push("-p".to_string());
                compile.push(args[index + 1].to_string());
                index += 1;
            }
            _ => {}
        }
        index += 1;
    }
    compile
}

#[cfg(unix)]
fn prebuild_so_test_bins(root: &Path, sandbox: &TestSandbox) -> Result<(), String> {
    let (target_dir, so_root) = so_workspace_layout(root, sandbox)?;
    let support = target_dir.join("so-test-support");
    std::fs::create_dir_all(&support).map_err(|e| e.to_string())?;
    for (package, bin, features) in [
        ("so-harness", "fake-harness", Some("test-support")),
        ("so-harness", "fake-codex", Some("test-support")),
        ("so", "so", None),
    ] {
        build_so_test_bin(root, sandbox, &so_root, &support, package, bin, features)?;
    }
    Ok(())
}

#[cfg(unix)]
fn so_workspace_layout(root: &Path, sandbox: &TestSandbox) -> Result<(PathBuf, PathBuf), String> {
    let mut metadata_command = command(cargo_bin());
    sandbox.configure(&mut metadata_command);
    metadata_command
        .args(["metadata", "--format-version", "1"])
        .current_dir(root);
    let metadata = metadata_command
        .output()
        .map_err(|e| format!("cannot inspect workspace metadata: {e}"))?;
    if !metadata.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&metadata.stderr)
        ));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout)
        .map_err(|e| format!("cannot parse workspace metadata: {e}"))?;
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .or_else(|| metadata["target_directory"].as_str().map(PathBuf::from))
        .ok_or_else(|| "workspace metadata omitted target_directory".to_string())?;
    let manifest = metadata["packages"]
        .as_array()
        .and_then(|packages| {
            packages
                .iter()
                .find(|package| package["name"] == "so-supervisor")
        })
        .and_then(|package| package["manifest_path"].as_str())
        .ok_or_else(|| "SO supervisor manifest not found in workspace metadata".to_string())?;
    let so_root = Path::new(manifest)
        .ancestors()
        .nth(3)
        .ok_or_else(|| "SO supervisor manifest has no workspace root".to_string())?;
    Ok((target_dir, so_root.to_path_buf()))
}

#[cfg(unix)]
fn build_so_test_bin(
    root: &Path,
    sandbox: &TestSandbox,
    so_root: &Path,
    support: &Path,
    package: &str,
    bin: &str,
    features: Option<&str>,
) -> Result<(), String> {
    let manifest = so_root.join("crates").join(package).join("Cargo.toml");
    let mut build = command(cargo_bin());
    sandbox.configure(&mut build);
    build
        .args(["build", "--manifest-path"])
        .arg(&manifest)
        .args(["--bin", bin, "--message-format=json", "--target-dir"])
        .arg(support)
        .current_dir(root);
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
    let reported_executable = artifact_executable(&output.stdout, bin)
        .unwrap_or_else(|| fallback_so_executable(support, bin));
    if !reported_executable.is_file() {
        return Err(format!(
            "cargo build for {bin} produced no executable at {}",
            reported_executable.display()
        ));
    }
    let stamp = match features {
        Some(features) => support.join(format!("{bin}-{features}.stamp")),
        None => support.join(format!("{bin}.stamp")),
    };
    std::fs::write(stamp, format!("{}\n", reported_executable.display()))
        .map_err(|e| format!("cannot stamp SO fixture {bin}: {e}"))?;
    Ok(())
}

#[cfg(unix)]
fn artifact_executable(stdout: &[u8], bin: &str) -> Option<PathBuf> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| {
            message["reason"] == "compiler-artifact" && message["target"]["name"] == bin
        })
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
}

#[cfg(unix)]
fn fallback_so_executable(support: &Path, bin: &str) -> PathBuf {
    let name = if cfg!(windows) {
        format!("{bin}.exe")
    } else {
        bin.to_string()
    };
    let dir = std::env::var_os("CARGO_BUILD_TARGET")
        .map(|target| support.join(target).join("debug"))
        .unwrap_or_else(|| support.join("debug"));
    dir.join(name)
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

    #[test]
    fn no_run_args_preserve_workspace_or_package_selection() {
        assert_eq!(
            cargo_test_no_run_args(&[
                "nextest",
                "run",
                "-p",
                "sorcar-so",
                "--locked",
                "--no-fail-fast",
                "--profile",
                "ci",
            ]),
            ["test", "--no-run", "-p", "sorcar-so", "--locked"]
        );
        assert_eq!(
            cargo_test_no_run_args(&["test", "--workspace", "--locked", "--no-fail-fast"]),
            ["test", "--no-run", "--workspace", "--locked"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn build_artifact_lookup_skips_library_artifacts_without_executable() {
        let output = concat!(
            "{\"reason\":\"compiler-artifact\",\"target\":{\"name\":\"so\"},\"executable\":null}\n",
            "{\"reason\":\"compiler-artifact\",\"target\":{\"name\":\"so\"},\"executable\":\"target/debug/so\"}\n",
        );
        assert_eq!(
            artifact_executable(output.as_bytes(), "so"),
            Some(PathBuf::from("target/debug/so"))
        );
    }
}
