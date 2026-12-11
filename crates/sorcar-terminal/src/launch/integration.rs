//! Shell integration wrapper materialisation and spawn argument/environment injection.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::{LaunchError, ShellKind};

const BASH_RCFILE: &str = include_str!("scripts/bash_rcfile.sh");
const ZSH_ZSHENV: &str = include_str!("scripts/zsh_zshenv.zsh");
const ZSH_ZPROFILE: &str = include_str!("scripts/zsh_zprofile.zsh");
const ZSH_ZSHRC: &str = include_str!("scripts/zsh_zshrc.zsh");
const ZSH_ZLOGIN: &str = include_str!("scripts/zsh_zlogin.zsh");
const FISH_INIT: &str = include_str!("scripts/fish_init.fish");
const SH_ENV: &str = include_str!("scripts/sh_env.sh");
const POWERSHELL_INIT: &str = include_str!("scripts/powershell_init.ps1");

/// Marker file placed inside Sorcar's generated `ZDOTDIR` wrapper directory.
pub(super) const ZSH_WRAPPER_MARKER_FILE: &str = ".sorcar-shell-wrapper";

const ZSH_WRAPPER_MARKER_CONTENT: &str =
    "# Sorcar-generated zsh startup wrapper directory. Do not edit.\n";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Applies shell-specific startup integration to `args` and `env`.
///
/// Wrapper files are materialised idempotently under `integration_dir`. Shells with
/// conflicting explicit arguments (such as `-c` or `--norc`), `cmd.exe`, and unknown
/// programs are left unmodified so the readiness timeout handles them.
pub(super) fn apply_shell_integration(
    kind: ShellKind,
    integration_dir: &Path,
    login: bool,
    args: &mut Vec<String>,
    env: &mut BTreeMap<String, String>,
) -> Result<(), LaunchError> {
    match kind {
        ShellKind::Bash => apply_bash(integration_dir, login, args, env),
        ShellKind::Zsh => apply_zsh(integration_dir, args, env),
        ShellKind::Fish => apply_fish(integration_dir, args, env),
        ShellKind::PosixSh => apply_posix_sh(integration_dir, args, env),
        ShellKind::PowerShell => {
            apply_powershell(args);
            Ok(())
        }
        // `cmd.exe` has no reliable prompt hook for OSC 777 or OSC 7; rely on ready_timeout.
        ShellKind::Cmd | ShellKind::Unknown => Ok(()),
    }
}

fn apply_bash(
    integration_dir: &Path,
    login: bool,
    args: &mut Vec<String>,
    env: &mut BTreeMap<String, String>,
) -> Result<(), LaunchError> {
    if has_conflicting_bash_args(args) {
        return Ok(());
    }
    let rcfile = integration_dir.join("bash").join("rcfile");
    materialize_file(&rcfile, BASH_RCFILE)?;
    let rcfile_str = path_to_utf8(&rcfile)?;

    // Bash ignores `--rcfile` when invoked with `-l` or `--login`. Strip login flags
    // and delegate login profile sourcing to the wrapper via `SORCAR_BASH_LOGIN`.
    let had_login_flag = args.iter().any(|arg| arg == "-l" || arg == "--login");
    args.retain(|arg| arg != "-l" && arg != "--login");
    if login || had_login_flag {
        env.insert("SORCAR_BASH_LOGIN".to_owned(), "1".to_owned());
    } else {
        env.remove("SORCAR_BASH_LOGIN");
    }

    let mut injected = Vec::with_capacity(args.len() + 2);
    injected.push("--rcfile".to_owned());
    injected.push(rcfile_str);
    injected.append(args);
    *args = injected;
    Ok(())
}

fn apply_zsh(
    integration_dir: &Path,
    args: &mut [String],
    env: &mut BTreeMap<String, String>,
) -> Result<(), LaunchError> {
    if has_conflicting_zsh_args(args) {
        return Ok(());
    }
    let zsh_dir = integration_dir.join("zsh");
    let files = [
        (
            zsh_dir.join(ZSH_WRAPPER_MARKER_FILE),
            ZSH_WRAPPER_MARKER_CONTENT,
        ),
        (zsh_dir.join(".zshenv"), ZSH_ZSHENV),
        (zsh_dir.join(".zprofile"), ZSH_ZPROFILE),
        (zsh_dir.join(".zshrc"), ZSH_ZSHRC),
        (zsh_dir.join(".zlogin"), ZSH_ZLOGIN),
    ];
    for (path, content) in files {
        materialize_file(&path, content)?;
    }
    let zsh_dir_str = path_to_utf8(&zsh_dir)?;

    let real_zdotdir = resolve_user_zdotdir(env, &zsh_dir);
    if let Some(user_dir) = real_zdotdir {
        env.insert("SORCAR_USER_ZDOTDIR".to_owned(), user_dir);
    } else {
        env.remove("SORCAR_USER_ZDOTDIR");
    }
    env.insert("ZDOTDIR".to_owned(), zsh_dir_str.clone());
    env.insert("SORCAR_ZSH_WRAPPER_DIR".to_owned(), zsh_dir_str);
    Ok(())
}

fn apply_fish(
    integration_dir: &Path,
    args: &mut Vec<String>,
    _env: &mut BTreeMap<String, String>,
) -> Result<(), LaunchError> {
    if has_conflicting_fish_args(args) {
        return Ok(());
    }
    let init_path = integration_dir.join("fish").join("init.fish");
    materialize_file(&init_path, FISH_INIT)?;
    let init_str = path_to_utf8(&init_path)?;

    args.push("--init-command".to_owned());
    args.push(format!("source {}", fish_single_quote(&init_str)));
    Ok(())
}

fn apply_posix_sh(
    integration_dir: &Path,
    args: &[String],
    env: &mut BTreeMap<String, String>,
) -> Result<(), LaunchError> {
    if has_conflicting_posix_sh_args(args) {
        return Ok(());
    }
    let env_file = integration_dir.join("sh").join("env.sh");
    materialize_file(&env_file, SH_ENV)?;
    let env_str = path_to_utf8(&env_file)?;

    match env.get("ENV").cloned() {
        Some(existing) if !existing.is_empty() && existing != env_str => {
            env.insert("SORCAR_USER_ENV".to_owned(), existing);
        }
        Some(existing) if existing == env_str => {
            // Preserve any previously recorded SORCAR_USER_ENV without looping on ourselves.
        }
        _ => {
            env.remove("SORCAR_USER_ENV");
        }
    }
    env.insert("ENV".to_owned(), env_str);
    Ok(())
}

fn apply_powershell(args: &mut Vec<String>) {
    if has_conflicting_powershell_args(args) {
        return;
    }
    let has_no_exit = args
        .iter()
        .any(|arg| arg.eq_ignore_ascii_case("-noexit") || arg.eq_ignore_ascii_case("-noe"));
    if !has_no_exit {
        args.push("-NoExit".to_owned());
    }
    args.push("-Command".to_owned());
    args.push(compact_powershell_script(POWERSHELL_INIT));
}

fn resolve_user_zdotdir(env: &BTreeMap<String, String>, wrapper_dir: &Path) -> Option<String> {
    for key in ["ZDOTDIR", "SORCAR_USER_ZDOTDIR"] {
        if let Some(value) = env.get(key)
            && !value.is_empty()
            && !is_sorcar_zsh_wrapper(Path::new(value), wrapper_dir)
        {
            return Some(value.clone());
        }
    }
    None
}

fn is_sorcar_zsh_wrapper(candidate: &Path, wrapper_dir: &Path) -> bool {
    candidate == wrapper_dir || candidate.join(ZSH_WRAPPER_MARKER_FILE).is_file()
}

fn has_conflicting_bash_args(args: &[String]) -> bool {
    args.iter().any(|arg| {
        matches!(
            arg.as_str(),
            "-c" | "--rcfile" | "--init-file" | "--norc" | "--posix" | "--version" | "--help"
        ) || is_short_flag_bundle_containing(arg, 'c')
    })
}

fn has_conflicting_zsh_args(args: &[String]) -> bool {
    args.iter().any(|arg| {
        matches!(
            arg.as_str(),
            "-c" | "-f" | "--no-rcs" | "--version" | "--help"
        ) || is_short_flag_bundle_containing(arg, 'c')
            || is_short_flag_bundle_containing(arg, 'f')
    })
}

fn has_conflicting_fish_args(args: &[String]) -> bool {
    args.iter().any(|arg| {
        matches!(
            arg.as_str(),
            "-c" | "--command" | "-N" | "--no-config" | "--version" | "--help"
        ) || arg.starts_with("--command=")
            || is_short_flag_bundle_containing(arg, 'c')
            || is_short_flag_bundle_containing(arg, 'N')
    })
}

fn has_conflicting_posix_sh_args(args: &[String]) -> bool {
    args.iter().any(|arg| {
        matches!(arg.as_str(), "-c" | "--version" | "--help")
            || is_short_flag_bundle_containing(arg, 'c')
    })
}

fn has_conflicting_powershell_args(args: &[String]) -> bool {
    args.iter().any(|arg| {
        let lower = arg.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "-c" | "-command"
                | "-e"
                | "-ec"
                | "-encodedcommand"
                | "-f"
                | "-file"
                | "-h"
                | "-help"
                | "-v"
                | "-version"
        )
    })
}

fn is_short_flag_bundle_containing(arg: &str, flag: char) -> bool {
    arg.starts_with('-') && !arg.starts_with("--") && arg.len() > 1 && arg[1..].contains(flag)
}

fn fish_single_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for ch in value.chars() {
        if ch == '\'' || ch == '\\' {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted.push('\'');
    quoted
}

pub(super) fn compact_powershell_script(script: &str) -> String {
    script
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ")
}

fn path_to_utf8(path: &Path) -> Result<String, LaunchError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| LaunchError::NonUtf8Path(path.to_path_buf()))
}

/// Writes `content` to `dest` idempotently using an atomic same-directory rename.
pub(super) fn materialize_file(dest: &Path, content: &str) -> Result<(), LaunchError> {
    if let Ok(existing) = fs::read(dest)
        && existing == content.as_bytes()
    {
        return Ok(());
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|source| LaunchError::IntegrationIo {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let tmp_path = unique_temp_path(dest);
    if let Err(source) = write_temp_file(&tmp_path, content) {
        let _ = fs::remove_file(&tmp_path);
        return Err(LaunchError::IntegrationIo {
            path: dest.to_path_buf(),
            source,
        });
    }

    if let Err(source) = fs::rename(&tmp_path, dest) {
        let _ = fs::remove_file(&tmp_path);
        // Another thread/process may have concurrently written the identical file.
        if let Ok(existing) = fs::read(dest)
            && existing == content.as_bytes()
        {
            return Ok(());
        }
        return Err(LaunchError::IntegrationIo {
            path: dest.to_path_buf(),
            source,
        });
    }

    Ok(())
}

fn write_temp_file(path: &Path, content: &str) -> std::io::Result<()> {
    fs::write(path, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}

fn unique_temp_path(dest: &Path) -> PathBuf {
    let pid = std::process::id();
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("wrapper");
    let tmp_name = format!(".{file_name}.sorcar-tmp-{pid}-{seq}");
    match dest.parent() {
        Some(parent) => parent.join(tmp_name),
        None => PathBuf::from(tmp_name),
    }
}
