//! Foreground agent process recognition from command lines and process names.
//!
//! Ported from Orca's `agent-process-recognition.ts`.

use super::catalog::{AgentKind, agent_for_normalized_process};
use super::entrypoint::{
    ScanResult, is_hermes_inline_bootstrap, is_python_process, recognize_node_script_entrypoint,
    recognize_python_entrypoint, scan_interpreter_argv, tokenize_command_line,
};
use super::headless::is_headless_one_shot_agent_command;

const PROCESS_EXTENSIONS: &[&str] = &[".exe", ".cmd", ".bat", ".ps1"];
const INTERPRETER_SCRIPT_EXTENSIONS: &[&str] = &[".js", ".mjs", ".cjs"];

const OMP_DRAFT_LAUNCH_PREFIX: &str =
    "eval 'builtin --query set' 2>/dev/null && eval 'function __orca_omp_draft; ";

const OMP_FRESH_CONFIG_PREFIXES: &[&str] = &[
    "printenv ORCA_OMP_FRESH_CONFIG >/dev/null && test -f \"$ORCA_OMP_FRESH_CONFIG\"",
    "if (\"$env:ORCA_OMP_FRESH_CONFIG\" -and (Test-Path -LiteralPath \"$env:ORCA_OMP_FRESH_CONFIG\" -PathType Leaf))",
    "for %! in (.) do @if exist \"%~$ORCA_OMP_FRESH_CONFIG:!\" (if not exist \"%~$ORCA_OMP_FRESH_CONFIG:!\\*\"",
    "if exist \"%ORCA_OMP_FRESH_CONFIG%\" (if not exist \"%ORCA_OMP_FRESH_CONFIG%\\*\"",
];

const CODEX_POSIX_PREFIX: &str = "/bin/sh -c 'if [ \"$ORCA_IMAGE_PROTOCOL\" = kitty ] && [ -z \"${KITTY_WINDOW_ID+x}\" ]; then export KITTY_WINDOW_ID=0; fi; exec \"$@\"' orca-codex ";
const CODEX_POWERSHELL_PREFIX: &str = "& { $orcaKitty = $env:ORCA_IMAGE_PROTOCOL -ceq 'kitty' -and -not (Test-Path Env:KITTY_WINDOW_ID); if ($orcaKitty) { $env:KITTY_WINDOW_ID = '0' }; try { ";
const CODEX_POWERSHELL_SUFFIX: &str =
    " } finally { if ($orcaKitty) { Remove-Item Env:KITTY_WINDOW_ID } } }";

/// Recognizes an agent from a standalone process name or executable path.
pub fn recognize_agent_process(process_name: &str) -> Option<AgentKind> {
    let normalized = normalize_process_name(process_name, false);
    agent_for_normalized_process(&normalized)
}

/// Recognizes an interactive TUI agent from a flattened process command line.
///
/// Headless one-shot invocations (such as `claude -p hi`) return `None`.
pub fn recognize_agent_process_from_command_line(command_line: &str) -> Option<AgentKind> {
    recognize_agent_process_with_options(command_line, false)
}

/// Recognizes an agent from a command line, optionally retaining headless one-shot invocations.
pub fn recognize_agent_process_with_options(
    command_line: &str,
    include_headless_one_shot: bool,
) -> Option<AgentKind> {
    if command_line.is_empty() {
        return None;
    }
    if is_fresh_omp_launch_command(command_line) {
        return Some(AgentKind::Omp);
    }

    let unwrapped = unwrap_codex_startup_image_command(command_line);
    let command_tokens = tokenize_command_line(unwrapped);
    let tokens: &[String] = if command_tokens.first().is_some_and(|t| t == "&") {
        &command_tokens[1..]
    } else {
        &command_tokens
    };

    let first_token = tokens.first().map(String::as_str).unwrap_or("");
    let first_normalized = normalize_process_name(first_token, false);

    if first_normalized == "qoder" && tokens.get(1).is_some_and(|t| !t.starts_with('-')) {
        return None;
    }

    let mut direct = agent_for_normalized_process(&first_normalized);
    if direct == Some(AgentKind::ClaudeAgentTeams)
        && !tokens
            .get(1)
            .is_some_and(|t| t.eq_ignore_ascii_case("claude-teams"))
    {
        direct = None;
    }

    if let Some(agent) = filter_headless(direct, tokens, include_headless_one_shot) {
        return Some(agent);
    }

    let entrypoint = scan_interpreter_argv(tokens, &first_normalized)?;
    match entrypoint {
        ScanResult::InlineSource { index } => {
            if is_hermes_inline_bootstrap(tokens, &first_normalized, index) {
                Some(AgentKind::Hermes)
            } else {
                None
            }
        }
        ScanResult::Entrypoint {
            token,
            index,
            python_module,
        } => {
            let via_entrypoint = if is_python_process(&first_normalized) {
                recognize_python_entrypoint(&token, python_module)
            } else {
                recognize_agent_process(&token).or_else(|| recognize_node_script_entrypoint(&token))
            };
            let entrypoint_arg = tokens.get(index + 1).map(String::as_str);
            if via_entrypoint == Some(AgentKind::Zcode)
                && entrypoint_arg == Some("__zcode-plugin-host")
            {
                return None;
            }
            if via_entrypoint == Some(AgentKind::ClaudeAgentTeams)
                && !entrypoint_arg.is_some_and(|t| t.eq_ignore_ascii_case("claude-teams"))
            {
                return None;
            }
            filter_headless(via_entrypoint, &tokens[index..], include_headless_one_shot)
        }
    }
}

/// Returns `true` when `process_name` is a known interpreter wrapper (`node`, `python`, `python3`, ...).
pub fn is_agent_foreground_wrapper_process(process_name: &str) -> bool {
    let normalized = normalize_process_name(process_name, false);
    matches!(normalized.as_str(), "node" | "python" | "python3") || is_python_process(&normalized)
}

pub(crate) fn strip_outer_quotes(s: &str) -> &str {
    let s = s
        .strip_prefix('"')
        .or_else(|| s.strip_prefix('\''))
        .unwrap_or(s);
    s.strip_suffix('"')
        .or_else(|| s.strip_suffix('\''))
        .unwrap_or(s)
}

pub(crate) fn strip_windows_extension(s: &str) -> &str {
    for ext in PROCESS_EXTENSIONS {
        if let Some(stripped) = s.strip_suffix(ext) {
            return stripped;
        }
    }
    s
}

pub(crate) fn normalize_process_name(
    process_name: &str,
    strip_interpreter_script_extension: bool,
) -> String {
    if process_name.is_empty() {
        return String::new();
    }
    let unquoted = strip_outer_quotes(process_name.trim());
    let basename = unquoted.rsplit(['/', '\\']).next().unwrap_or(unquoted);
    let lower = basename.to_lowercase();
    let without_process_ext = strip_windows_extension(&lower);
    if strip_interpreter_script_extension {
        for ext in INTERPRETER_SCRIPT_EXTENSIONS {
            if let Some(stripped) = without_process_ext.strip_suffix(ext) {
                return stripped.to_owned();
            }
        }
    }
    without_process_ext.to_owned()
}

fn filter_headless(
    recognition: Option<AgentKind>,
    tokens: &[String],
    keep: bool,
) -> Option<AgentKind> {
    let agent = recognition?;
    if !keep && is_headless_one_shot_agent_command(agent, tokens) {
        return None;
    }
    Some(agent)
}

fn is_fresh_omp_launch_command(command: &str) -> bool {
    if command.starts_with(OMP_DRAFT_LAUNCH_PREFIX) {
        return true;
    }
    let guarded = command.strip_prefix("( ").unwrap_or(command);
    OMP_FRESH_CONFIG_PREFIXES
        .iter()
        .any(|prefix| guarded.starts_with(prefix))
}

fn unwrap_codex_startup_image_command(command: &str) -> &str {
    let trimmed = command.trim_start();
    if let Some(rest) = trimmed.strip_prefix(CODEX_POSIX_PREFIX) {
        return rest;
    }
    if let Some(rest) = command
        .strip_prefix(CODEX_POWERSHELL_PREFIX)
        .and_then(|s| s.strip_suffix(CODEX_POWERSHELL_SUFFIX))
    {
        return rest;
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_016_reads_only_interpreter_entrypoint() {
        let cases: &[(&str, Option<AgentKind>)] = &[
            (
                "python3 /Users/me/.local/share/uv/tools/kimi-cli/bin/kimi -m kimi-k2",
                Some(AgentKind::Kimi),
            ),
            ("sh -c cd /work/codex && make", None),
            ("node server.js --root /Users/me/src/claude", None),
            ("node server.js --root /x/claude", None),
            (
                "pwsh -NoProfile -ExecutionPolicy Bypass -File C:\\bin\\claude.ps1",
                Some(AgentKind::Claude),
            ),
            ("sh - /usr/local/bin/claude", Some(AgentKind::Claude)),
            (
                "bash -oe pipefail /usr/local/bin/claude",
                Some(AgentKind::Claude),
            ),
            (
                "python3 -I -c import hermes_bootstrap; hermes_bootstrap.main()",
                Some(AgentKind::Hermes),
            ),
        ];

        for &(cmd, expected) in cases {
            assert_eq!(
                recognize_agent_process_from_command_line(cmd),
                expected,
                "cmd={cmd}"
            );
        }
    }

    #[test]
    fn term_016_filters_headless_flags_only_after_interpreter_entrypoint() {
        let cases: &[(&str, Option<AgentKind>)] = &[
            ("sh -p /usr/local/bin/claude", Some(AgentKind::Claude)),
            (
                "bash -o json /usr/local/bin/qodercli",
                Some(AgentKind::Qoder),
            ),
            (
                "node -- /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js --print hi",
                None,
            ),
            ("sh -- /usr/local/bin/claude -p hi", None),
            (
                "node -- /usr/local/lib/node_modules/@zcode/cli/dist/zcode.cjs --prompt hi",
                None,
            ),
            ("sh /usr/local/bin/dsb -p hi", None),
            ("sh /usr/local/bin/dsb", Some(AgentKind::Dsb)),
            (
                "node /usr/lib/node_modules/@innocarpe/deepseek-build/npm/bin/dsb.js -p hi",
                None,
            ),
            (
                "node /usr/lib/node_modules/@innocarpe/deepseek-build/npm/bin/dsb.js",
                Some(AgentKind::Dsb),
            ),
            (
                "node /usr/local/lib/node_modules/@deepseek-ai/dsh/lib/bin.js web",
                None,
            ),
            (
                "node /usr/local/lib/node_modules/@deepseek-ai/dsh/lib/bin.js",
                Some(AgentKind::Dsh),
            ),
            (
                "node -- /usr/local/lib/node_modules/@minimax-ai/code/cli.js acp",
                None,
            ),
        ];

        for &(cmd, expected) in cases {
            assert_eq!(
                recognize_agent_process_from_command_line(cmd),
                expected,
                "cmd={cmd}"
            );
        }
    }

    #[test]
    fn term_016_recognizes_program_behind_powershell_call_operator() {
        let cases: &[(&str, Option<AgentKind>)] = &[
            (
                "& \"C:\\Program Files\\Anthropic\\claude.exe\" --model fast",
                Some(AgentKind::Claude),
            ),
            (
                "& 'C:\\Program Files\\codex\\codex.exe' --model x",
                Some(AgentKind::Codex),
            ),
            ("& \"C:\\x\\codex.exe\"", Some(AgentKind::Codex)),
        ];

        for &(cmd, expected) in cases {
            assert_eq!(
                recognize_agent_process_from_command_line(cmd),
                expected,
                "cmd={cmd}"
            );
        }
    }

    #[test]
    fn term_016_handles_wrappers_subcommands_and_python_modules() {
        assert_eq!(
            recognize_agent_process_from_command_line("orca claude-teams"),
            Some(AgentKind::ClaudeAgentTeams)
        );
        assert_eq!(
            recognize_agent_process_from_command_line("orca --help"),
            None
        );
        assert_eq!(
            recognize_agent_process_from_command_line("qoder open /tmp/repo"),
            None
        );
        assert_eq!(
            recognize_agent_process_from_command_line("python3 -maider"),
            Some(AgentKind::Aider)
        );
        assert_eq!(
            recognize_agent_process_from_command_line(
                "node /usr/lib/node_modules/@zcode/cli/dist/zcode.cjs __zcode-plugin-host server.js"
            ),
            None
        );
    }
}
