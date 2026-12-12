//! Known TUI agent catalog, display names, CLI names, and process-name mapping.

use serde::{Deserialize, Serialize};

/// Supported terminal-hosted AI coding agents.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentKind {
    /// Anthropic Claude Code (`claude`).
    Claude,
    /// Claude Code Agent Teams via Orca wrapper (`orca claude-teams`).
    ClaudeAgentTeams,
    /// CodeBuddy CLI (`codebuddy` / `cbc`).
    Codebuddy,
    /// OpenClaude CLI (`openclaude`).
    Openclaude,
    /// OpenAI Codex CLI (`codex`).
    Codex,
    /// Autohand Code (`autohand`).
    Autohand,
    /// Ante CLI (`ante`).
    Ante,
    /// TRAE CLI (`traecli`).
    Trae,
    /// OpenCode (`opencode`).
    Opencode,
    /// OpenCode 2 (`opencode2`).
    Opencode2,
    /// MiMo Code (`mimo`).
    MimoCode,
    /// MiniMax Code (`mcode` / `minimax-code`).
    MinimaxCode,
    /// Pi coding agent (`pi`).
    Pi,
    /// OMP (`omp`).
    Omp,
    /// Prime Agent (`prime-agent`).
    PrimeAgent,
    /// Qoder CLI (`qodercli` / `qoder`).
    Qoder,
    /// Qoder CLI China (`qoderclicn` / `qodercn`).
    QoderCn,
    /// Google Gemini CLI (`gemini`).
    Gemini,
    /// Antigravity CLI (`agy`).
    Antigravity,
    /// Aider (`aider`).
    Aider,
    /// Goose (`goose`).
    Goose,
    /// Amp (`amp`).
    Amp,
    /// Kilocode (`kilo`).
    Kilo,
    /// Kiro (`kiro-cli`).
    Kiro,
    /// Charm / Crush (`crush`).
    Crush,
    /// Auggie (`auggie`).
    Aug,
    /// Cline (`cline`).
    Cline,
    /// Freebuff (`freebuff`).
    Freebuff,
    /// Codebuff (`codebuff`).
    Codebuff,
    /// Command Code (`command-code`).
    CommandCode,
    /// Continue (`cn`).
    Continue,
    /// Cursor Agent (`cursor-agent`).
    Cursor,
    /// Factory Droid (`droid`).
    Droid,
    /// Kimi (`kimi` / `kimi-code`).
    Kimi,
    /// Mistral Vibe (`vibe` / `mistral-vibe`).
    MistralVibe,
    /// Qwen Code (`qwen`).
    QwenCode,
    /// Rovo Dev (`acli`).
    Rovo,
    /// Hermes Agent (`hermes`).
    Hermes,
    /// OpenClaw (`openclaw`).
    Openclaw,
    /// GitHub Copilot (`copilot`).
    Copilot,
    /// Grok (`grok`).
    Grok,
    /// Muse (`muse`).
    Muse,
    /// DeepSeek Harness (`dsh-tui` / `dsh`).
    Dsh,
    /// ZCode (`zcode`).
    Zcode,
    /// Devin (`devin`).
    Devin,
    /// Jcode (`jcode`).
    Jcode,
    /// Reasonix (`reasonix`).
    Reasonix,
    /// DeepSeek Build (`dsb` / `deepseek-build`).
    Dsb,
}

/// Returns the human-readable display name for `agent`.
pub fn agent_display_name(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "Claude",
        AgentKind::ClaudeAgentTeams => "Claude Agent Teams",
        AgentKind::Codebuddy => "CodeBuddy",
        AgentKind::Openclaude => "OpenClaude",
        AgentKind::Codex => "Codex",
        AgentKind::Autohand => "Autohand Code",
        AgentKind::Ante => "Ante",
        AgentKind::Trae => "Trae",
        AgentKind::Opencode => "OpenCode",
        AgentKind::Opencode2 => "OpenCode 2",
        AgentKind::MimoCode => "MiMo Code",
        AgentKind::MinimaxCode => "MiniMax Code",
        AgentKind::Pi => "Pi",
        AgentKind::Omp => "OMP",
        AgentKind::PrimeAgent => "Prime Agent",
        AgentKind::Qoder => "Qoder CLI",
        AgentKind::QoderCn => "Qoder CLI China",
        AgentKind::Gemini => "Gemini",
        AgentKind::Antigravity => "Antigravity",
        AgentKind::Aider => "Aider",
        AgentKind::Goose => "Goose",
        AgentKind::Amp => "Amp",
        AgentKind::Kilo => "Kilocode",
        AgentKind::Kiro => "Kiro",
        AgentKind::Crush => "Charm",
        AgentKind::Aug => "Auggie",
        AgentKind::Cline => "Cline",
        AgentKind::Freebuff => "Freebuff",
        AgentKind::Codebuff => "Codebuff",
        AgentKind::CommandCode => "Command Code",
        AgentKind::Continue => "Continue",
        AgentKind::Cursor => "Cursor",
        AgentKind::Droid => "Droid",
        AgentKind::Kimi => "Kimi",
        AgentKind::MistralVibe => "Mistral Vibe",
        AgentKind::QwenCode => "Qwen Code",
        AgentKind::Rovo => "Rovo Dev",
        AgentKind::Hermes => "Hermes",
        AgentKind::Openclaw => "OpenClaw",
        AgentKind::Copilot => "GitHub Copilot",
        AgentKind::Grok => "Grok",
        AgentKind::Muse => "Muse",
        AgentKind::Dsh => "DeepSeek Harness",
        AgentKind::Zcode => "ZCode",
        AgentKind::Devin => "Devin",
        AgentKind::Jcode => "Jcode",
        AgentKind::Reasonix => "Reasonix",
        AgentKind::Dsb => "DeepSeek Build",
    }
}

/// Returns the default CLI binary name for `agent`.
pub fn agent_cli_name(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "claude",
        AgentKind::ClaudeAgentTeams => "orca",
        AgentKind::Codebuddy => "codebuddy",
        AgentKind::Openclaude => "openclaude",
        AgentKind::Codex => "codex",
        AgentKind::Autohand => "autohand",
        AgentKind::Ante => "ante",
        AgentKind::Trae => "traecli",
        AgentKind::Opencode => "opencode",
        AgentKind::Opencode2 => "opencode2",
        AgentKind::MimoCode => "mimo",
        AgentKind::MinimaxCode => "mcode",
        AgentKind::Pi => "pi",
        AgentKind::Omp => "omp",
        AgentKind::PrimeAgent => "prime-agent",
        AgentKind::Qoder => "qodercli",
        AgentKind::QoderCn => "qoderclicn",
        AgentKind::Gemini => "gemini",
        AgentKind::Antigravity => "agy",
        AgentKind::Aider => "aider",
        AgentKind::Goose => "goose",
        AgentKind::Amp => "amp",
        AgentKind::Kilo => "kilo",
        AgentKind::Kiro => "kiro-cli",
        AgentKind::Crush => "crush",
        AgentKind::Aug => "auggie",
        AgentKind::Cline => "cline",
        AgentKind::Freebuff => "freebuff",
        AgentKind::Codebuff => "codebuff",
        AgentKind::CommandCode => "command-code",
        AgentKind::Continue => "cn",
        AgentKind::Cursor => "cursor-agent",
        AgentKind::Droid => "droid",
        AgentKind::Kimi => "kimi",
        AgentKind::MistralVibe => "vibe",
        AgentKind::QwenCode => "qwen",
        AgentKind::Rovo => "acli",
        AgentKind::Hermes => "hermes",
        AgentKind::Openclaw => "openclaw",
        AgentKind::Copilot => "copilot",
        AgentKind::Grok => "grok",
        AgentKind::Muse => "muse",
        AgentKind::Dsh => "dsh-tui",
        AgentKind::Zcode => "zcode",
        AgentKind::Devin => "devin",
        AgentKind::Jcode => "jcode",
        AgentKind::Reasonix => "reasonix",
        AgentKind::Dsb => "dsb",
    }
}

pub(crate) fn agent_for_normalized_process(normalized: &str) -> Option<AgentKind> {
    if let Some(exact) = exact_process_to_agent(normalized) {
        return Some(exact);
    }
    if normalized.starts_with("codex-") {
        return Some(AgentKind::Codex);
    }
    if is_qoder_versioned(normalized, "qoderclicn") || is_qoder_versioned(normalized, "qodercn") {
        return Some(AgentKind::QoderCn);
    }
    if is_qoder_versioned(normalized, "qodercli") {
        return Some(AgentKind::Qoder);
    }
    if normalized.starts_with("grok-") {
        return Some(AgentKind::Grok);
    }
    if is_jcode_platform_binary(normalized) {
        return Some(AgentKind::Jcode);
    }
    if normalized.starts_with("muse-bin-") {
        return Some(AgentKind::Muse);
    }
    None
}

fn exact_process_to_agent(normalized: &str) -> Option<AgentKind> {
    match normalized {
        "dsb" | "deepseek-build" | "deepseek-build-agent" => Some(AgentKind::Dsb),
        "claude" => Some(AgentKind::Claude),
        "orca" | "orca-dev" | "orca-ide" => Some(AgentKind::ClaudeAgentTeams),
        "codebuddy" | "cbc" => Some(AgentKind::Codebuddy),
        "openclaude" => Some(AgentKind::Openclaude),
        "codex" => Some(AgentKind::Codex),
        "autohand" => Some(AgentKind::Autohand),
        "ante" => Some(AgentKind::Ante),
        "traecli" => Some(AgentKind::Trae),
        "opencode" => Some(AgentKind::Opencode),
        "opencode2" => Some(AgentKind::Opencode2),
        "mimo" => Some(AgentKind::MimoCode),
        "mcode" | "minimax-code" => Some(AgentKind::MinimaxCode),
        "pi" => Some(AgentKind::Pi),
        "omp" => Some(AgentKind::Omp),
        "prime-agent" => Some(AgentKind::PrimeAgent),
        "qodercli" | "qoder" => Some(AgentKind::Qoder),
        "qoderclicn" | "qodercn" => Some(AgentKind::QoderCn),
        "gemini" => Some(AgentKind::Gemini),
        "agy" => Some(AgentKind::Antigravity),
        "aider" => Some(AgentKind::Aider),
        "goose" => Some(AgentKind::Goose),
        "amp" => Some(AgentKind::Amp),
        "kilo" => Some(AgentKind::Kilo),
        "kiro-cli" => Some(AgentKind::Kiro),
        "crush" => Some(AgentKind::Crush),
        "auggie" => Some(AgentKind::Aug),
        "cline" => Some(AgentKind::Cline),
        "freebuff" => Some(AgentKind::Freebuff),
        "codebuff" => Some(AgentKind::Codebuff),
        "command-code" => Some(AgentKind::CommandCode),
        "cn" => Some(AgentKind::Continue),
        "cursor-agent" => Some(AgentKind::Cursor),
        "droid" => Some(AgentKind::Droid),
        "kimi" | "kimi-code" => Some(AgentKind::Kimi),
        "vibe" | "mistral-vibe" => Some(AgentKind::MistralVibe),
        "qwen" => Some(AgentKind::QwenCode),
        "acli" => Some(AgentKind::Rovo),
        "hermes" => Some(AgentKind::Hermes),
        "openclaw" => Some(AgentKind::Openclaw),
        "copilot" => Some(AgentKind::Copilot),
        "grok" => Some(AgentKind::Grok),
        "muse" => Some(AgentKind::Muse),
        "dsh-tui" | "dst" | "dsh" => Some(AgentKind::Dsh),
        "zcode" | "zcode-cli" => Some(AgentKind::Zcode),
        "devin" => Some(AgentKind::Devin),
        "jcode" => Some(AgentKind::Jcode),
        "reasonix" => Some(AgentKind::Reasonix),
        _ => None,
    }
}

fn is_qoder_versioned(normalized: &str, prefix: &str) -> bool {
    normalized
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|ver| ver.chars().next().is_some_and(|c| c.is_ascii_digit()))
}

fn is_jcode_platform_binary(normalized: &str) -> bool {
    let base = normalized.strip_suffix(".bin").unwrap_or(normalized);
    let Some(rest) = base.strip_prefix("jcode-") else {
        return false;
    };
    let Some((os, arch)) = rest.split_once('-') else {
        return false;
    };
    matches!(os, "linux" | "macos" | "freebsd" | "windows") && matches!(arch, "x86_64" | "aarch64")
}
