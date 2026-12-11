//! Interpreter argv scanning and node/python entrypoint resolution.
//!
//! Ported from Orca's `agent-command-line-entrypoint.ts`,
//! `agent-node-entrypoint-identities.ts`, and `agent-node-package-entrypoints.ts`.

use super::catalog::{AgentKind, agent_for_normalized_process};
use super::recognition::{normalize_process_name, recognize_agent_process, strip_outer_quotes};

const PROCESS_EXTENSIONS: &[&str] = &[".exe", ".cmd", ".bat", ".ps1"];
const PYTHON_SCRIPT_EXTENSIONS: &[&str] = &[".py", ".pyw"];
const PYTHON_SCRIPT_ENTRYPOINT_DIRS: &[&str] = &["/bin/", "/scripts/", "/site-packages/"];

const NODE_INTERPRETER_OPTIONS_WITH_VALUE: &[&str] = &[
    "-r",
    "--require",
    "--import",
    "--loader",
    "--experimental-loader",
];

const SHELL_LONG_OPTIONS_WITH_VALUE: &[&str] = &["--rcfile", "--init-file"];
const NODE_INLINE_SOURCE_OPTIONS: &[&str] =
    &["-e", "--eval", "-p", "--print", "-pe", "-c", "--check"];

#[derive(Debug)]
pub(crate) enum ScanResult {
    Entrypoint {
        token: String,
        index: usize,
        python_module: bool,
    },
    InlineSource {
        index: usize,
    },
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum InterpreterOption {
    Inline,
    Module,
    Value,
    Flag,
    Unknown,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum InterpreterFamily {
    Node,
    Python,
    PowerShell,
    Fish,
    Shell,
}

/// Tokenizes a command line respecting single/double quotes and backslash escapes.
pub fn tokenize_command_line(command_line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut chars = command_line.chars().peekable();

    while let Some(ch) = chars.next() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\'
            && quote != Some('\'')
            && let Some(&next) = chars.peek()
            && (next.is_whitespace() || next == '"' || next == '\'' || next == '\\')
        {
            escaped = true;
            continue;
        }
        if (ch == '"' || ch == '\'') && quote.is_none() {
            quote = Some(ch);
            continue;
        }
        if quote == Some(ch) {
            quote = None;
            continue;
        }
        if ch.is_whitespace() && quote.is_none() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(ch);
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub(crate) fn comparable_path(token: &str) -> String {
    let lowered = strip_outer_quotes(token.trim())
        .replace('\\', "/")
        .to_lowercase();
    let prefix_len = lowered.bytes().take_while(|&b| b == b'/').count();
    let prefix = &lowered[..prefix_len];
    let mut segments: Vec<&str> = Vec::new();
    for segment in lowered[prefix_len..].split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." && segments.last().is_some_and(|&last| last != "..") {
            segments.pop();
            continue;
        }
        segments.push(segment);
    }
    format!("{prefix}{}", segments.join("/"))
}

pub(crate) fn is_python_process(normalized: &str) -> bool {
    let Some(rest) = normalized.strip_prefix("python") else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let mut saw_digit = false;
    let mut prev_dot = false;
    for b in rest.bytes() {
        if b.is_ascii_digit() {
            saw_digit = true;
            prev_dot = false;
        } else if b == b'.' && saw_digit && !prev_dot {
            prev_dot = true;
        } else {
            return false;
        }
    }
    saw_digit && !prev_dot
}

fn is_interpreter_process_name(normalized: &str) -> bool {
    matches!(
        normalized,
        "node" | "python" | "python3" | "bash" | "zsh" | "sh" | "fish" | "pwsh" | "powershell"
    ) || is_python_process(normalized)
}

fn interpreter_family(interpreter: &str) -> InterpreterFamily {
    if interpreter == "node" {
        InterpreterFamily::Node
    } else if interpreter == "pwsh" || interpreter == "powershell" {
        InterpreterFamily::PowerShell
    } else if interpreter == "fish" {
        InterpreterFamily::Fish
    } else if is_python_process(interpreter) {
        InterpreterFamily::Python
    } else {
        InterpreterFamily::Shell
    }
}

fn classify_short_options(letters: &str, family: InterpreterFamily) -> InterpreterOption {
    if family == InterpreterFamily::Shell {
        if letters.contains('c') {
            return InterpreterOption::Inline;
        }
        return if letters.contains('o') || letters.contains('O') {
            InterpreterOption::Value
        } else {
            InterpreterOption::Flag
        };
    }

    let match_pos = match family {
        InterpreterFamily::Python => letters.find(['c', 'm', 'W', 'X']),
        InterpreterFamily::Fish => letters.find(['c', 'C', 'p', 'd', 'f', 'D', 'o']),
        _ => None,
    };
    let Some(pos) = match_pos else {
        return InterpreterOption::Flag;
    };
    let matched = letters.as_bytes()[pos];
    if matched == b'c' {
        return InterpreterOption::Inline;
    }
    if matched == b'm' {
        return InterpreterOption::Module;
    }
    if pos + 1 < letters.len() {
        InterpreterOption::Flag
    } else {
        InterpreterOption::Value
    }
}

fn classify_named_option(token: &str, with_value: &[&str]) -> InterpreterOption {
    if token.contains('=') {
        InterpreterOption::Flag
    } else if with_value.contains(&token) {
        InterpreterOption::Value
    } else {
        InterpreterOption::Unknown
    }
}

fn is_powershell_inline_source_option(token: &str) -> bool {
    let name = token
        .strip_prefix("--")
        .or_else(|| token.strip_prefix('-'))
        .unwrap_or(token)
        .to_ascii_lowercase();
    !name.is_empty()
        && ("command".starts_with(&name)
            || "encodedcommand".starts_with(&name)
            || matches!(name.as_str(), "ec" | "cwa" | "commandwithargs"))
}

fn classify_interpreter_option(
    token: &str,
    family: InterpreterFamily,
) -> Option<InterpreterOption> {
    if token.len() < 2
        || !(token.starts_with('-')
            || (family == InterpreterFamily::Shell && token.starts_with('+')))
    {
        return None;
    }
    if family == InterpreterFamily::Node {
        let name = token.split('=').next().unwrap_or(token);
        return Some(if NODE_INLINE_SOURCE_OPTIONS.contains(&name) {
            InterpreterOption::Inline
        } else {
            classify_named_option(token, NODE_INTERPRETER_OPTIONS_WITH_VALUE)
        });
    }
    if family == InterpreterFamily::PowerShell {
        return Some(if is_powershell_inline_source_option(token) {
            InterpreterOption::Inline
        } else {
            InterpreterOption::Unknown
        });
    }
    if !token.starts_with("--") {
        return Some(classify_short_options(&token[1..], family));
    }
    if family == InterpreterFamily::Python {
        return Some(if token == "--check-hash-based-pycs" {
            InterpreterOption::Value
        } else {
            InterpreterOption::Flag
        });
    }
    if family == InterpreterFamily::Fish
        && (token == "--command" || token.starts_with("--command="))
    {
        return Some(InterpreterOption::Inline);
    }
    Some(classify_named_option(token, SHELL_LONG_OPTIONS_WITH_VALUE))
}

fn token_looks_like_script_path(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    token.contains('/')
        || token.contains('\\')
        || PROCESS_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

pub(crate) fn scan_interpreter_argv(
    tokens: &[String],
    first_normalized: &str,
) -> Option<ScanResult> {
    if !is_interpreter_process_name(first_normalized) {
        return None;
    }
    let family = interpreter_family(first_normalized);
    let mut may_be_option_value = false;
    let mut index = 1usize;
    while index < tokens.len() {
        let token = &tokens[index];
        if token == "--" || (family == InterpreterFamily::Shell && token == "-") {
            let script = tokens.get(index + 1)?;
            return token_looks_like_script_path(script).then(|| ScanResult::Entrypoint {
                token: script.clone(),
                index: index + 1,
                python_module: false,
            });
        }
        if let Some(option) = classify_interpreter_option(token, family) {
            match option {
                InterpreterOption::Inline => {
                    return Some(ScanResult::InlineSource { index: index + 1 });
                }
                InterpreterOption::Module => {
                    let m_pos = token[1..].find('m').map(|p| p + 1).unwrap_or(token.len());
                    let attached = token.get(m_pos + 1..).unwrap_or("");
                    let (module_index, module_name) = if !attached.is_empty() {
                        (index, Some(attached))
                    } else {
                        (index + 1, tokens.get(index + 1).map(String::as_str))
                    };
                    return module_name.map(|name| ScanResult::Entrypoint {
                        token: name.to_owned(),
                        index: module_index,
                        python_module: true,
                    });
                }
                InterpreterOption::Value => {
                    index += 2;
                    may_be_option_value = false;
                    continue;
                }
                InterpreterOption::Flag | InterpreterOption::Unknown => {
                    may_be_option_value = option == InterpreterOption::Unknown;
                    index += 1;
                    continue;
                }
            }
        }
        if token_looks_like_script_path(token) {
            return Some(ScanResult::Entrypoint {
                token: token.clone(),
                index,
                python_module: false,
            });
        }
        if !may_be_option_value {
            return None;
        }
        may_be_option_value = false;
        index += 1;
    }
    None
}

pub(crate) fn recognize_python_entrypoint(token: &str, python_module: bool) -> Option<AgentKind> {
    if python_module {
        if token.is_empty() || token.starts_with('-') {
            return None;
        }
        let normalized = token.split('.').next().unwrap_or("").to_lowercase();
        agent_for_normalized_process(&normalized)
    } else {
        recognize_agent_process(token).or_else(|| recognize_python_script_entrypoint(token))
    }
}

fn recognize_python_script_entrypoint(token: &str) -> Option<AgentKind> {
    let path = comparable_path(token);
    let stem = PYTHON_SCRIPT_EXTENSIONS
        .iter()
        .find_map(|ext| path.strip_suffix(ext))?;
    if !PYTHON_SCRIPT_ENTRYPOINT_DIRS
        .iter()
        .any(|marker| path.contains(marker))
    {
        return None;
    }
    let basename = stem.rsplit('/').next().unwrap_or("");
    agent_for_normalized_process(basename)
}

pub(crate) fn recognize_node_script_entrypoint(token: &str) -> Option<AgentKind> {
    let path = comparable_path(token);
    if let Some(exact) = match_exact_node_entrypoint(&path) {
        return Some(exact);
    }
    let normalized = normalize_process_name(token, true);
    let markers: &[&str] = match normalized.as_str() {
        "codex" => &["node_modules/@openai/codex/"],
        "codebuddy" => &["node_modules/@tencent-ai/codebuddy-code/"],
        "gemini" => &["node_modules/@google/gemini-cli/"],
        "zcode" => &[
            "node_modules/@zcode/cli/",
            "node_modules/zcode-app-cli/vendor/",
        ],
        "dsh-tui" => &["node_modules/@deepseek-harness-tui/dsh-tui/"],
        "dsb" | "deepseek-build" => &["node_modules/@innocarpe/deepseek-build/"],
        _ => return None,
    };
    if markers.iter().any(|marker| path.contains(marker)) {
        agent_for_normalized_process(&normalized)
    } else {
        None
    }
}

fn has_segment_suffix(path: &str, suffix: &str) -> bool {
    path == suffix || path.ends_with(&format!("/{suffix}"))
}

fn match_exact_node_entrypoint(path: &str) -> Option<AgentKind> {
    if has_cursor_versioned_index_js(path) {
        return Some(AgentKind::Cursor);
    }
    if has_segment_suffix(path, "node_modules/@anthropic-ai/claude-code/cli.js") {
        return Some(AgentKind::Claude);
    }
    if has_segment_suffix(
        path,
        "node_modules/@earendil-works/pi-coding-agent/dist/cli.js",
    ) || has_segment_suffix(
        path,
        "node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js",
    ) || has_segment_suffix(
        path,
        "node_modules/@mariozechner/pi-coding-agent/dist/cli.js",
    ) || has_segment_suffix(
        path,
        "node_modules/@mariozechner/pi-coding-agent/dist/bundle/cli.js",
    ) {
        return Some(AgentKind::Pi);
    }
    if has_segment_suffix(path, "node_modules/prime-agent/dist/bundle/cli.js") {
        return Some(AgentKind::PrimeAgent);
    }
    if has_segment_suffix(path, "node_modules/@deepseek-ai/dsh/lib/bin.js") {
        return Some(AgentKind::Dsh);
    }
    if has_segment_suffix(path, "node_modules/@qwen-code/qwen-code/cli-entry.js")
        || has_segment_suffix(path, "node_modules/@qwen-code/qwen-code/cli.js")
        || has_segment_suffix(
            path,
            "node_modules/@qwen-code/qwen-code/scripts/cli-entry.js",
        )
        || has_segment_suffix(path, "node_modules/@qwen-code/qwen-code/dist/cli.js")
        || has_segment_suffix(path, "qwen-code/lib/cli.js")
        || has_segment_suffix(path, "qwen-code/lib/cli-entry.js")
    {
        return Some(AgentKind::QwenCode);
    }
    if has_segment_suffix(path, "node_modules/@moonshot-ai/kimi-code/dist/main.mjs") {
        return Some(AgentKind::Kimi);
    }
    if has_segment_suffix(path, "node_modules/command-code/dist/index.mjs") {
        return Some(AgentKind::CommandCode);
    }
    if has_segment_suffix(path, "node_modules/@minimax-ai/code/cli.js")
        || has_segment_suffix(path, "node_modules/@minimax/code/cli.js")
    {
        return Some(AgentKind::MinimaxCode);
    }
    None
}

fn has_cursor_versioned_index_js(path: &str) -> bool {
    let Some(prefix_removed) = path.strip_suffix("/index.js") else {
        return false;
    };
    let Some((before_version, version)) = prefix_removed.rsplit_once('/') else {
        return false;
    };
    !version.is_empty() && has_segment_suffix(before_version, "cursor-agent/versions")
}

pub(crate) fn is_hermes_inline_bootstrap(
    tokens: &[String],
    first_normalized: &str,
    source_index: usize,
) -> bool {
    if !is_python_process(first_normalized) || source_index >= tokens.len() {
        return false;
    }
    let joined = tokens[source_index..].join(" ");
    contains_word_phrase(&joined, "import hermes_bootstrap")
}

fn contains_word_phrase(haystack: &str, phrase: &str) -> bool {
    let mut start = 0usize;
    while let Some(offset) = haystack[start..].find(phrase) {
        let abs_start = start + offset;
        let abs_end = abs_start + phrase.len();
        let before_ok = haystack[..abs_start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_word_char(c));
        let after_ok = haystack[abs_end..]
            .chars()
            .next()
            .is_none_or(|c| !is_word_char(c));
        if before_ok && after_ok {
            return true;
        }
        start = abs_start + 1;
    }
    false
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
