//! Terminal launch planning and shell integration injection.
//!
//! [`build_spawn_spec`] combines default shell resolution ([`crate::shell`]), child environment
//! assembly ([`crate::env`]), bundled CLI `PATH` preservation, and per-shell startup wrappers so
//! interactive shells:
//!
//! 1. Emit the readiness marker `ESC ]777;sorcar-shell-ready BEL` once at the first prompt
//!    (consumed by [`crate::session::ShellReadyBarrier`]).
//! 2. Emit OSC 7 (`ESC ]7;file://<host><path> BEL`) at every prompt so
//!    [`crate::emulator::Emulator::cwd`] tracks directory changes.
//! 3. Re-prepend `sorcar_cli_dir` to `PATH` after user startup files finish so `sorcar` remains
//!    resolvable even when rc files rewrite `PATH`.
//!
//! # Unsupported Shells
//!
//! `cmd.exe` ([`ShellKind::Cmd`]) and unknown executables ([`ShellKind::Unknown`]) receive no
//! prompt-hook or readiness-marker injection. Their startup commands rely on
//! [`SpawnSpec::ready_timeout`], while initial `PATH` prepending still applies when
//! `sorcar_cli_dir` is configured.

mod integration;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::env::build_pty_environment_with;
use crate::session::SpawnSpec;
use crate::shell::{ShellEnvironment, ShellPlatform, resolve_shell};

/// Default readiness barrier timeout used when launching interactive terminals.
pub const DEFAULT_READY_TIMEOUT: Duration = Duration::from_secs(5);

/// Per-terminal launch parameters passed to [`build_spawn_spec`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchRequest {
    /// Stable terminal handle exported via `SORCAR_TERMINAL_HANDLE`.
    pub handle: String,
    /// Initial working directory for the spawned process.
    pub cwd: PathBuf,
    /// Initial terminal width in columns.
    pub cols: u16,
    /// Initial terminal height in rows.
    pub rows: u16,
    /// Explicit executable to launch instead of resolving the default shell.
    pub program: Option<String>,
    /// Explicit arguments for the executable.
    pub args: Option<Vec<String>>,
    /// Per-terminal environment variable overrides.
    pub env: BTreeMap<String, String>,
    /// Optional command written once the shell reports readiness or `ready_timeout` expires.
    pub startup_command: Option<String>,
}

/// Host and configuration context supplied to [`build_spawn_spec`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchContext {
    /// Inherited parent environment variables.
    pub parent_env: BTreeMap<String, String>,
    /// Target host platform for shell resolution and integration.
    pub platform: ShellPlatform,
    /// Writable directory where shell integration wrapper files are materialised.
    pub integration_dir: PathBuf,
    /// Optional directory containing the bundled `sorcar` CLI executable.
    pub sorcar_cli_dir: Option<PathBuf>,
    /// Optional shell executable path configured in user settings.
    pub settings_shell_path: Option<String>,
    /// Optional explicit shell arguments configured in user settings.
    pub settings_shell_args: Option<Vec<String>>,
    /// Maximum duration to wait for the shell-ready marker before releasing startup input.
    pub ready_timeout: Duration,
}

impl LaunchContext {
    /// Builds a context populated from the current process environment and host platform.
    pub fn for_current_host(integration_dir: PathBuf) -> Self {
        Self {
            parent_env: std::env::vars().collect(),
            platform: if cfg!(windows) {
                ShellPlatform::Windows
            } else {
                ShellPlatform::Posix
            },
            integration_dir,
            sorcar_cli_dir: None,
            settings_shell_path: None,
            settings_shell_args: None,
            ready_timeout: DEFAULT_READY_TIMEOUT,
        }
    }
}

/// Shell family detected from the resolved executable path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    /// GNU Bash (`bash`, `bash.exe`), integrated via `--rcfile`.
    Bash,
    /// Z shell (`zsh`, `zsh.exe`), integrated via a `ZDOTDIR` wrapper directory.
    Zsh,
    /// Friendly interactive shell (`fish`, `fish.exe`), integrated via `--init-command`.
    Fish,
    /// POSIX `sh` / `dash` / `ash`, integrated via `ENV`.
    PosixSh,
    /// Windows PowerShell or PowerShell 7 (`powershell`, `pwsh`), integrated via `-NoExit -Command`.
    PowerShell,
    /// Windows Command Prompt (`cmd`, `cmd.exe`); emits no ready marker and relies on `ready_timeout`.
    Cmd,
    /// Any other executable; receives no shell integration and relies on `ready_timeout`.
    Unknown,
}

/// Errors produced while preparing a terminal [`SpawnSpec`].
#[derive(Debug)]
pub enum LaunchError {
    /// An explicit [`LaunchRequest::program`] was empty or whitespace-only.
    EmptyProgram,
    /// A filesystem path required for shell arguments or environment could not be converted to UTF-8.
    NonUtf8Path(PathBuf),
    /// Creating or writing a shell integration wrapper file failed.
    IntegrationIo {
        /// Path that failed to be created or written.
        path: PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
}

impl fmt::Display for LaunchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyProgram => formatter.write_str("launch request program must not be empty"),
            Self::NonUtf8Path(path) => {
                write!(
                    formatter,
                    "path cannot be represented as UTF-8 for shell integration: {}",
                    path.display()
                )
            }
            Self::IntegrationIo { path, source } => {
                write!(
                    formatter,
                    "failed to materialise shell integration file {}: {source}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for LaunchError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::IntegrationIo { source, .. } => Some(source),
            Self::EmptyProgram | Self::NonUtf8Path(_) => None,
        }
    }
}

/// Detects the [`ShellKind`] from a program name or path (POSIX or Windows separators).
pub fn detect_shell_kind(program: &str) -> ShellKind {
    let basename = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(program)
        .to_ascii_lowercase();
    match basename.as_str() {
        "bash" | "bash.exe" => ShellKind::Bash,
        "zsh" | "zsh.exe" => ShellKind::Zsh,
        "fish" | "fish.exe" => ShellKind::Fish,
        "sh" | "dash" | "ash" | "sh.exe" => ShellKind::PosixSh,
        "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe" => ShellKind::PowerShell,
        "cmd" | "cmd.exe" => ShellKind::Cmd,
        _ => ShellKind::Unknown,
    }
}

/// Resolves the shell, builds the PTY environment, materialises shell integration wrappers,
/// and returns a ready-to-spawn [`SpawnSpec`].
///
/// For `cmd.exe` and unknown executables no readiness marker is injected; any
/// [`LaunchRequest::startup_command`] falls back to [`LaunchContext::ready_timeout`].
pub fn build_spawn_spec(
    req: &LaunchRequest,
    ctx: &LaunchContext,
) -> Result<SpawnSpec, LaunchError> {
    let (program, mut args, login) = resolve_program_and_args(req, ctx)?;

    let parent_map: HashMap<String, String> = ctx
        .parent_env
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let override_map: HashMap<String, String> = req
        .env
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut env: BTreeMap<String, String> =
        build_pty_environment_with(&parent_map, &override_map, &req.handle)
            .into_iter()
            .collect();

    if let Some(cli_dir) = ctx.sorcar_cli_dir.as_deref() {
        apply_sorcar_cli_dir(&mut env, cli_dir, ctx.platform)?;
    }

    let kind = detect_shell_kind(&program);
    integration::apply_shell_integration(kind, &ctx.integration_dir, login, &mut args, &mut env)?;

    Ok(SpawnSpec {
        program,
        args,
        cwd: req.cwd.clone(),
        env,
        cols: req.cols,
        rows: req.rows,
        startup_command: req.startup_command.clone(),
        ready_timeout: ctx.ready_timeout,
    })
}

fn resolve_program_and_args(
    req: &LaunchRequest,
    ctx: &LaunchContext,
) -> Result<(String, Vec<String>, bool), LaunchError> {
    if let Some(explicit) = req.program.as_deref() {
        let trimmed = explicit.trim();
        if trimmed.is_empty() {
            return Err(LaunchError::EmptyProgram);
        }
        let args = req.args.clone().unwrap_or_default();
        let login = args.iter().any(|arg| arg == "-l" || arg == "--login");
        return Ok((trimmed.to_owned(), args, login));
    }

    let lookup = |key: &str| {
        env_var(&req.env, key, ctx.platform)
            .or_else(|| env_var(&ctx.parent_env, key, ctx.platform))
            .cloned()
    };
    let exists = |path: &Path| path.exists();
    let shell = resolve_shell(&ShellEnvironment {
        platform: ctx.platform,
        env_var: &lookup,
        file_exists: &exists,
        settings_shell_path: ctx.settings_shell_path.as_deref(),
        settings_args: ctx.settings_shell_args.as_deref(),
    });
    let program = shell
        .program
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| LaunchError::NonUtf8Path(shell.program.clone()))?;
    let (args, login) = match &req.args {
        Some(explicit_args) => {
            let is_login = explicit_args
                .iter()
                .any(|arg| arg == "-l" || arg == "--login");
            (explicit_args.clone(), is_login)
        }
        None => (shell.args, shell.login),
    };
    Ok((program, args, login))
}

/// Looks `key` up in `env`. Windows variable names are case-insensitive (the system sets
/// `ComSpec`, not `COMSPEC`), so on Windows an exact match wins, then any casing.
fn env_var<'a>(
    env: &'a BTreeMap<String, String>,
    key: &str,
    platform: ShellPlatform,
) -> Option<&'a String> {
    env.get(key).or_else(|| match platform {
        ShellPlatform::Windows => env
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v),
        ShellPlatform::Posix => None,
    })
}

fn apply_sorcar_cli_dir(
    env: &mut BTreeMap<String, String>,
    cli_dir: &Path,
    platform: ShellPlatform,
) -> Result<(), LaunchError> {
    let cli_str = cli_dir
        .to_str()
        .ok_or_else(|| LaunchError::NonUtf8Path(cli_dir.to_path_buf()))?;
    env.insert("SORCAR_CLI_BIN_DIR".to_owned(), cli_str.to_owned());

    let sep = match platform {
        ShellPlatform::Posix => ':',
        ShellPlatform::Windows => ';',
    };
    let path_key = match platform {
        ShellPlatform::Posix => "PATH".to_owned(),
        ShellPlatform::Windows => env
            .keys()
            .find(|key| key.eq_ignore_ascii_case("PATH"))
            .cloned()
            .unwrap_or_else(|| "Path".to_owned()),
    };
    let updated = match env.get(&path_key) {
        None => cli_str.to_owned(),
        Some(existing) if existing.is_empty() => cli_str.to_owned(),
        Some(existing) if path_starts_with(existing, cli_str, sep) => existing.clone(),
        Some(existing) => format!("{cli_str}{sep}{existing}"),
    };
    env.insert(path_key, updated);
    Ok(())
}

fn path_starts_with(path_value: &str, entry: &str, sep: char) -> bool {
    path_value == entry
        || path_value
            .strip_prefix(entry)
            .is_some_and(|rest| rest.starts_with(sep))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn base_request(cwd: PathBuf) -> LaunchRequest {
        LaunchRequest {
            handle: "term-test".to_owned(),
            cwd,
            cols: 80,
            rows: 24,
            program: None,
            args: None,
            env: BTreeMap::new(),
            startup_command: None,
        }
    }

    fn base_context(platform: ShellPlatform, integration_dir: PathBuf) -> LaunchContext {
        LaunchContext {
            parent_env: BTreeMap::new(),
            platform,
            integration_dir,
            sorcar_cli_dir: None,
            settings_shell_path: None,
            settings_shell_args: None,
            ready_timeout: DEFAULT_READY_TIMEOUT,
        }
    }

    #[test]
    fn detects_shell_kinds_across_posix_and_windows_paths() {
        assert_eq!(detect_shell_kind("/bin/bash"), ShellKind::Bash);
        assert_eq!(detect_shell_kind("/opt/homebrew/bin/zsh"), ShellKind::Zsh);
        assert_eq!(detect_shell_kind("/usr/bin/fish"), ShellKind::Fish);
        assert_eq!(detect_shell_kind("/bin/dash"), ShellKind::PosixSh);
        assert_eq!(detect_shell_kind("/bin/sh"), ShellKind::PosixSh);
        assert_eq!(
            detect_shell_kind(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
            ShellKind::PowerShell
        );
        assert_eq!(detect_shell_kind("pwsh"), ShellKind::PowerShell);
        assert_eq!(
            detect_shell_kind(r"C:\Windows\System32\cmd.exe"),
            ShellKind::Cmd
        );
        assert_eq!(detect_shell_kind("/usr/bin/python3"), ShellKind::Unknown);
    }

    #[test]
    fn bash_spec_uses_rcfile_strips_login_flag_and_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut ctx = base_context(ShellPlatform::Posix, dir.path().join("integration"));
        ctx.settings_shell_path = Some("/bin/bash".to_owned());
        ctx.sorcar_cli_dir = Some(PathBuf::from("/opt/sorcar/bin"));
        ctx.parent_env
            .insert("PATH".to_owned(), "/usr/bin:/bin".to_owned());

        let req = base_request(dir.path().to_path_buf());
        let first = build_spawn_spec(&req, &ctx).expect("first spec");
        let rcfile = ctx.integration_dir.join("bash").join("rcfile");
        assert_eq!(first.program, "/bin/bash");
        assert_eq!(
            first.args,
            vec!["--rcfile".to_owned(), rcfile.to_string_lossy().into_owned()]
        );
        assert_eq!(
            first.env.get("SORCAR_BASH_LOGIN").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            first.env.get("SORCAR_CLI_BIN_DIR").map(String::as_str),
            Some("/opt/sorcar/bin")
        );
        assert_eq!(
            first.env.get("PATH").map(String::as_str),
            Some("/opt/sorcar/bin:/usr/bin:/bin")
        );
        assert!(rcfile.is_file());

        let second = build_spawn_spec(&req, &ctx).expect("second spec");
        assert_eq!(first.args, second.args);
        assert_eq!(first.env, second.env);
    }

    #[test]
    fn zsh_spec_materialises_all_four_wrappers_and_preserves_user_zdotdir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut ctx = base_context(ShellPlatform::Posix, dir.path().join("integration"));
        ctx.settings_shell_path = Some("/bin/zsh".to_owned());
        ctx.parent_env
            .insert("ZDOTDIR".to_owned(), "/home/alice/.config/zsh".to_owned());

        let req = base_request(dir.path().to_path_buf());
        let spec = build_spawn_spec(&req, &ctx).expect("zsh spec");
        let zsh_dir = ctx.integration_dir.join("zsh");
        assert_eq!(
            spec.env.get("ZDOTDIR").map(String::as_str),
            Some(zsh_dir.to_string_lossy().as_ref())
        );
        assert_eq!(
            spec.env.get("SORCAR_USER_ZDOTDIR").map(String::as_str),
            Some("/home/alice/.config/zsh")
        );
        for file in [
            ".zshenv",
            ".zprofile",
            ".zshrc",
            ".zlogin",
            integration::ZSH_WRAPPER_MARKER_FILE,
        ] {
            assert!(zsh_dir.join(file).is_file(), "missing {file}");
        }

        // Re-running with ZDOTDIR already pointing at our wrapper dir must not loop.
        ctx.parent_env
            .insert("ZDOTDIR".to_owned(), zsh_dir.to_string_lossy().into_owned());
        ctx.parent_env.insert(
            "SORCAR_USER_ZDOTDIR".to_owned(),
            "/home/alice/.config/zsh".to_owned(),
        );
        let nested = build_spawn_spec(&req, &ctx).expect("nested zsh spec");
        assert_eq!(
            nested.env.get("SORCAR_USER_ZDOTDIR").map(String::as_str),
            Some("/home/alice/.config/zsh")
        );
    }

    #[test]
    fn fish_spec_uses_init_command_sourcing_wrapper() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut ctx = base_context(ShellPlatform::Posix, dir.path().join("dir with 'quote'"));
        ctx.settings_shell_path = Some("/usr/bin/fish".to_owned());

        let req = base_request(dir.path().to_path_buf());
        let spec = build_spawn_spec(&req, &ctx).expect("fish spec");
        assert_eq!(spec.args[0], "-l");
        assert_eq!(spec.args[1], "--init-command");
        assert!(spec.args[2].starts_with("source '"));
        assert!(spec.args[2].contains(r"\'quote\'"));
        assert!(ctx.integration_dir.join("fish").join("init.fish").is_file());
    }

    #[test]
    fn posix_sh_spec_sets_env_wrapper_and_preserves_user_env() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut ctx = base_context(ShellPlatform::Posix, dir.path().join("integration"));
        ctx.settings_shell_path = Some("/bin/dash".to_owned());
        ctx.parent_env
            .insert("ENV".to_owned(), "/home/alice/.shrc".to_owned());

        let req = base_request(dir.path().to_path_buf());
        let spec = build_spawn_spec(&req, &ctx).expect("sh spec");
        let env_file = ctx.integration_dir.join("sh").join("env.sh");
        assert!(env_file.is_file());
        assert_eq!(
            spec.env.get("ENV").map(String::as_str),
            Some(env_file.to_string_lossy().as_ref())
        );
        assert_eq!(
            spec.env.get("SORCAR_USER_ENV").map(String::as_str),
            Some("/home/alice/.shrc")
        );
    }

    #[test]
    fn windows_powershell_and_cmd_specs_match_contract() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut ctx = base_context(ShellPlatform::Windows, dir.path().join("integration"));
        ctx.settings_shell_path = Some("powershell.exe".to_owned());
        ctx.sorcar_cli_dir = Some(PathBuf::from(r"C:\Sorcar\bin"));
        ctx.parent_env
            .insert("Path".to_owned(), r"C:\Windows\System32".to_owned());

        let req = base_request(dir.path().to_path_buf());
        let ps = build_spawn_spec(&req, &ctx).expect("powershell spec");
        assert_eq!(ps.args.len(), 3);
        assert_eq!(ps.args[0], "-NoExit");
        assert_eq!(ps.args[1], "-Command");
        assert!(ps.args[2].contains("777;sorcar-shell-ready"));
        assert!(ps.args[2].contains("]7;file://"));
        assert!(!ps.args[2].contains('\n'));
        assert_eq!(
            ps.env.get("Path").map(String::as_str),
            Some(r"C:\Sorcar\bin;C:\Windows\System32")
        );

        ctx.settings_shell_path = Some("cmd.exe".to_owned());
        let cmd = build_spawn_spec(&req, &ctx).expect("cmd spec");
        assert!(cmd.args.is_empty());
        assert_eq!(
            cmd.env.get("Path").map(String::as_str),
            Some(r"C:\Sorcar\bin;C:\Windows\System32")
        );
    }

    #[test]
    fn term_002_windows_default_shell_reads_comspec_in_any_case() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut ctx = base_context(ShellPlatform::Windows, dir.path().join("integration"));
        ctx.parent_env.insert(
            "ComSpec".to_owned(),
            r"C:\Windows\system32\cmd.exe".to_owned(),
        );
        let req = base_request(dir.path().to_path_buf());
        let spec = build_spawn_spec(&req, &ctx).expect("spec");
        assert_eq!(spec.program, r"C:\Windows\system32\cmd.exe");

        let posix = base_context(ShellPlatform::Posix, dir.path().join("integration"));
        let mut env = BTreeMap::new();
        env.insert("Shell".to_owned(), "/bin/zsh".to_owned());
        assert_eq!(env_var(&env, "SHELL", posix.platform), None);
    }

    #[test]
    fn unknown_program_and_conflicting_shell_args_skip_integration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ctx = base_context(ShellPlatform::Posix, dir.path().join("integration"));

        let mut custom = base_request(dir.path().to_path_buf());
        custom.program = Some("/usr/bin/python3".to_owned());
        custom.args = Some(vec!["-i".to_owned()]);
        let spec = build_spawn_spec(&custom, &ctx).expect("python spec");
        assert_eq!(spec.program, "/usr/bin/python3");
        assert_eq!(spec.args, vec!["-i"]);

        let mut non_interactive = base_request(dir.path().to_path_buf());
        non_interactive.program = Some("/bin/bash".to_owned());
        non_interactive.args = Some(vec!["-c".to_owned(), "echo hi".to_owned()]);
        let spec = build_spawn_spec(&non_interactive, &ctx).expect("bash -c spec");
        assert_eq!(spec.args, vec!["-c", "echo hi"]);
    }

    #[test]
    fn empty_explicit_program_returns_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ctx = base_context(ShellPlatform::Posix, dir.path().join("integration"));
        let mut req = base_request(dir.path().to_path_buf());
        req.program = Some("   ".to_owned());
        assert!(matches!(
            build_spawn_spec(&req, &ctx),
            Err(LaunchError::EmptyProgram)
        ));
    }
}
