//! Edit distance and command/flag typo suggestion helpers.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::spec::CommandSpec;

const SUGGESTION_THRESHOLD: usize = 3;
const MAX_SUGGESTIONS: usize = 3;
// Distance 1 recovers `remov` -> `remove` without suggesting deletion for `move`.
const DESTRUCTIVE_INTENT_THRESHOLD: usize = 1;

/// Recovery payload attached to unknown-command [`crate::args::CliError`]s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandErrorData {
    /// Suggested valid command paths within the edit-distance threshold.
    pub suggestions: Vec<String>,
    /// Human-readable next steps for recovering from the error.
    pub next_steps: Vec<String>,
}

/// Recovery payload attached to unknown-flag [`crate::args::CliError`]s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlagErrorData {
    /// Sorted list of valid flag names (without leading `--`).
    pub valid_flags: Vec<String>,
    /// Suggested valid flag names within the edit-distance threshold.
    pub suggestions: Vec<String>,
    /// Human-readable next steps for recovering from the error.
    pub next_steps: Vec<String>,
}

/// Computes the Levenshtein edit distance between two strings in Unicode scalar values.
pub fn levenshtein(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let m = a_chars.len();
    let n = b_chars.len();
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }

    let mut previous: Vec<usize> = (0..=n).collect();
    let mut current: Vec<usize> = vec![0; n + 1];

    for (i, &ac) in a_chars.iter().enumerate() {
        current[0] = i + 1;
        for (j, &bc) in b_chars.iter().enumerate() {
            let cost = usize::from(ac != bc);
            let del = previous[j + 1] + 1;
            let ins = current[j] + 1;
            let sub = previous[j] + cost;
            current[j + 1] = del.min(ins).min(sub);
        }
        std::mem::swap(&mut previous, &mut current);
    }

    previous[n]
}

fn final_token(path: &[&'static str]) -> &'static str {
    // Only called on static paths in CommandSpec; empty fallback is safe.
    path.last().copied().unwrap_or("")
}

fn destructive_verb_families(
    specs: &[CommandSpec],
) -> BTreeMap<&'static str, BTreeSet<&'static str>> {
    let mut families: BTreeMap<&'static str, BTreeSet<&'static str>> = BTreeMap::new();
    for spec in specs {
        if !spec.destructive {
            continue;
        }
        let verbs: Vec<&'static str> = spec.paths().into_iter().map(final_token).collect();
        let mut family = BTreeSet::new();
        for &verb in &verbs {
            if let Some(existing) = families.get(verb) {
                family.extend(existing.iter().copied());
            } else {
                family.insert(verb);
            }
        }
        for &verb in &family {
            families.insert(verb, family.clone());
        }
    }
    families
}

fn intends_destruction(input_token: &str, verbs: Option<&BTreeSet<&'static str>>) -> bool {
    let Some(verbs) = verbs else {
        return false;
    };
    let input_len = input_token.chars().count();
    for &verb in verbs {
        let verb_len = verb.chars().count();
        if input_len.abs_diff(verb_len) <= DESTRUCTIVE_INTENT_THRESHOLD
            && levenshtein(input_token, verb) <= DESTRUCTIVE_INTENT_THRESHOLD
        {
            return true;
        }
    }
    false
}

fn rank_by_distance(mut scored: Vec<(String, usize)>) -> Vec<String> {
    scored.retain(|(_, distance)| *distance > 0 && *distance <= SUGGESTION_THRESHOLD);
    scored.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    scored
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(label, _)| label)
        .collect()
}

/// Suggests up to 3 valid command paths matching `command_path` within edit distance 3.
pub fn suggest_commands(specs: &[CommandSpec], command_path: &[String]) -> Vec<String> {
    let input = command_path.join(" ");
    let input_len = input.chars().count();
    let input_last = command_path.last().map_or("", String::as_str);
    let families = destructive_verb_families(specs);
    let mut seen = BTreeSet::new();
    let mut scored = Vec::new();

    for spec in specs {
        if spec.hidden {
            continue;
        }
        if spec.destructive
            && !intends_destruction(input_last, families.get(final_token(spec.path)))
        {
            continue;
        }
        for path in spec.paths() {
            let candidate = if command_path.len() == 1 && !path.is_empty() {
                &path[..1]
            } else {
                path
            };
            if candidate.len() != command_path.len() {
                continue;
            }
            let joined = candidate.join(" ");
            if !seen.insert(joined.clone()) {
                continue;
            }
            if input_len.abs_diff(joined.chars().count()) <= SUGGESTION_THRESHOLD {
                let distance = levenshtein(&input, &joined);
                scored.push((joined, distance));
            }
        }
    }

    rank_by_distance(scored)
}

fn terminal_flag_suggestion(specs: &[CommandSpec], command_path: &[String]) -> Option<String> {
    let handle_index = command_path.iter().position(|t| t.starts_with("term_"))?;
    if handle_index < 1 {
        return None;
    }
    let parent = &command_path[..handle_index];
    let spec = specs.iter().find(|candidate| {
        !candidate.hidden
            && candidate.paths().into_iter().any(|path| {
                path.len() == parent.len() && path.iter().zip(parent).all(|(a, b)| *a == b)
            })
    })?;
    if spec.allowed_flags.contains(&"terminal") {
        Some(format!("{} --terminal <handle>", parent.join(" ")))
    } else {
        None
    }
}

/// Builds recovery suggestions and next steps for an unrecognized command path.
pub fn unknown_command_data(specs: &[CommandSpec], command_path: &[String]) -> CommandErrorData {
    let mut suggestions = Vec::new();
    if let Some(terminal_hint) = terminal_flag_suggestion(specs, command_path) {
        suggestions.push(terminal_hint);
    }
    suggestions.extend(suggest_commands(specs, command_path));
    suggestions.truncate(MAX_SUGGESTIONS);

    let next_steps = if suggestions.is_empty() {
        Vec::new()
    } else {
        let joined = suggestions
            .iter()
            .map(|path| format!("sorcar {path}"))
            .collect::<Vec<_>>()
            .join(", ");
        vec![format!("Did you mean: {joined}")]
    };

    CommandErrorData {
        suggestions,
        next_steps,
    }
}

fn suggest_flags(flag: &str, valid_flags: &[String]) -> Vec<String> {
    let flag_len = flag.chars().count();
    let mut scored = Vec::new();
    for candidate in valid_flags {
        if flag_len.abs_diff(candidate.chars().count()) <= SUGGESTION_THRESHOLD {
            scored.push((candidate.clone(), levenshtein(flag, candidate)));
        }
    }
    let ranked = rank_by_distance(scored);
    if flag == "from" && valid_flags.iter().any(|f| f == "terminal") {
        let mut out = vec!["terminal".to_string()];
        for name in ranked {
            if name != "terminal" {
                out.push(name);
            }
        }
        out.truncate(MAX_SUGGESTIONS);
        return out;
    }
    ranked
}

/// Builds recovery data for an unrecognized flag on a command.
pub fn unknown_flag_data(flag: &str, valid_flags: &[String]) -> FlagErrorData {
    let mut sorted_valid = valid_flags.to_vec();
    sorted_valid.sort();
    sorted_valid.dedup();

    let suggestions = suggest_flags(flag, &sorted_valid);
    let mut next_steps = Vec::new();
    if !suggestions.is_empty() {
        let joined = suggestions
            .iter()
            .map(|name| format!("--{name}"))
            .collect::<Vec<_>>()
            .join(", ");
        next_steps.push(format!("Did you mean: {joined}"));
    }
    let valid_joined = sorted_valid
        .iter()
        .map(|name| format!("--{name}"))
        .collect::<Vec<_>>()
        .join(", ");
    next_steps.push(format!("Valid flags: {valid_joined}"));

    FlagErrorData {
        valid_flags: sorted_valid,
        suggestions,
        next_steps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::COMMAND_SPECS;

    #[test]
    fn levenshtein_basic_cases() {
        assert_eq!(levenshtein("", ""), 0);
        assert_eq!(levenshtein("abc", ""), 3);
        assert_eq!(levenshtein("", "abc"), 3);
        assert_eq!(levenshtein("workspce", "workspace"), 1);
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("café", "cafe"), 1);
    }

    #[test]
    fn destructive_intent_guard() {
        // `workspace move` must not suggest destructive `workspace rm`.
        let suggestions = suggest_commands(
            COMMAND_SPECS,
            &["workspace".to_string(), "move".to_string()],
        );
        assert!(!suggestions.iter().any(|s| s == "workspace rm"));

        // `workspace remov` (distance 1 from alias `remove`) does suggest removal.
        let remove_suggestions = suggest_commands(
            COMMAND_SPECS,
            &["workspace".to_string(), "remov".to_string()],
        );
        assert!(remove_suggestions.iter().any(|s| s == "workspace remove"));
    }

    #[test]
    fn flag_suggestions_sorted_and_capped() {
        let valid = vec![
            "project".to_string(),
            "json".to_string(),
            "help".to_string(),
        ];
        let data = unknown_flag_data("projct", &valid);
        assert_eq!(data.valid_flags, vec!["help", "json", "project"]);
        assert_eq!(data.suggestions, vec!["project"]);
        assert_eq!(
            data.next_steps,
            vec![
                "Did you mean: --project",
                "Valid flags: --help, --json, --project"
            ]
        );
    }
}
