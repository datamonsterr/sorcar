//! `cargo xtask features`: every feature in `features/*.toml` needs a test named after its ID,
//! and no test in the workspace may be `#[ignore]`d.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::util;

/// One `[[feature]]` entry.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Feature {
    pub id: String,
    pub title: String,
    pub source: String,
    pub acceptance: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FeatureFile {
    #[serde(default)]
    feature: Vec<Feature>,
}

/// Coverage of one feature by test names.
#[derive(Debug, PartialEq, Eq)]
pub struct Coverage<'a> {
    pub feature: &'a Feature,
    pub tests: Vec<String>,
}

/// Runs the check against the real workspace.
pub fn run(root: &Path) -> Result<(), String> {
    let features = load_dir(&root.join("features"))?;
    let tests = list_tests(root, false)?;
    let ignored = list_tests(root, true)?;
    let coverage = coverage(&features, &tests);
    println!("{}", table(&coverage));
    verdict(&coverage, &ignored)
}

/// Parses and validates every `*.toml` file in `dir`, in file-name order.
pub fn load_dir(dir: &Path) -> Result<Vec<Feature>, String> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();
    let mut sources = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        sources.push((path.display().to_string(), text));
    }
    parse_all(&sources)
}

/// Parses `(file name, contents)` pairs and validates IDs, fields and uniqueness.
pub fn parse_all(sources: &[(String, String)]) -> Result<Vec<Feature>, String> {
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
pub fn is_valid_id(id: &str) -> bool {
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

/// The test-name prefix a feature's tests must start with: `WS-001` -> `ws_001_`.
pub fn test_prefix(id: &str) -> String {
    format!("{}_", id.to_ascii_lowercase().replace('-', "_"))
}

/// Matches features to tests by the last path segment of each test name.
pub fn coverage<'a>(features: &'a [Feature], tests: &[String]) -> Vec<Coverage<'a>> {
    features
        .iter()
        .map(|feature| {
            let prefix = test_prefix(&feature.id);
            let tests = tests
                .iter()
                .filter(|t| short_name(t).starts_with(&prefix))
                .cloned()
                .collect();
            Coverage { feature, tests }
        })
        .collect()
}

fn short_name(test: &str) -> &str {
    test.rsplit("::").next().unwrap_or(test)
}

/// A plain-text coverage table.
pub fn table(coverage: &[Coverage<'_>]) -> String {
    let id_w = coverage
        .iter()
        .map(|c| c.feature.id.len())
        .max()
        .unwrap_or(2)
        .max(2);
    let mut out = format!("{:<id_w$}  {:>5}  {:<7}  title\n", "id", "tests", "status");
    for c in coverage {
        let status = if c.tests.is_empty() { "MISSING" } else { "ok" };
        out.push_str(&format!(
            "{:<id_w$}  {:>5}  {:<7}  {}\n",
            c.feature.id,
            c.tests.len(),
            status,
            c.feature.title
        ));
    }
    let covered = coverage.iter().filter(|c| !c.tests.is_empty()).count();
    out.push_str(&format!("{covered}/{} features covered", coverage.len()));
    out
}

/// Fails on uncovered features or ignored tests.
pub fn verdict(coverage: &[Coverage<'_>], ignored: &[String]) -> Result<(), String> {
    let mut problems = Vec::new();
    for c in coverage.iter().filter(|c| c.tests.is_empty()) {
        problems.push(format!(
            "{} has no test named `{}*`",
            c.feature.id,
            test_prefix(&c.feature.id)
        ));
    }
    for test in ignored {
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

/// Lists workspace test names (all targets, no doctests). `ignored` lists only ignored tests.
fn list_tests(root: &Path, ignored: bool) -> Result<Vec<String>, String> {
    let mut args = vec![
        "test",
        "--workspace",
        "--all-targets",
        "--locked",
        "--quiet",
        "--",
    ];
    args.extend(["--list", "--format", "terse"]);
    if ignored {
        args.push("--ignored");
    }
    Ok(parse_test_list(&util::cargo_output(root, &args)?))
}

/// Extracts test names from libtest `--list --format terse` output (`name: test`).
pub fn parse_test_list(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[[feature]]
id = "WS-001"
title = "Create a git worktree workspace"
source = "orca: src/main/workspaces"
acceptance = ["given a repo, when I create a workspace, then a worktree exists"]
"#;

    fn src(text: &str) -> Vec<(String, String)> {
        vec![("a.toml".to_string(), text.to_string())]
    }

    #[test]
    fn parses_a_feature() {
        let features = parse_all(&src(SAMPLE)).unwrap();
        assert_eq!(features.len(), 1);
        assert_eq!(features[0].id, "WS-001");
    }

    #[test]
    fn rejects_unknown_fields_and_bad_ids() {
        assert!(parse_all(&src(&SAMPLE.replace("source", "origin"))).is_err());
        assert!(parse_all(&src(&SAMPLE.replace("WS-001", "ws-1"))).is_err());
        assert!(parse_all(&src(&SAMPLE.replace("[\"given", "[\"  \", \"given"))).is_err());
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
    fn id_format() {
        assert!(is_valid_id("WS-001"));
        assert!(is_valid_id("BOOT-001"));
        assert!(!is_valid_id("WS-01"));
        assert!(!is_valid_id("Ws-001"));
        assert!(!is_valid_id("WS001"));
    }

    #[test]
    fn prefix_from_id() {
        assert_eq!(test_prefix("WS-001"), "ws_001_");
        assert_eq!(test_prefix("BOOT-001"), "boot_001_");
    }

    #[test]
    fn parses_terse_list_output() {
        let out = "tests::ws_001_creates: test\nbench_x: benchmark\nother: test\n";
        assert_eq!(parse_test_list(out), ["tests::ws_001_creates", "other"]);
    }

    #[test]
    fn coverage_matches_on_last_segment_prefix() {
        let features = parse_all(&src(SAMPLE)).unwrap();
        let tests = vec![
            "a::ws_001_creates".to_string(),
            "ws_001::not_this".to_string(),
            "a::ws_0011_nope".to_string(),
        ];
        let cov = coverage(&features, &tests);
        assert_eq!(cov[0].tests, ["a::ws_001_creates"]);
        assert!(verdict(&cov, &[]).is_ok());
        assert!(table(&cov).contains("1/1 features covered"));
    }

    #[test]
    fn missing_test_fails() {
        let features = parse_all(&src(SAMPLE)).unwrap();
        let cov = coverage(&features, &["a::other".to_string()]);
        let err = verdict(&cov, &[]).unwrap_err();
        assert!(err.contains("WS-001 has no test named `ws_001_*`"), "{err}");
        assert!(table(&cov).contains("MISSING"));
    }

    #[test]
    fn ignored_test_fails() {
        let err = verdict(&[], &["a::slow".to_string()]).unwrap_err();
        assert!(err.contains("a::slow"), "{err}");
    }
}
