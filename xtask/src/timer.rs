//! `cargo xtask install-cleanup-timer`: an hourly systemd user timer running `clean-builds`.
//!
//! The current xtask binary is copied to `~/.local/share/sorcar/xtask` so the timer keeps
//! working when the worktree it was built in is removed. Re-run after changing the cleanup code.

use std::path::{Path, PathBuf};

use crate::clean::{ENV_CAP_GB, ENV_IDLE_HOURS, ENV_SHARED_DIRS};

/// Unit name shared by the service and the timer (the git hooks start the service by it).
pub(crate) const UNIT: &str = "sorcar-clean-builds";

/// The `.service` unit text.
pub(crate) fn service_unit(bin: &Path, repo: &Path, env: &[(&str, String)]) -> String {
    let mut text = String::from(
        "[Unit]\nDescription=Prune idle sorcar build output (cargo xtask clean-builds)\n\n\
         [Service]\nType=oneshot\nNice=19\nIOSchedulingClass=idle\nWorkingDirectory=%h\n",
    );
    for (key, value) in env {
        text.push_str(&format!("Environment=\"{key}={}\"\n", escape(value)));
    }
    text.push_str(&format!(
        "ExecStart=\"{}\" clean-builds --repo \"{}\"\n",
        escape(&bin.to_string_lossy()),
        escape(&repo.to_string_lossy())
    ));
    text
}

/// The `.timer` unit text: hourly, catching up after sleep or boot.
pub(crate) fn timer_unit() -> String {
    "[Unit]\nDescription=Prune idle sorcar build output hourly\n\n\
     [Timer]\nOnBootSec=10min\nOnUnitActiveSec=1h\nPersistent=true\nRandomizedDelaySec=5min\n\n\
     [Install]\nWantedBy=timers.target\n"
        .to_string()
}

/// systemd specifier and quote escaping for a value inside double quotes.
fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
}

/// The main checkout of the repository that contains `root` (the parent of the common git dir).
pub(crate) fn main_repo(root: &Path) -> Result<PathBuf, String> {
    let out = crate::util::command("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err("`git rev-parse --git-common-dir` failed".to_string());
    }
    let common = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    common
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("no parent for {}", common.display()))
}

/// Installs and starts the timer.
pub(crate) fn install(root: &Path) -> Result<(), String> {
    if !cfg!(target_os = "linux") {
        return Err("install-cleanup-timer needs Linux with systemd".to_string());
    }
    let home = PathBuf::from(std::env::var("HOME").map_err(|_| "HOME is not set".to_string())?);
    let repo = main_repo(root)?;
    let bin_dir = home.join(".local/share/sorcar");
    let bin = bin_dir.join("xtask");
    let exe = std::env::current_exe().map_err(|e| format!("cannot find own binary: {e}"))?;
    std::fs::create_dir_all(&bin_dir).map_err(|e| format!("{}: {e}", bin_dir.display()))?;
    // Copy to a temp name, then rename: the running timer may be executing the old binary.
    let staged = bin_dir.join("xtask.new");
    std::fs::copy(&exe, &staged).map_err(|e| format!("cannot copy {}: {e}", exe.display()))?;
    std::fs::rename(&staged, &bin).map_err(|e| format!("cannot install {}: {e}", bin.display()))?;

    let env: Vec<(&str, String)> = [ENV_SHARED_DIRS, ENV_IDLE_HOURS, ENV_CAP_GB]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| (k, v)))
        .collect();
    let unit_dir = home.join(".config/systemd/user");
    std::fs::create_dir_all(&unit_dir).map_err(|e| format!("{}: {e}", unit_dir.display()))?;
    let write = |name: String, text: String| {
        let path = unit_dir.join(name);
        std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
    };
    write(format!("{UNIT}.service"), service_unit(&bin, &repo, &env))?;
    write(format!("{UNIT}.timer"), timer_unit())?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--now", &format!("{UNIT}.timer")])?;
    println!(
        "installed {UNIT}.timer (hourly): {} clean-builds --repo {}",
        bin.display(),
        repo.display()
    );
    Ok(())
}

fn systemctl(args: &[&str]) -> Result<(), String> {
    let status = crate::util::command("systemctl")
        .arg("--user")
        .args(args)
        .status()
        .map_err(|e| format!("cannot run systemctl: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "`systemctl --user {}` failed ({status})",
            args.join(" ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_runs_clean_builds_for_the_main_repo_with_env() {
        let text = service_unit(
            Path::new("/h/.local/share/sorcar/xtask"),
            Path::new("/r/sorcar"),
            &[(ENV_SHARED_DIRS, "/m/cache:/n/100%".to_string())],
        );
        assert!(text.contains("Type=oneshot\n"));
        assert!(text.contains("Nice=19\n"));
        assert!(text.contains("Environment=\"SORCAR_SHARED_TARGET_DIRS=/m/cache:/n/100%%\"\n"));
        assert!(text.contains(
            "ExecStart=\"/h/.local/share/sorcar/xtask\" clean-builds --repo \"/r/sorcar\"\n"
        ));
    }

    #[test]
    fn timer_is_hourly_and_enabled_by_timers_target() {
        let text = timer_unit();
        assert!(text.contains("OnUnitActiveSec=1h\n"));
        assert!(text.contains("Persistent=true\n"));
        assert!(text.contains("WantedBy=timers.target\n"));
    }

    #[test]
    fn escape_handles_quotes_backslashes_and_specifiers() {
        assert_eq!(escape(r#"a"b\c%d"#), r#"a\"b\\c%%d"#);
    }

    #[test]
    fn main_repo_of_this_checkout_has_a_git_dir() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let repo = main_repo(root).unwrap();
        assert!(repo.join(".git").exists());
    }
}
