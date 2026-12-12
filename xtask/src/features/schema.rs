//! The `[[feature]]` schema and its validation.

use std::collections::BTreeMap;

use serde::Deserialize;

/// One `[[feature]]` entry. Unknown keys are rejected.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Feature {
    /// `AREA-NNN`, unique across all files.
    pub id: String,
    pub title: String,
    /// Where the behaviour comes from (an Orca or SO path).
    pub source: String,
    /// Given/when/then acceptance criteria; at least one.
    pub acceptance: Vec<String>,
    /// Testable without a window.
    pub headless: bool,
    pub parity: Parity,
    pub priority: Priority,
    /// Absent means planned.
    #[serde(default)]
    pub status: Status,
}

/// How parity with the reference is established.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Parity {
    /// Tests written from the reference's specification and tests.
    Spec,
    /// rust-anything oracle recordings.
    Oracle,
}

/// Delivery priority.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Priority {
    P0,
    P1,
    P2,
}

impl Priority {
    /// All priorities, in report order.
    pub(crate) const ALL: [Priority; 3] = [Priority::P0, Priority::P1, Priority::P2];

    /// The value as written in the files.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Priority::P0 => "p0",
            Priority::P1 => "p1",
            Priority::P2 => "p2",
        }
    }
}

/// Implementation status: the test ratchet applies only to `done`.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Status {
    #[default]
    Planned,
    Done,
}

impl Feature {
    /// The area: the ID before the dash (`WS-001` -> `WS`).
    pub(crate) fn area(&self) -> &str {
        self.id
            .split_once('-')
            .map_or(self.id.as_str(), |(area, _)| area)
    }

    /// The prefix its tests must start with: `WS-001` -> `ws_001_`.
    pub(crate) fn test_prefix(&self) -> String {
        test_prefix(&self.id)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FeatureFile {
    #[serde(default)]
    feature: Vec<Feature>,
}

/// Parses `(file name, contents)` pairs and validates IDs, fields and uniqueness.
pub(super) fn parse_all(sources: &[(String, String)]) -> Result<Vec<Feature>, String> {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut features = Vec::new();
    for (name, text) in sources {
        let file: FeatureFile = toml::from_str(text).map_err(|e| format!("{name}: {e}"))?;
        for feature in file.feature {
            validate(&feature).map_err(|e| format!("{name}: {e}"))?;
            if let Some(other) = seen.insert(feature.id.clone(), name.clone()) {
                return Err(format!(
                    "{name}: duplicate feature id {} (also in {other})",
                    feature.id
                ));
            }
            features.push(feature);
        }
    }
    Ok(features)
}

fn validate(feature: &Feature) -> Result<(), String> {
    if !is_valid_id(&feature.id) {
        return Err(format!(
            "invalid feature id `{}`: expected AREA-NNN",
            feature.id
        ));
    }
    for (field, value) in [("title", &feature.title), ("source", &feature.source)] {
        if value.trim().is_empty() {
            return Err(format!("{}: `{field}` is empty", feature.id));
        }
    }
    if feature.acceptance.is_empty() || feature.acceptance.iter().any(|a| a.trim().is_empty()) {
        return Err(format!(
            "{}: `acceptance` needs at least one non-empty entry",
            feature.id
        ));
    }
    Ok(())
}

/// `AREA-NNN`: one or more ASCII capitals, a dash, exactly three digits.
pub(super) fn is_valid_id(id: &str) -> bool {
    match id.split_once('-') {
        Some((area, num)) => {
            !area.is_empty()
                && area.bytes().all(|b| b.is_ascii_uppercase())
                && num.len() == 3
                && num.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    }
}

/// `WS-001` -> `ws_001_`.
pub(super) fn test_prefix(id: &str) -> String {
    format!("{}_", id.to_ascii_lowercase().replace('-', "_"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SAMPLE: &str = r#"
[[feature]]
id = "WS-001"
title = "Create a git worktree workspace"
source = "orca: src/main/workspaces"
acceptance = ["given a repo, when I create a workspace, then a worktree exists"]
headless = true
parity = "spec"
priority = "p0"
"#;

    pub(crate) fn src(text: &str) -> Vec<(String, String)> {
        vec![("a.toml".to_string(), text.to_string())]
    }

    #[test]
    fn parses_a_feature_with_status_defaulting_to_planned() {
        let features = parse_all(&src(SAMPLE)).unwrap();
        assert_eq!(features.len(), 1);
        assert_eq!(features[0].status, Status::Planned);
        assert_eq!(features[0].priority, Priority::P0);
        assert_eq!(features[0].area(), "WS");
        let done = parse_all(&src(&format!("{SAMPLE}status = \"done\"\n"))).unwrap();
        assert_eq!(done[0].status, Status::Done);
    }

    #[test]
    fn rejects_unknown_keys_and_bad_values() {
        assert!(parse_all(&src(&format!("{SAMPLE}owner = \"x\"\n"))).is_err());
        assert!(parse_all(&src(&format!("{SAMPLE}status = \"wip\"\n"))).is_err());
        assert!(parse_all(&src(&SAMPLE.replace("\"p0\"", "\"p9\""))).is_err());
        assert!(parse_all(&src(&SAMPLE.replace("\"spec\"", "\"vibes\""))).is_err());
        assert!(parse_all(&src(&SAMPLE.replace("priority = \"p0\"\n", ""))).is_err());
        assert!(parse_all(&src(&SAMPLE.replace("[\"given", "[\"  \", \"given"))).is_err());
    }

    #[test]
    fn rejects_bad_id_format() {
        let err = parse_all(&src(&SAMPLE.replace("WS-001", "ws-1"))).unwrap_err();
        assert!(err.contains("invalid feature id"), "{err}");
        assert!(is_valid_id("BOOT-001"));
        assert!(!is_valid_id("WS-01"));
        assert!(!is_valid_id("Ws-001"));
        assert!(!is_valid_id("WS001"));
    }

    #[test]
    fn rejects_duplicate_ids_across_files() {
        let sources = vec![
            ("a.toml".to_string(), SAMPLE.to_string()),
            ("b.toml".to_string(), SAMPLE.to_string()),
        ];
        let err = parse_all(&sources).unwrap_err();
        assert!(err.contains("duplicate feature id WS-001"), "{err}");
    }

    #[test]
    fn prefix_from_id() {
        assert_eq!(test_prefix("WS-001"), "ws_001_");
        assert_eq!(test_prefix("BOOT-001"), "boot_001_");
    }
}
