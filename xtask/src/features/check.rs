//! Matching tests to features: the done-feature ratchet, orphan tests and ignored tests.

use std::collections::BTreeSet;

use super::schema::{Feature, Status};

/// Result of matching the catalogue against the workspace's tests.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Outcome {
    /// Matching tests per feature, in catalogue order.
    pub tests: Vec<(String, Vec<String>)>,
    /// Done features without a matching test.
    pub missing: Vec<String>,
    /// Tests named after a feature ID that is not in the catalogue.
    pub orphans: Vec<String>,
    /// `#[ignore]`d tests.
    pub ignored: Vec<String>,
}

impl Outcome {
    /// Fails on any missing, orphan or ignored test.
    pub(super) fn verdict(&self) -> Result<(), String> {
        let mut problems: Vec<String> = Vec::new();
        for id in &self.missing {
            let prefix = super::schema::test_prefix(id);
            problems.push(format!("{id} is done but has no test named `{prefix}*`"));
        }
        for test in &self.orphans {
            problems.push(format!(
                "test `{test}` is named after a feature id not in features/"
            ));
        }
        for test in &self.ignored {
            problems.push(format!(
                "test `{test}` is #[ignore]d; ignored tests are not allowed"
            ));
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("\n"))
        }
    }
}

/// Matches tests to features by the last path segment of each test name.
pub(super) fn evaluate(features: &[Feature], tests: &[String], ignored: &[String]) -> Outcome {
    let ids: BTreeSet<&str> = features.iter().map(|f| f.id.as_str()).collect();
    let mut outcome = Outcome {
        ignored: ignored.to_vec(),
        ..Outcome::default()
    };
    for feature in features {
        let prefix = feature.test_prefix();
        let matched: Vec<String> = tests
            .iter()
            .filter(|t| short_name(t).starts_with(&prefix))
            .cloned()
            .collect();
        if feature.status == Status::Done && matched.is_empty() {
            outcome.missing.push(feature.id.clone());
        }
        outcome.tests.push((feature.id.clone(), matched));
    }
    for test in tests {
        if let Some(id) = feature_id_of(short_name(test))
            && !ids.contains(id.as_str())
        {
            outcome.orphans.push(test.clone());
        }
    }
    outcome
}

/// The feature ID a test name claims, if it starts with `<area>_<nnn>_` (`ws_001_x` -> `WS-001`).
pub(super) fn feature_id_of(test: &str) -> Option<String> {
    let mut parts = test.splitn(3, '_');
    let area = parts.next()?;
    let num = parts.next()?;
    parts.next()?;
    let area_ok = !area.is_empty() && area.bytes().all(|b| b.is_ascii_lowercase());
    let num_ok = num.len() == 3 && num.bytes().all(|b| b.is_ascii_digit());
    (area_ok && num_ok).then(|| format!("{}-{num}", area.to_ascii_uppercase()))
}

fn short_name(test: &str) -> &str {
    test.rsplit("::").next().unwrap_or(test)
}

/// Extracts test names from libtest `--list --format terse` output (`name: test`).
pub(super) fn parse_test_list(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::schema::parse_all;
    use super::super::schema::tests::{SAMPLE, src};
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn done() -> Vec<Feature> {
        parse_all(&src(&format!("{SAMPLE}status = \"done\"\n"))).unwrap()
    }

    #[test]
    fn parses_terse_list_output() {
        let out = "tests::ws_001_creates: test\nbench_x: benchmark\nother: test\n";
        assert_eq!(parse_test_list(out), ["tests::ws_001_creates", "other"]);
    }

    #[test]
    fn done_feature_with_a_test_passes() {
        let outcome = evaluate(&done(), &names(&["a::ws_001_creates", "a::other"]), &[]);
        assert_eq!(outcome.tests[0].1, ["a::ws_001_creates"]);
        assert!(outcome.verdict().is_ok());
    }

    #[test]
    fn done_feature_without_a_test_fails() {
        let tests = names(&["ws_001::not_this", "a::ws_0011_nope"]);
        let outcome = evaluate(&done(), &tests, &[]);
        let err = outcome.verdict().unwrap_err();
        assert!(
            err.contains("WS-001 is done but has no test named `ws_001_*`"),
            "{err}"
        );
    }

    #[test]
    fn planned_feature_without_a_test_passes() {
        let planned = parse_all(&src(SAMPLE)).unwrap();
        assert!(evaluate(&planned, &[], &[]).verdict().is_ok());
    }

    #[test]
    fn orphan_test_fails() {
        let outcome = evaluate(&done(), &names(&["a::ws_001_ok", "a::ws_999_gone"]), &[]);
        assert_eq!(outcome.orphans, ["a::ws_999_gone"]);
        assert!(outcome.verdict().unwrap_err().contains("a::ws_999_gone"));
    }

    #[test]
    fn ignored_test_fails() {
        let outcome = evaluate(&[], &[], &names(&["a::slow"]));
        assert!(
            outcome
                .verdict()
                .unwrap_err()
                .contains("`a::slow` is #[ignore]d")
        );
    }

    #[test]
    fn feature_ids_from_test_names() {
        assert_eq!(feature_id_of("ws_001_creates").as_deref(), Some("WS-001"));
        assert_eq!(feature_id_of("boot_001_x").as_deref(), Some("BOOT-001"));
        assert_eq!(feature_id_of("ws_001"), None);
        assert_eq!(feature_id_of("ws_01_x"), None);
        assert_eq!(feature_id_of("parses_terse_list_output"), None);
        assert_eq!(feature_id_of("steps_run_in_order"), None);
    }
}
