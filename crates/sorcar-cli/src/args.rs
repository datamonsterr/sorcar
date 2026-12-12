//! Argument parsing, positional normalization, and command/flag validation.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{Value, json};

use crate::spec::{BOOLEAN_FLAGS, CommandSpec, GLOBAL_FLAGS, GLOBAL_SWITCHES};
use crate::suggest::{unknown_command_data, unknown_flag_data};

/// NUL separator used when joining repeated string flag occurrences.
pub const REPEATED_FLAG_SEPARATOR: char = '\0';

/// Parsed value of a CLI flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlagValue {
    /// A string value passed via `--flag value` or `--flag=value`.
    Str(String),
    /// A boolean switch passed without a value (or `--flag=true` on a global switch).
    Switch,
}

/// Result of parsing CLI arguments before validation or dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedArgs {
    /// Positional command tokens (or normalized canonical command path).
    pub command_path: Vec<String>,
    /// Parsed flag values keyed by flag name without leading `--`.
    pub flags: BTreeMap<String, FlagValue>,
    /// Flag names supplied both positionally and via `--flag`.
    pub positional_flag_conflicts: Vec<String>,
}

/// Structured CLI error produced by argument validation or command execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CliError {
    /// Machine-readable error code (for example `"invalid_argument"`).
    pub code: String,
    /// Human-readable error message.
    pub message: String,
    /// Optional structured recovery metadata (such as `nextSteps`).
    pub data: Option<Value>,
}

impl CliError {
    /// Creates a new [`CliError`] with no attached data.
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            data: None,
        }
    }

    /// Creates a new [`CliError`] with structured JSON `data`.
    pub fn with_data(code: impl Into<String>, message: impl Into<String>, data: Value) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            data: Some(data),
        }
    }
}

/// Returns `true` unless the switch value is literally `"false"`.
pub fn is_cli_switch_value_on(value: &str) -> bool {
    value != "false"
}

/// Returns `true` if `flag` is treated as a boolean switch for `spec`.
pub fn is_boolean_flag(flag: &str, spec: Option<&CommandSpec>) -> bool {
    if let Some(spec) = spec {
        if spec.value_flags.contains(&flag) {
            return false;
        }
        if spec.boolean_flags.contains(&flag) {
            return true;
        }
    }
    BOOLEAN_FLAGS.contains(&flag)
}

fn spec_for_path_prefix<'a>(specs: &'a [CommandSpec], path: &[String]) -> Option<&'a CommandSpec> {
    let mut best: Option<(&'a CommandSpec, usize)> = None;
    for spec in specs {
        for candidate in spec.paths() {
            if candidate.len() <= path.len()
                && candidate
                    .iter()
                    .zip(path.iter())
                    .all(|(a, b)| *a == b.as_str())
                && best.is_none_or(|(_, len)| candidate.len() > len)
            {
                best = Some((spec, candidate.len()));
            }
        }
    }
    best.map(|(spec, _)| spec)
}

fn command_path_starts_at(argv: &[String], token_index: usize, path: &[&str]) -> bool {
    let mut cursor = token_index;
    for &part in path {
        while let Some(tok) = argv.get(cursor) {
            let Some(assignment) = tok.strip_prefix("--") else {
                break;
            };
            let flag = assignment.split_once('=').map_or(assignment, |(f, _)| f);
            cursor += if assignment.contains('=') || BOOLEAN_FLAGS.contains(&flag) {
                1
            } else {
                2
            };
        }
        if argv.get(cursor).map(String::as_str) != Some(part) {
            return false;
        }
        cursor += 1;
    }
    true
}

/// Finds the argv index where any known command path starts, skipping leading flags.
pub fn find_cli_command_index(
    argv: &[String],
    command_paths: &[&[&str]],
    known_value_flags: &[&str],
) -> Option<usize> {
    let starts_command_at = |idx: usize| -> bool {
        command_paths
            .iter()
            .any(|path| command_path_starts_at(argv, idx, path))
    };

    let mut index = 0;
    while let Some(token) = argv.get(index) {
        let Some(assignment) = token.strip_prefix("--") else {
            return starts_command_at(index).then_some(index);
        };
        let flag = assignment.split_once('=').map_or(assignment, |(f, _)| f);
        let next = argv.get(index + 1);
        let takes_next = !assignment.contains('=')
            && !BOOLEAN_FLAGS.contains(&flag)
            && next.is_some_and(|n| !n.starts_with("--"))
            && (known_value_flags.contains(&flag)
                || !(starts_command_at(index + 1) && !starts_command_at(index + 2)));
        index += if takes_next { 2 } else { 1 };
    }
    None
}

enum RawFlagEntry {
    Str(String),
    Bool(bool),
}

fn set_flag_value(
    flags: &mut BTreeMap<String, FlagValue>,
    name: &str,
    value: String,
    repeatable: &BTreeSet<&str>,
) {
    match flags.get(name) {
        Some(FlagValue::Switch) if repeatable.contains(name) && !BOOLEAN_FLAGS.contains(&name) => {}
        Some(FlagValue::Str(existing)) if repeatable.contains(name) => {
            let mut combined = existing.clone();
            combined.push(REPEATED_FLAG_SEPARATOR);
            combined.push_str(&value);
            flags.insert(name.to_string(), FlagValue::Str(combined));
        }
        _ => {
            flags.insert(name.to_string(), FlagValue::Str(value));
        }
    }
}

/// Parses raw CLI arguments (excluding the program name) into command path and flags.
pub fn parse_args(argv: &[String], specs: &[CommandSpec]) -> ParsedArgs {
    let mut command_path = Vec::new();
    let mut flag_entries: Vec<(String, RawFlagEntry)> = Vec::new();
    let command_paths: Vec<&[&str]> = specs.iter().flat_map(CommandSpec::paths).collect();
    let command_index = find_cli_command_index(argv, &command_paths, &[]);

    let mut i = 0;
    while i < argv.len() {
        let token = &argv[i];
        let Some(assignment) = token.strip_prefix("--") else {
            command_path.push(token.clone());
            i += 1;
            continue;
        };

        if let Some((name, value)) = assignment.split_once('=') {
            if GLOBAL_SWITCHES.contains(&name) {
                flag_entries.push((
                    name.to_string(),
                    RawFlagEntry::Bool(is_cli_switch_value_on(value)),
                ));
            } else {
                flag_entries.push((name.to_string(), RawFlagEntry::Str(value.to_string())));
            }
            i += 1;
            continue;
        }

        let flag = assignment;
        let spec = spec_for_path_prefix(specs, &command_path);
        if is_boolean_flag(flag, spec) {
            flag_entries.push((flag.to_string(), RawFlagEntry::Bool(true)));
            i += 1;
            continue;
        }
        if command_path.is_empty() && command_index == Some(i + 1) {
            flag_entries.push((flag.to_string(), RawFlagEntry::Bool(true)));
            i += 1;
            continue;
        }
        match argv.get(i + 1) {
            Some(next) if !next.starts_with("--") => {
                flag_entries.push((flag.to_string(), RawFlagEntry::Str(next.clone())));
                i += 2;
            }
            _ => {
                flag_entries.push((flag.to_string(), RawFlagEntry::Bool(true)));
                i += 1;
            }
        }
    }

    let repeatable: BTreeSet<&str> = spec_for_path_prefix(specs, &command_path)
        .map(|s| s.repeatable_flags.iter().copied().collect())
        .unwrap_or_default();

    let mut flags = BTreeMap::new();
    for (name, entry) in flag_entries {
        match entry {
            RawFlagEntry::Str(value) => set_flag_value(&mut flags, &name, value, &repeatable),
            RawFlagEntry::Bool(true) => {
                flags.insert(name, FlagValue::Switch);
            }
            RawFlagEntry::Bool(false) => {
                flags.remove(&name);
            }
        }
    }

    ParsedArgs {
        command_path,
        flags,
        positional_flag_conflicts: Vec::new(),
    }
}

/// Resolves the target command path if help was requested via `help ...` or `--help`.
pub fn resolve_help_path(parsed: &ParsedArgs) -> Option<Vec<String>> {
    if parsed.command_path.first().map(String::as_str) == Some("help") {
        return Some(parsed.command_path[1..].to_vec());
    }
    if parsed.flags.contains_key("help") {
        return Some(parsed.command_path.clone());
    }
    None
}

/// Returns all flags accepted by `spec`, combining [`GLOBAL_FLAGS`] and `spec.allowed_flags`.
pub fn effective_allowed_flags(spec: &CommandSpec) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &flag in GLOBAL_FLAGS.iter().chain(spec.allowed_flags.iter()) {
        if seen.insert(flag) {
            out.push(flag.to_string());
        }
    }
    out
}

/// Returns `true` when `command_path` is a non-empty prefix of at least one command in `specs`.
pub fn is_command_group(specs: &[CommandSpec], command_path: &[String]) -> bool {
    if command_path.is_empty() {
        return false;
    }
    specs.iter().any(|spec| {
        spec.paths().into_iter().any(|candidate| {
            candidate.len() > command_path.len()
                && candidate
                    .iter()
                    .zip(command_path.iter())
                    .all(|(a, b)| *a == b.as_str())
        })
    })
}

/// Maps positional command arguments and aliases onto canonical command paths and flags.
pub fn normalize_command_positionals(specs: &[CommandSpec], parsed: ParsedArgs) -> ParsedArgs {
    for spec in specs {
        if spec.positional_args.is_empty() && spec.aliases.is_empty() {
            continue;
        }
        for base in spec.paths() {
            if parsed.command_path.len() < base.len() {
                continue;
            }
            let positional_count = parsed.command_path.len() - base.len();
            if positional_count > spec.positional_args.len() {
                continue;
            }
            let prefix_matches = parsed
                .command_path
                .iter()
                .zip(base.iter())
                .all(|(a, b)| a.as_str() == *b);
            if !prefix_matches {
                continue;
            }
            let mut flags = parsed.flags.clone();
            let values = &parsed.command_path[base.len()..];
            let provided_positionals: Vec<&str> = values
                .iter()
                .enumerate()
                .map(|(index, _)| spec.positional_args[index.min(spec.positional_args.len() - 1)])
                .collect();
            let positional_flag_conflicts: Vec<String> = provided_positionals
                .iter()
                .filter(|name| flags.contains_key(**name))
                .map(|name| (*name).to_string())
                .collect();
            let repeatable: BTreeSet<&str> = spec.repeatable_flags.iter().copied().collect();
            for (value, &name) in values.iter().zip(provided_positionals.iter()) {
                if !parsed.flags.contains_key(name) {
                    set_flag_value(&mut flags, name, value.clone(), &repeatable);
                }
            }
            return ParsedArgs {
                command_path: spec.path.iter().map(|s| (*s).to_string()).collect(),
                flags,
                positional_flag_conflicts,
            };
        }
    }
    parsed
}

/// Finds the [`CommandSpec`] whose canonical path or alias matches `command_path`.
pub fn find_command_spec<'a>(
    specs: &'a [CommandSpec],
    command_path: &[String],
) -> Option<&'a CommandSpec> {
    specs.iter().find(|spec| {
        spec.paths().into_iter().any(|candidate| {
            candidate.len() == command_path.len()
                && candidate
                    .iter()
                    .zip(command_path.iter())
                    .all(|(a, b)| *a == b.as_str())
        })
    })
}

/// Validates that `parsed` names a known command and only valid, well-typed flags.
pub fn validate_command_and_flags(
    specs: &[CommandSpec],
    parsed: &ParsedArgs,
) -> Result<(), CliError> {
    let Some(spec) = find_command_spec(specs, &parsed.command_path) else {
        let path = parsed.command_path.join(" ");
        if is_command_group(specs, &parsed.command_path) {
            return Err(CliError::with_data(
                "invalid_argument",
                format!("Missing subcommand for: sorcar {path}"),
                json!({
                    "suggestions": [],
                    "nextSteps": [format!("Run `sorcar {path} --help` to list its commands.")],
                }),
            ));
        }
        let data = serde_json::to_value(unknown_command_data(specs, &parsed.command_path)).ok();
        return Err(CliError {
            code: "invalid_argument".to_string(),
            message: format!("Unknown command: {path}"),
            data,
        });
    };

    if !parsed.positional_flag_conflicts.is_empty() {
        let flags_list = parsed
            .positional_flag_conflicts
            .iter()
            .map(|flag| format!("--{flag}"))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(CliError::new(
            "invalid_argument",
            format!("Pass {flags_list} either positionally or as a flag, not both."),
        ));
    }

    for (flag, value) in &parsed.flags {
        let flag_name = flag.as_str();
        let is_global = GLOBAL_FLAGS.contains(&flag_name);
        if !is_global && !spec.allowed_flags.contains(&flag_name) {
            let valid = effective_allowed_flags(spec);
            let data = serde_json::to_value(unknown_flag_data(flag_name, &valid)).ok();
            return Err(CliError {
                code: "invalid_argument".to_string(),
                message: format!("Unknown flag --{flag} for command: {}", spec.path.join(" ")),
                data,
            });
        }
        if is_boolean_flag(flag_name, Some(spec)) {
            if matches!(value, FlagValue::Str(_)) {
                return Err(CliError::new(
                    "invalid_argument",
                    format!("--{flag} does not take a value."),
                ));
            }
        } else if !is_global {
            match value {
                FlagValue::Switch => {
                    return Err(CliError::new(
                        "invalid_argument",
                        format!("Missing value for --{flag}"),
                    ));
                }
                FlagValue::Str(s) if s.is_empty() => {
                    return Err(CliError::new(
                        "invalid_argument",
                        format!("Missing value for --{flag}"),
                    ));
                }
                FlagValue::Str(_) => {}
            }
        }
    }

    Ok(())
}

/// Extracts all non-empty values for a repeatable string flag.
pub fn get_repeated_string_flag(flags: &BTreeMap<String, FlagValue>, name: &str) -> Vec<String> {
    match flags.get(name) {
        Some(FlagValue::Str(s)) if !s.is_empty() => s
            .split(REPEATED_FLAG_SEPARATOR)
            .filter(|entry| !entry.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::COMMAND_SPECS;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn global_switch_last_wins_and_other_values_stay_on() {
        let parsed = parse_args(&argv(&["status", "--json", "--json=false"]), COMMAND_SPECS);
        assert!(!parsed.flags.contains_key("json"));
        assert!(validate_command_and_flags(COMMAND_SPECS, &parsed).is_ok());

        let parsed_on = parse_args(&argv(&["status", "--json=false", "--json"]), COMMAND_SPECS);
        assert_eq!(parsed_on.flags.get("json"), Some(&FlagValue::Switch));

        for arg in ["--json=", "--json=1", "--json=true"] {
            let p = parse_args(&argv(&["status", arg]), COMMAND_SPECS);
            assert_eq!(p.flags.get("json"), Some(&FlagValue::Switch));
        }

        let help_on = parse_args(&argv(&["status", "--help=true"]), COMMAND_SPECS);
        assert_eq!(
            resolve_help_path(&help_on),
            Some(vec!["status".to_string()])
        );

        let help_off = parse_args(&argv(&["status", "--help=false"]), COMMAND_SPECS);
        assert_eq!(resolve_help_path(&help_off), None);
    }

    #[test]
    fn equals_assignment_keeps_dash_prefixed_values() {
        let parsed = parse_args(
            &argv(&["terminal", "send", "--text=--not-a-flag"]),
            COMMAND_SPECS,
        );
        assert_eq!(
            parsed.flags.get("text"),
            Some(&FlagValue::Str("--not-a-flag".to_string()))
        );
        assert!(validate_command_and_flags(COMMAND_SPECS, &parsed).is_ok());
    }

    #[test]
    fn boolean_flag_rejects_value_assignment() {
        let parsed = parse_args(
            &argv(&["terminal", "send", "--text", "hi", "--enter=true"]),
            COMMAND_SPECS,
        );
        let err = validate_command_and_flags(COMMAND_SPECS, &parsed).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        assert_eq!(err.message, "--enter does not take a value.");
    }

    #[test]
    fn pre_command_unknown_flag_does_not_swallow_command() {
        let parsed = parse_args(&argv(&["--bogus", "status"]), COMMAND_SPECS);
        assert_eq!(parsed.command_path, vec!["status"]);
        assert_eq!(parsed.flags.get("bogus"), Some(&FlagValue::Switch));
    }

    #[test]
    fn positional_and_flag_conflict_rejected() {
        let custom = [CommandSpec {
            path: &["demo", "run"],
            aliases: &[],
            summary: "Demo",
            usage: "sorcar demo run <x>",
            allowed_flags: &["x"],
            boolean_flags: &[],
            value_flags: &[],
            repeatable_flags: &[],
            positional_args: &["x"],
            examples: &[],
            notes: &[],
            hidden: false,
            destructive: false,
            method: None,
        }];
        let parsed = normalize_command_positionals(
            &custom,
            parse_args(&argv(&["demo", "run", "one", "--x", "two"]), &custom),
        );
        let err = validate_command_and_flags(&custom, &parsed).unwrap_err();
        assert_eq!(
            err.message,
            "Pass --x either positionally or as a flag, not both."
        );
    }

    #[test]
    fn alias_canonicalizes_to_primary_path() {
        let parsed = normalize_command_positionals(
            COMMAND_SPECS,
            parse_args(
                &argv(&["workspace", "remove", "--workspace", "active"]),
                COMMAND_SPECS,
            ),
        );
        assert_eq!(parsed.command_path, vec!["workspace", "rm"]);
        assert!(validate_command_and_flags(COMMAND_SPECS, &parsed).is_ok());
    }
}
