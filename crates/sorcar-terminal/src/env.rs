//! Environment construction for spawned terminal processes.

use std::collections::HashMap;

/// Builds a child environment from inherited variables and terminal-specific defaults.
///
/// The parent's `NO_COLOR` value is removed, and a terminal-only `FORCE_COLOR=0` is cleared.
/// Existing `LANG` and `TERM` values are retained; the terminal identity and color environment
/// are always set to Sorcar's values.
pub fn build_pty_environment(
    parent: &HashMap<String, String>,
    handle: &str,
) -> HashMap<String, String> {
    build_pty_environment_with(parent, &HashMap::new(), handle)
}

/// Builds a child environment with explicit per-terminal overrides.
///
/// Overrides apply after inherited variables, while Sorcar's terminal identity variables and
/// defaults are applied afterward. `NO_COLOR` and `FORCE_COLOR=0` are removed even when present
/// in the overrides.
pub fn build_pty_environment_with(
    parent: &HashMap<String, String>,
    overrides: &HashMap<String, String>,
    handle: &str,
) -> HashMap<String, String> {
    let mut child = parent.clone();
    child.extend(overrides.clone());
    child.remove("NO_COLOR");
    if child.get("FORCE_COLOR").is_some_and(|value| value == "0") {
        child.remove("FORCE_COLOR");
    }
    child.insert("TERM".to_owned(), "xterm-256color".to_owned());
    child.insert("COLORTERM".to_owned(), "truecolor".to_owned());
    child.insert("TERM_PROGRAM".to_owned(), "sorcar".to_owned());
    child.insert("SORCAR_TERMINAL_HANDLE".to_owned(), handle.to_owned());
    child
        .entry("LANG".to_owned())
        .or_insert_with(|| "en_US.UTF-8".to_owned());
    child
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_003_env_sets_terminal_identity_and_color_defaults() {
        let child = build_pty_environment(&HashMap::new(), "term-123");
        assert_eq!(
            child.get("TERM").map(String::as_str),
            Some("xterm-256color")
        );
        assert_eq!(
            child.get("COLORTERM").map(String::as_str),
            Some("truecolor")
        );
        assert_eq!(
            child.get("TERM_PROGRAM").map(String::as_str),
            Some("sorcar")
        );
        assert_eq!(
            child.get("SORCAR_TERMINAL_HANDLE").map(String::as_str),
            Some("term-123")
        );
    }

    #[test]
    fn term_003_env_removes_no_color_and_supplies_lang_when_unset() {
        let parent = HashMap::from([("NO_COLOR".to_owned(), "1".to_owned())]);
        let child = build_pty_environment(&parent, "h");
        assert!(!child.contains_key("NO_COLOR"));
        assert_eq!(child.get("LANG").map(String::as_str), Some("en_US.UTF-8"));
    }

    #[test]
    fn term_003_env_preserves_parent_lang() {
        let parent = HashMap::from([("LANG".to_owned(), "C.UTF-8".to_owned())]);
        let child = build_pty_environment(&parent, "h");
        assert_eq!(child.get("LANG").map(String::as_str), Some("C.UTF-8"));
    }

    #[test]
    fn term_003_env_applies_explicit_overrides_before_sorcar_identity() {
        let parent = HashMap::from([
            ("CUSTOM".to_owned(), "parent".to_owned()),
            ("TERM_PROGRAM".to_owned(), "other".to_owned()),
        ]);
        let overrides = HashMap::from([
            ("CUSTOM".to_owned(), "override".to_owned()),
            ("TERM_PROGRAM".to_owned(), "override".to_owned()),
        ]);
        let child = build_pty_environment_with(&parent, &overrides, "h");
        assert_eq!(child.get("CUSTOM").map(String::as_str), Some("override"));
        assert_eq!(
            child.get("TERM_PROGRAM").map(String::as_str),
            Some("sorcar")
        );
    }
}
