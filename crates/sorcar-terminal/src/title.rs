//! Terminal tab title resolution and duplicate-folder numbering.
//!
//! Ported from Orca's `tab-title-resolution.ts`, `plain-shell-title.ts`,
//! `opencode-terminal-title.ts`, and `shell-process-detection.ts`.

pub mod numbering;

pub use numbering::{
    TitleNumbering, parse_plain_shell_folder_label_ordinal, parse_terminal_default_ordinal,
};

const SHELL_NAMES: &[&str] = &[
    "bash",
    "zsh",
    "sh",
    "fish",
    "cmd",
    "cmd.exe",
    "powershell",
    "powershell.exe",
    "pwsh",
    "pwsh.exe",
    "nu",
    "ksh",
    "mksh",
    "dash",
    "ash",
    "tcsh",
    "csh",
    "elvish",
    "xonsh",
];

const WINDOWS_PROCESS_EXTENSIONS: &[&str] = &[".exe", ".cmd", ".bat", ".ps1"];

const MSYS_PROMPT_PREFIXES: &[&str] = &[
    "MINGW32:/",
    "MINGW64:/",
    "MSYS:/",
    "UCRT64:/",
    "CLANG32:/",
    "CLANG64:/",
    "CLANGARM64:/",
];

/// Inputs used to resolve a terminal tab's display title.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TitleInputs {
    /// Explicit name typed by the user for this tab.
    pub user_rename: Option<String>,
    /// Title provided by an active agent session.
    pub agent_title: Option<String>,
    /// Live OSC title emitted by the foreground shell or program.
    pub osc_title: Option<String>,
    /// Startup working directory of the terminal.
    pub startup_cwd: String,
}

/// Resolves a terminal tab's title using priority:
/// `user_rename > agent_title > meaningful shell OSC title > folder basename`.
pub fn resolve_title(inputs: &TitleInputs) -> String {
    if let Some(rename) = inputs
        .user_rename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return rename.to_owned();
    }

    if let Some(agent_title) = inputs
        .agent_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return agent_title.to_owned();
    }

    let live = inputs.osc_title.as_deref().map(str::trim).unwrap_or("");
    if !live.is_empty() {
        if is_meaningful_opencode_terminal_title(live) {
            return live.to_owned();
        }
        let stripped = strip_leading_shell_spinner(live);
        if stripped.is_empty() || resolve_meaningful_shell_osc_title(stripped, None).is_some() {
            return live.to_owned();
        }
    }

    let folder = extract_folder_title(&inputs.startup_cwd);
    if !folder.is_empty() {
        return folder;
    }

    live.to_owned()
}

/// Returns whether `inputs` currently falls back to its plain-shell folder title.
pub(crate) fn resolves_to_plain_shell_folder(inputs: &TitleInputs) -> Option<String> {
    if inputs
        .user_rename
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        return None;
    }
    if inputs
        .agent_title
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        return None;
    }
    let live = inputs.osc_title.as_deref().map(str::trim).unwrap_or("");
    if !live.is_empty() {
        if is_meaningful_opencode_terminal_title(live) {
            return None;
        }
        let stripped = strip_leading_shell_spinner(live);
        if stripped.is_empty() || resolve_meaningful_shell_osc_title(stripped, None).is_some() {
            return None;
        }
    }
    let folder = extract_folder_title(&inputs.startup_cwd);
    if folder.is_empty() {
        None
    } else {
        Some(folder)
    }
}

/// Extracts the display folder basename from a POSIX or Windows path.
pub fn extract_folder_title(folder_path: &str) -> String {
    let trimmed = folder_path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    get_runtime_path_basename(trimmed).to_owned()
}

/// Returns the final path component for either POSIX or Windows paths.
pub(crate) fn get_runtime_path_basename(value: &str) -> &str {
    let is_posix_abs = value.starts_with('/') && !value.starts_with("//");
    let backslash_separates = !is_posix_abs;
    let trimmed = value.trim_end_matches(|c| c == '/' || (backslash_separates && c == '\\'));
    if trimmed.is_empty() {
        return "";
    }
    let last_sep = trimmed.rfind(|c| c == '/' || (backslash_separates && c == '\\'));
    match last_sep {
        Some(idx) => &trimmed[idx + 1..],
        None => trimmed,
    }
}

/// Strips a single leading shell/agent spinner glyph or `* ` prefix from an OSC title.
pub fn strip_leading_shell_spinner(osc_title: &str) -> &str {
    let trimmed = osc_title.trim();
    if let Some(after_star) = trimmed.strip_prefix('*')
        && after_star.starts_with(char::is_whitespace)
    {
        return after_star.trim();
    }
    let rest = trimmed.trim_start_matches(is_leading_spinner_char);
    if rest.len() == trimmed.len() {
        trimmed
    } else {
        rest.trim()
    }
}

fn is_leading_spinner_char(c: char) -> bool {
    matches!(
        c,
        '\u{2733}'
            | '\u{2726}'
            | '\u{23F2}'
            | '\u{25C7}'
            | '\u{270B}'
            | '\u{25B2}'
            | '\u{2800}'..='\u{28FF}'
            | '\u{25D0}'..='\u{25D3}'
    )
}

/// Returns `true` when `value` names a bare shell executable (including login `-zsh` forms).
pub fn is_bare_shell_title(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let without_login_dash = trimmed.strip_prefix('-').unwrap_or(trimmed);
    is_shell_process(trimmed)
        || (!without_login_dash.is_empty() && is_shell_process(without_login_dash))
}

/// Returns `true` if `process_name` refers to a known interactive shell executable.
pub fn is_shell_process(process_name: &str) -> bool {
    let trimmed = strip_outer_quotes(process_name.trim()).to_lowercase();
    let basename = trimmed.rsplit(['/', '\\']).next().unwrap_or(&trimmed);
    let without_ext = strip_windows_process_extension(basename);
    SHELL_NAMES.contains(&trimmed.as_str())
        || SHELL_NAMES.contains(&basename)
        || SHELL_NAMES.contains(&without_ext)
}

/// Returns `true` when `title` is a bare shell, MSYS prompt, or matches `default_title`.
pub fn title_shows_no_agent(title: &str, default_title: Option<&str>) -> bool {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return false;
    }
    is_shell_process(trimmed)
        || MSYS_PROMPT_PREFIXES
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
        || default_title.is_some_and(|default| trimmed == default.trim())
}

/// Returns `true` when `value` is blank, a bare shell title, or a default `Terminal N` title.
pub fn is_non_meaningful_terminal_title(value: &str, default_title: Option<&str>) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return true;
    }
    is_bare_shell_title(trimmed)
        || title_shows_no_agent(trimmed, default_title)
        || is_default_terminal_title(trimmed)
}

/// Returns `Some(stripped_osc_title)` when it carries a meaningful non-shell title.
pub fn resolve_meaningful_shell_osc_title<'a>(
    stripped_osc_title: &'a str,
    default_title: Option<&str>,
) -> Option<&'a str> {
    if stripped_osc_title.is_empty()
        || is_non_meaningful_terminal_title(stripped_osc_title, default_title)
    {
        None
    } else {
        Some(stripped_osc_title)
    }
}

/// Returns `true` when `title` matches OpenCode's native `OC | <session>` terminal title format.
pub fn is_meaningful_opencode_terminal_title(title: &str) -> bool {
    let trimmed = title.trim_start();
    if has_opencode_header_prefix(trimmed) {
        return true;
    }
    if let Some((prefix, rest)) = trimmed.split_once(" | ")
        && !prefix.is_empty()
        && !starts_with_opencode_glyph(prefix)
    {
        return has_opencode_header_prefix(rest);
    }
    false
}

fn starts_with_opencode_glyph(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| c == '\u{25A3}' || ('\u{2800}'..='\u{28FF}').contains(&c))
}

fn has_opencode_header_prefix(s: &str) -> bool {
    let rest = if let Some(first) = s.chars().next()
        && (first == '\u{25A3}' || ('\u{2800}'..='\u{28FF}').contains(&first))
    {
        let after_glyph = &s[first.len_utf8()..];
        if let Some(after_space) = after_glyph.strip_prefix(' ') {
            after_space
        } else {
            return false;
        }
    } else {
        s
    };
    let Some(after_oc) = rest.strip_prefix("OC |") else {
        return false;
    };
    let after_ws = after_oc.trim_start_matches([' ', '\t']);
    after_ws.len() < after_oc.len() && after_ws.chars().next().is_some_and(|c| !c.is_whitespace())
}

fn is_default_terminal_title(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if lower == "terminal" {
        return true;
    }
    lower
        .strip_prefix("terminal ")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn strip_outer_quotes(s: &str) -> &str {
    let s = s
        .strip_prefix('"')
        .or_else(|| s.strip_prefix('\''))
        .unwrap_or(s);
    s.strip_suffix('"')
        .or_else(|| s.strip_suffix('\''))
        .unwrap_or(s)
}

fn strip_windows_process_extension(s: &str) -> &str {
    for ext in WINDOWS_PROCESS_EXTENSIONS {
        if let Some(stripped) = s.strip_suffix(ext) {
            return stripped;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_012_plain_shell_resolves_folder_basename() {
        let cases = [
            "Terminal 2",
            "Terminal 1",
            "zsh",
            "-zsh",
            "/bin/bash",
            "pwsh.exe",
            "MINGW64:/c/Users/dev/orca",
            "",
        ];
        for osc in cases {
            let resolved = resolve_title(&TitleInputs {
                osc_title: Some(osc.to_owned()),
                startup_cwd: "/Users/dev/code/orca".to_owned(),
                ..Default::default()
            });
            assert_eq!(resolved, "orca", "osc_title={osc:?}");
        }
    }

    #[test]
    fn term_012_folder_basename_handles_posix_and_windows_paths() {
        assert_eq!(
            resolve_title(&TitleInputs {
                osc_title: Some("Terminal 2".to_owned()),
                startup_cwd: "/x/apps/desktop".to_owned(),
                ..Default::default()
            }),
            "desktop"
        );
        assert_eq!(
            resolve_title(&TitleInputs {
                osc_title: Some("Terminal 1".to_owned()),
                startup_cwd: "C:\\Users\\dev\\orca".to_owned(),
                ..Default::default()
            }),
            "orca"
        );
        assert_eq!(
            resolve_title(&TitleInputs {
                startup_cwd: "/Users/dev/demo/web/".to_owned(),
                ..Default::default()
            }),
            "web"
        );
    }

    #[test]
    fn term_012_priority_rename_over_agent_over_osc_over_folder() {
        assert_eq!(
            resolve_title(&TitleInputs {
                user_rename: Some("runner".to_owned()),
                agent_title: Some("Session Name".to_owned()),
                osc_title: Some("pnpm dev".to_owned()),
                startup_cwd: "/Users/dev/code/orca".to_owned(),
            }),
            "runner"
        );

        // Even an explicit user rename to "Terminal 2" is preserved.
        assert_eq!(
            resolve_title(&TitleInputs {
                user_rename: Some("Terminal 2".to_owned()),
                osc_title: Some("Terminal 2".to_owned()),
                startup_cwd: "/Users/dev/code/orca".to_owned(),
                ..Default::default()
            }),
            "Terminal 2"
        );

        assert_eq!(
            resolve_title(&TitleInputs {
                agent_title: Some("Fix git fetch lock".to_owned()),
                osc_title: Some("pnpm dev".to_owned()),
                startup_cwd: "/Users/dev/code/orca".to_owned(),
                ..Default::default()
            }),
            "Fix git fetch lock"
        );

        assert_eq!(
            resolve_title(&TitleInputs {
                osc_title: Some("pnpm dev".to_owned()),
                startup_cwd: "/Users/dev/code/orca".to_owned(),
                ..Default::default()
            }),
            "pnpm dev"
        );
    }

    #[test]
    fn term_012_preserves_agent_osc_decorations_and_bare_glyphs() {
        assert_eq!(
            resolve_title(&TitleInputs {
                osc_title: Some("⠂ Fix git fetch maintenance lock".to_owned()),
                startup_cwd: "/Users/dev/code/orca".to_owned(),
                ..Default::default()
            }),
            "⠂ Fix git fetch maintenance lock"
        );
        assert_eq!(
            resolve_title(&TitleInputs {
                osc_title: Some("✳".to_owned()),
                startup_cwd: "/Users/dev/code/orca".to_owned(),
                ..Default::default()
            }),
            "✳"
        );
        assert_eq!(
            resolve_title(&TitleInputs {
                osc_title: Some("▣ OC | Fix bug".to_owned()),
                startup_cwd: "/Users/dev/code/orca".to_owned(),
                ..Default::default()
            }),
            "▣ OC | Fix bug"
        );
    }

    #[test]
    fn term_012_falls_back_to_live_osc_when_no_folder_path_is_available() {
        assert_eq!(
            resolve_title(&TitleInputs {
                osc_title: Some("Terminal 2".to_owned()),
                startup_cwd: String::new(),
                ..Default::default()
            }),
            "Terminal 2"
        );
        assert_eq!(resolve_title(&TitleInputs::default()), "");
    }
}
