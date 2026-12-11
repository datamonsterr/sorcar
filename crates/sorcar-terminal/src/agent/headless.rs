//! Headless and non-interactive agent command filtering.
//!
//! Ported from Orca's `agent-headless-command.ts` and per-agent command filters.

use super::catalog::AgentKind;
use super::entrypoint::comparable_path;
use super::recognition::{strip_outer_quotes, strip_windows_extension};

/// Returns `true` when `tokens` (starting with the agent's own binary/entrypoint at index 0)
/// represents a headless/one-shot or non-TUI invocation that cannot host an interactive session.
pub(crate) fn is_headless_one_shot_agent_command(agent: AgentKind, tokens: &[String]) -> bool {
    match agent {
        AgentKind::Qoder | AgentKind::QoderCn => is_qoder_headless_command(tokens),
        AgentKind::Claude | AgentKind::Trae => is_print_mode_headless_one_shot_command(tokens),
        AgentKind::Codebuddy => is_codebuddy_non_interactive_command(tokens),
        AgentKind::PrimeAgent => is_prime_agent_headless_one_shot_command(tokens),
        AgentKind::MinimaxCode => is_minimax_code_non_interactive_command(tokens),
        AgentKind::Ante => is_ante_headless_one_shot_command(tokens),
        AgentKind::Muse => is_muse_headless_one_shot_command(tokens),
        AgentKind::Zcode => is_zcode_headless_one_shot_command(tokens),
        AgentKind::Dsh => is_dsh_non_interactive_command(tokens),
        AgentKind::Dsb => is_dsb_headless_one_shot_command(tokens),
        AgentKind::Reasonix => is_reasonix_headless_one_shot_command(tokens),
        _ => false,
    }
}

fn option_name(token: &str) -> &str {
    token.split('=').next().unwrap_or(token)
}

fn option_value(tokens: &[String], index: usize) -> Option<&str> {
    let token = tokens.get(index)?;
    if let Some((_, val)) = token.split_once('=') {
        Some(val)
    } else {
        tokens.get(index + 1).map(String::as_str)
    }
}

fn is_print_mode_headless_one_shot_command(tokens: &[String]) -> bool {
    for (index, token) in tokens.iter().enumerate().skip(1) {
        if token == "--" {
            return false;
        }
        let name = option_name(token);
        if name == "--print" || name == "-p" {
            return true;
        }
        if name == "--output-format"
            && let Some(val) = option_value(tokens, index)
        {
            let lower = val.to_ascii_lowercase();
            if lower == "json" || lower == "stream-json" {
                return true;
            }
        }
    }
    false
}

fn is_codebuddy_non_interactive_command(tokens: &[String]) -> bool {
    if is_print_mode_headless_one_shot_command(tokens) {
        return true;
    }
    let end = tokens
        .iter()
        .position(|t| t == "--")
        .unwrap_or(tokens.len());
    tokens[1..end].iter().any(|token| {
        matches!(
            option_name(token),
            "--serve" | "--acp" | "--bg" | "--background"
        )
    })
}

fn is_qoder_headless_command(tokens: &[String]) -> bool {
    if is_print_mode_headless_one_shot_command(tokens) {
        return true;
    }
    for (index, token) in tokens.iter().enumerate().skip(1) {
        if token == "--" {
            return false;
        }
        let name = option_name(token);
        let value = option_value(tokens, index);
        if name == "-o" && matches!(value, Some("json" | "stream-json")) {
            return true;
        }
        if name == "--input-format" && value == Some("stream-json") {
            return true;
        }
        if matches!(
            name,
            "--remote-control" | "--remote" | "--list-sessions" | "--delete-session" | "--acp"
        ) {
            return true;
        }
    }
    false
}

fn is_ante_headless_one_shot_command(tokens: &[String]) -> bool {
    tokens.iter().skip(1).any(|token| {
        let name = option_name(token);
        name == "--prompt"
            || name == "-p"
            || (name.starts_with("-p") && name.len() > 2 && !name[2..].starts_with('-'))
    })
}

fn is_muse_headless_one_shot_command(tokens: &[String]) -> bool {
    tokens.iter().skip(1).any(|token| token == "exec")
}

fn is_zcode_headless_one_shot_command(tokens: &[String]) -> bool {
    for token in tokens.iter().skip(1) {
        if token == "--" {
            return false;
        }
        if matches!(option_name(token), "-p" | "--prompt" | "--target") {
            return true;
        }
    }
    false
}

fn is_prime_agent_headless_one_shot_command(tokens: &[String]) -> bool {
    if is_print_mode_headless_one_shot_command(tokens) {
        return true;
    }
    for (index, token) in tokens.iter().enumerate().skip(1) {
        if token == "--" {
            return false;
        }
        if token == "--mode"
            && matches!(
                tokens.get(index + 1).map(String::as_str),
                Some("json" | "rpc" | "acp" | "daemon")
            )
        {
            return true;
        }
    }
    false
}

fn is_reasonix_headless_one_shot_command(tokens: &[String]) -> bool {
    tokens.iter().skip(1).any(|token| token == "run")
        || is_print_mode_headless_one_shot_command(tokens)
}

fn is_dsh_non_interactive_command(tokens: &[String]) -> bool {
    let first = tokens.first().map(String::as_str).unwrap_or("");
    let unquoted = strip_outer_quotes(first.trim());
    let basename = unquoted.rsplit(['/', '\\']).next().unwrap_or(unquoted);
    let lower = basename.to_ascii_lowercase();
    let stripped = strip_windows_extension(&lower);
    let prog = stripped
        .strip_suffix(".js")
        .or_else(|| stripped.strip_suffix(".mjs"))
        .or_else(|| stripped.strip_suffix(".cjs"))
        .unwrap_or(stripped);
    if prog == "dsh-tui" || prog == "dst" {
        return false;
    }

    let mut index = 1usize;
    let mut profile: Option<&str> = None;
    if let Some(first_arg) = tokens.get(index)
        && !first_arg.starts_with('-')
    {
        if first_arg == "plugin" {
            return true;
        }
        profile = Some(first_arg.as_str());
        index += 1;
    }
    while index < tokens.len() {
        let token = &tokens[index];
        if is_dsh_dump_flag(token) {
            return true;
        }
        if !is_dsh_launcher_token(token) {
            break;
        }
        let explicit = if let Some(val) = token.strip_prefix("--profile=") {
            Some(val)
        } else if token == "--profile" {
            tokens.get(index + 1).map(String::as_str)
        } else {
            None
        };
        if let Some(val) = explicit
            && profile.is_none()
        {
            profile = Some(val);
        }
        if matches!(
            token.as_str(),
            "--profile" | "--from-default-profile" | "--patch"
        ) {
            index += 1;
        }
        index += 1;
    }
    matches!(
        profile,
        Some("web" | "headless" | "sdk" | "sdk-minimal" | "acp" | "desktop")
    )
}

fn is_dsh_dump_flag(token: &str) -> bool {
    matches!(
        token,
        "--dump-config" | "--dump-default-config" | "--dump-config-schema"
    )
}

fn is_dsh_launcher_token(token: &str) -> bool {
    matches!(token, "-V" | "--version" | "-h" | "--help")
        || is_dsh_dump_flag(token)
        || matches!(
            option_name(token),
            "--profile" | "--from-default-profile" | "--patch"
        )
}

fn is_minimax_code_non_interactive_command(tokens: &[String]) -> bool {
    let mut saw_prompt = false;
    let mut index = 1usize;
    while index < tokens.len() {
        let token = &tokens[index];
        if token == "--" {
            return !saw_prompt && is_minimax_one_shot_operand(tokens, index + 1);
        }
        if matches!(token.as_str(), "-h" | "--help" | "-V" | "--version") {
            return true;
        }
        if matches!(
            token.as_str(),
            "-m" | "--model"
                | "--advisor"
                | "--tui-mode"
                | "--mode"
                | "--system-prompt"
                | "--system-prompt-file"
                | "--append-system-prompt"
                | "--append-system-prompt-file"
        ) {
            index += 2;
            continue;
        }
        if token == "--session" {
            if tokens.get(index + 1).is_some_and(|t| !t.starts_with('-')) {
                index += 1;
            }
            index += 1;
            continue;
        }
        if token.starts_with('-') || saw_prompt {
            index += 1;
            continue;
        }
        if is_minimax_one_shot_operand(tokens, index) {
            return true;
        }
        saw_prompt = true;
        index += 1;
    }
    false
}

fn is_minimax_one_shot_operand(tokens: &[String], index: usize) -> bool {
    let operand = tokens.get(index).map(String::as_str).unwrap_or("");
    if matches!(
        operand,
        "exec" | "acp" | "app-server" | "app" | "ppt" | "login" | "logout" | "update" | "help"
    ) {
        return true;
    }
    matches!(operand, "provider" | "plugin" | "mcp") && index + 1 < tokens.len()
}

fn is_dsb_headless_one_shot_command(tokens: &[String]) -> bool {
    let first = tokens.first().map(String::as_str).unwrap_or("");
    let path = comparable_path(first);
    let basename = path.rsplit('/').next().unwrap_or("");
    let command = strip_windows_extension(basename);

    let mut forwards_native_args = false;
    let mut outer_command_seen = command == "deepseek-build-agent";
    let mut outer_separator_consumed = false;
    let mut index = 1usize;
    while index < tokens.len() {
        let token = &tokens[index];
        if token.is_empty() {
            return false;
        }
        if token == "--" {
            if forwards_native_args && !outer_separator_consumed {
                outer_separator_consumed = true;
                index += 1;
                continue;
            }
            return false;
        }
        let name = option_name(token);
        if matches!(
            name,
            "-p" | "--single" | "--print" | "--prompt-json" | "--prompt-file"
        ) || is_dsb_short_p_flag(token)
        {
            return true;
        }
        if is_dsb_value_option(name) && !token.contains('=') {
            index += 2;
            continue;
        }
        if matches!(name, "--resume" | "-r" | "--worktree" | "-w")
            && !token.contains('=')
            && tokens.get(index + 1).is_some_and(|t| !t.starts_with('-'))
        {
            index += 2;
            continue;
        }
        if token.starts_with('-') {
            index += 1;
            continue;
        }
        if token == "agent" && !outer_command_seen {
            forwards_native_args = true;
            outer_command_seen = true;
            index += 1;
            continue;
        }
        if !outer_command_seen {
            return token == "run";
        }
        index += 1;
    }
    false
}

fn is_dsb_short_p_flag(token: &str) -> bool {
    let Some(rest) = token.strip_prefix('-') else {
        return false;
    };
    rest.trim_start_matches('c').starts_with('p')
}

fn is_dsb_value_option(name: &str) -> bool {
    matches!(
        name,
        "--cwd"
            | "--preset"
            | "--base-url"
            | "--session"
            | "--worktree-ref"
            | "--effort"
            | "--model"
            | "-m"
            | "--rules"
            | "--append-system-prompt"
            | "--system-prompt"
            | "--system-prompt-override"
            | "--permission-mode"
            | "--output-format"
            | "--json-schema"
            | "--allow"
            | "--allowedTools"
            | "--deny"
            | "--disallowedTools"
            | "--reasoning-effort"
            | "--compaction-mode"
            | "--compaction-detail"
            | "--load"
            | "--session-id"
            | "-s"
            | "--ref"
            | "--agent"
            | "--agents"
            | "--tools"
            | "--disallowed-tools"
            | "--max-turns"
            | "--background-wait-timeout"
            | "--sandbox"
            | "--storage-mode"
            | "--client-identifier"
            | "--hunk-tracker-mode"
            | "--installer"
            | "--debug-file"
            | "--leader-socket"
    )
}
