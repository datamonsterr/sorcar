//! Rules for `.config/nextest.toml` (QUAL-040).

use toml::Value;

use super::{Report, Violation};

/// The test group for tests that start a real SO supervisor.
pub(super) const SO_GROUP: &str = "so-supervisor";

fn get<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, k| v.get(*k))
}

/// Checks the nextest configuration.
pub(super) fn check(file: &str, text: &str) -> Result<Vec<Violation>, String> {
    let doc: Value = toml::from_str(text).map_err(|e| format!("{file}: invalid TOML: {e}"))?;
    let mut r = Report::new(file, text);

    let slow = get(&doc, &["profile", "default", "slow-timeout"]);
    let period = slow.and_then(|s| s.get("period")).and_then(Value::as_str);
    let after = slow
        .and_then(|s| s.get("terminate-after"))
        .and_then(Value::as_integer);
    if period != Some("10s") || after != Some(3) {
        r.at(
            "[profile.default]",
            "nextest-timeout",
            "profile.default must set slow-timeout = { period = \"10s\", terminate-after = 3 }",
        );
    }
    // One round reports every failure (ADR-0004 item 5), locally (`default`) and in CI.
    if get(&doc, &["profile", "default", "fail-fast"]).and_then(Value::as_bool) != Some(false) {
        r.at(
            "[profile.default]",
            "nextest-fail-fast",
            "profile.default must set fail-fast = false",
        );
    }
    if get(&doc, &["profile", "ci", "fail-fast"]).and_then(Value::as_bool) != Some(false) {
        r.at(
            "[profile.ci]",
            "nextest-ci",
            "profile.ci must set fail-fast = false",
        );
    }
    if get(&doc, &["profile", "ci", "junit", "path"])
        .and_then(Value::as_str)
        .is_none()
    {
        r.at(
            "[profile.ci",
            "nextest-ci",
            "profile.ci must write a JUnit report (junit.path)",
        );
    }
    let threads = get(&doc, &["test-groups", SO_GROUP, "max-threads"]).and_then(Value::as_integer);
    if threads != Some(2) {
        r.at(
            "[test-groups]",
            "nextest-group",
            format!("test group `{SO_GROUP}` must set max-threads = 2"),
        );
    }
    let assigned = get(&doc, &["profile", "default", "overrides"])
        .and_then(Value::as_array)
        .is_some_and(|o| {
            o.iter().any(|e| {
                e.get("test-group").and_then(Value::as_str) == Some(SO_GROUP)
                    && e.get("filter").and_then(Value::as_str).is_some()
            })
        });
    if !assigned {
        r.at(
            "[[profile.default.overrides]]",
            "nextest-group",
            format!("a profile.default override must put the SO-backed tests in `{SO_GROUP}`"),
        );
    }
    Ok(r.found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"[profile.default]
fail-fast = false
slow-timeout = { period = "10s", terminate-after = 3 }

[test-groups]
so-supervisor = { max-threads = 2 }

[[profile.default.overrides]]
filter = "package(sorcar-so)"
test-group = "so-supervisor"

[profile.ci]
fail-fast = false

[profile.ci.junit]
path = "junit.xml"
"#;

    fn rules(text: &str) -> Vec<String> {
        check("n.toml", text)
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn qual_040_a_compliant_config_passes() {
        assert!(rules(GOOD).is_empty(), "{:?}", rules(GOOD));
    }

    #[test]
    fn qual_040_default_profile_needs_the_slow_timeout() {
        let text = GOOD.replace("terminate-after = 3", "terminate-after = 9");
        assert_eq!(
            rules(&text),
            [
                "n.toml:1: nextest-timeout: profile.default must set slow-timeout = { period = \"10s\", terminate-after = 3 }"
            ]
        );
    }

    #[test]
    fn qual_040_ci_profile_runs_everything_and_writes_junit() {
        let text = GOOD.replace(
            "[profile.ci]\nfail-fast = false",
            "[profile.ci]\nfail-fast = true",
        );
        assert_eq!(
            rules(&text),
            ["n.toml:12: nextest-ci: profile.ci must set fail-fast = false"]
        );
        let text = GOOD.replace("[profile.ci.junit]\npath = \"junit.xml\"\n", "");
        assert_eq!(
            rules(&text),
            ["n.toml:12: nextest-ci: profile.ci must write a JUnit report (junit.path)"]
        );
    }

    #[test]
    fn qual_055_default_profile_does_not_fail_fast() {
        let text = GOOD.replacen("fail-fast = false\n", "", 1);
        assert_eq!(
            rules(&text),
            ["n.toml:1: nextest-fail-fast: profile.default must set fail-fast = false"]
        );
    }

    #[test]
    fn qual_040_so_tests_share_a_two_thread_group() {
        let text = GOOD.replace("max-threads = 2", "max-threads = 8");
        assert_eq!(
            rules(&text),
            ["n.toml:5: nextest-group: test group `so-supervisor` must set max-threads = 2"]
        );
        let text = GOOD.replace("test-group = \"so-supervisor\"", "test-group = \"other\"");
        assert_eq!(
            rules(&text),
            [
                "n.toml:8: nextest-group: a profile.default override must put the SO-backed tests in `so-supervisor`"
            ]
        );
    }
}
