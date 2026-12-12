//! Default shell selection for terminal sessions.

use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};

/// Host platform used by shell resolution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShellPlatform {
    /// Unix-like platform.
    Posix,
    /// Windows platform.
    Windows,
}

/// Injectable inputs used to resolve a default shell.
pub struct ShellEnvironment<'a> {
    /// Host platform.
    pub platform: ShellPlatform,
    /// Lookup for inherited environment variables.
    pub env_var: &'a dyn Fn(&str) -> Option<String>,
    /// Predicate for whether a candidate path exists.
    pub file_exists: &'a dyn Fn(&Path) -> bool,
    /// Optional shell path selected in settings.
    pub settings_shell_path: Option<&'a str>,
    /// Optional explicit shell arguments from settings.
    pub settings_args: Option<&'a [String]>,
}

/// Resolved executable and arguments for a terminal shell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShellLaunch {
    /// Executable to launch.
    pub program: PathBuf,
    /// Arguments passed to the executable.
    pub args: Vec<String>,
    /// Whether this is a login shell.
    pub login: bool,
}

/// Resolves shell preferences using only the supplied environment and filesystem predicate.
pub fn resolve_shell(environment: &ShellEnvironment<'_>) -> ShellLaunch {
    let configured = environment
        .settings_shell_path
        .filter(|path| !path.is_empty());
    let (program, args, login) = match environment.platform {
        ShellPlatform::Windows => {
            let program = configured
                .map(str::to_owned)
                .or_else(|| (environment.env_var)("COMSPEC"))
                .unwrap_or_else(|| "powershell.exe".to_owned());
            let args = environment
                .settings_args
                .map(<[String]>::to_vec)
                .unwrap_or_default();
            (program, args, false)
        }
        ShellPlatform::Posix => {
            if let Some(path) = configured {
                let args = environment
                    .settings_args
                    .map(<[String]>::to_vec)
                    .unwrap_or_else(|| vec!["-l".to_owned()]);
                let login = args_is_login(&args);
                (path.to_owned(), args, login)
            } else if let Some(path) = (environment.env_var)("SHELL")
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
            {
                (path, vec!["-l".to_owned()], true)
            } else {
                let fallback = ["/bin/zsh", "/bin/bash", "/bin/sh"]
                    .into_iter()
                    .find(|path| (environment.file_exists)(Path::new(path)))
                    .unwrap_or("/bin/sh");
                (fallback.to_owned(), vec!["-l".to_owned()], true)
            }
        }
    };
    ShellLaunch {
        program: PathBuf::from(program),
        args,
        login,
    }
}

fn args_is_login(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "-l" || arg == "--login")
}

/// Resolves the default shell from the current process environment and host platform.
pub fn resolve_default_shell() -> ShellLaunch {
    let vars: HashMap<String, String> = env::vars().collect();
    // Windows variable names are case-insensitive (`ComSpec`).
    let lookup = |key: &str| {
        vars.get(key).cloned().or_else(|| {
            cfg!(windows)
                .then(|| {
                    vars.iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(key))
                        .map(|(_, v)| v.clone())
                })
                .flatten()
        })
    };
    let exists = |path: &Path| path.exists();
    let environment = ShellEnvironment {
        platform: if cfg!(windows) {
            ShellPlatform::Windows
        } else {
            ShellPlatform::Posix
        },
        env_var: &lookup,
        file_exists: &exists,
        settings_shell_path: None,
        settings_args: None,
    };
    resolve_shell(&environment)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(
        platform: ShellPlatform,
        vars: &[(&str, &str)],
        present: &[&str],
        args: Option<&[String]>,
    ) -> ShellLaunch {
        let lookup = |key: &str| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        };
        let exists = |path: &Path| present.contains(&path.to_str().unwrap_or_default());
        resolve_shell(&ShellEnvironment {
            platform,
            env_var: &lookup,
            file_exists: &exists,
            settings_shell_path: None,
            settings_args: args,
        })
    }

    #[test]
    fn term_002_shell_trims_shebang_and_uses_login_args() {
        let launch = resolve(
            ShellPlatform::Posix,
            &[("SHELL", "/usr/bin/fish ")],
            &[],
            None,
        );
        assert_eq!(launch.program, PathBuf::from("/usr/bin/fish"));
        assert_eq!(launch.args, ["-l"]);
        assert!(launch.login);
    }

    #[test]
    fn term_002_shell_uses_first_existing_fallback() {
        let launch = resolve(ShellPlatform::Posix, &[], &["/bin/bash", "/bin/sh"], None);
        assert_eq!(launch.program, PathBuf::from("/bin/bash"));
    }

    #[test]
    fn term_002_shell_windows_prefers_comspec_then_powershell() {
        let launch = resolve(ShellPlatform::Windows, &[("COMSPEC", "cmd.exe")], &[], None);
        assert_eq!(launch.program, PathBuf::from("cmd.exe"));
        let fallback = resolve(ShellPlatform::Windows, &[], &[], None);
        assert_eq!(fallback.program, PathBuf::from("powershell.exe"));
    }

    #[test]
    fn term_002_shell_windows_settings_path_wins_over_comspec() {
        let launch = resolve_shell(&ShellEnvironment {
            platform: ShellPlatform::Windows,
            env_var: &|key| (key == "COMSPEC").then(|| "cmd.exe".to_owned()),
            file_exists: &|_| false,
            settings_shell_path: Some("C:\\Custom\\shell.exe"),
            settings_args: None,
        });
        assert_eq!(launch.program, PathBuf::from("C:\\Custom\\shell.exe"));
    }

    #[test]
    fn term_002_shell_honors_explicit_empty_arguments() {
        let launch = resolve_shell(&ShellEnvironment {
            platform: ShellPlatform::Posix,
            env_var: &|_| None,
            file_exists: &|_| false,
            settings_shell_path: Some("/custom/shell"),
            settings_args: Some(&[]),
        });
        assert!(launch.args.is_empty());
        assert!(!launch.login);
    }
}
