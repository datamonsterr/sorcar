//! `cargo xtask rules`: verify `docs/rules.toml` entries and prose rule coverage (QUAL-030).

mod prose;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

use crate::allowlist::{Allowlist, Violation};
use crate::{ci, scan};

const ALLOWLIST_NAME: &str = "rules";
const RULES_FILE: &str = "docs/rules.toml";

/// Parsed `docs/rules.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesFile {
    #[serde(default)]
    rule: Vec<Rule>,
}

/// One `[[rule]]` entry in `docs/rules.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    id: String,
    source: String,
    quote: String,
    check: String,
}

/// Runs the `rules` gate step against `root`.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let unchecked = check_repo(root)?;
    println!("rules: all rules and prose lines verified ({unchecked} unchecked allowlisted)");
    Ok(())
}

/// Verifies `docs/rules.toml`, `xtask/allow/rules.txt`, and prose rule coverage under `root`.
/// Returns the number of allowlisted unchecked rules on success.
pub(crate) fn check_repo(root: &Path) -> Result<usize, String> {
    let allowlist = Allowlist::load(root, ALLOWLIST_NAME)?;
    let rules_text = scan::read_to_string(&root.join(RULES_FILE))?;
    let rules = parse_rules(&rules_text)?;
    let test_names = collect_test_names(root)?;
    let step_names: BTreeSet<&'static str> = ci::STEPS.iter().map(|s| s.name()).collect();

    let mut errors = Vec::new();
    let mut unchecked_violations = Vec::new();
    let mut quotes_by_source: BTreeMap<String, Vec<&str>> = BTreeMap::new();

    for rule in &rules {
        check_rule_source_and_quote(root, rule, &mut errors);
        if !rule.quote.is_empty() {
            quotes_by_source
                .entry(rule.source.clone())
                .or_default()
                .push(rule.quote.as_str());
        }
        check_rule_check(
            rule,
            &step_names,
            &test_names,
            &mut errors,
            &mut unchecked_violations,
        );
    }

    if let Err(err) = allowlist.check(ALLOWLIST_NAME, &unchecked_violations) {
        errors.push(err);
    }

    for rel in prose::prose_files(root)? {
        let text = scan::read_to_string(&root.join(&rel))?;
        let quotes = quotes_by_source.get(&rel).map_or(&[][..], Vec::as_slice);
        errors.extend(prose::scan_prose_file(&rel, &text, quotes));
    }

    if errors.is_empty() {
        Ok(unchecked_violations.len())
    } else {
        Err(errors.join("\n"))
    }
}

fn parse_rules(text: &str) -> Result<Vec<Rule>, String> {
    let parsed: RulesFile =
        toml::from_str(text).map_err(|e| format!("invalid {RULES_FILE}: {e}"))?;
    let mut seen = BTreeSet::new();
    for rule in &parsed.rule {
        if !is_valid_rule_id(&rule.id) {
            return Err(format!(
                "{RULES_FILE}: invalid rule id `{}` (expected `RULE-NNN`)",
                rule.id
            ));
        }
        if !seen.insert(rule.id.clone()) {
            return Err(format!("{RULES_FILE}: duplicate rule id `{}`", rule.id));
        }
    }
    Ok(parsed.rule)
}

fn is_valid_rule_id(id: &str) -> bool {
    let Some(num) = id.strip_prefix("RULE-") else {
        return false;
    };
    num.len() == 3 && num.bytes().all(|b| b.is_ascii_digit())
}

fn check_rule_source_and_quote(root: &Path, rule: &Rule, errors: &mut Vec<String>) {
    if rule.quote.is_empty() {
        errors.push(format!(
            "{RULES_FILE}: {}: quote must not be empty",
            rule.id
        ));
        return;
    }
    let path = root.join(&rule.source);
    if !path.is_file() {
        errors.push(format!(
            "{RULES_FILE}: {}: source `{}` does not exist",
            rule.id, rule.source
        ));
        return;
    }
    let text = match scan::read_to_string(&path) {
        Ok(text) => text,
        Err(err) => {
            errors.push(format!("{RULES_FILE}: {}: {err}", rule.id));
            return;
        }
    };
    let matches = text
        .lines()
        .filter(|line| line.contains(&rule.quote))
        .count();
    if matches == 0 {
        errors.push(format!(
            "{RULES_FILE}: {}: quote `{}` not found in `{}`",
            rule.id, rule.quote, rule.source
        ));
    } else if matches > 1 {
        errors.push(format!(
            "{RULES_FILE}: {}: quote `{}` occurs on {matches} lines of `{}` (expected 1)",
            rule.id, rule.quote, rule.source
        ));
    }
}

fn check_rule_check(
    rule: &Rule,
    step_names: &BTreeSet<&'static str>,
    test_names: &BTreeSet<String>,
    errors: &mut Vec<String>,
    unchecked: &mut Vec<Violation>,
) {
    if rule.check.is_empty() {
        unchecked.push(Violation::new(
            &rule.id,
            format!(
                "{RULES_FILE}: {}: rule has no check yet (`check = \"\"`)",
                rule.id
            ),
        ));
        return;
    }
    if !step_names.contains(rule.check.as_str()) && !test_names.contains(&rule.check) {
        errors.push(format!(
            "{RULES_FILE}: {}: unknown check `{}` (not a gate step or workspace test)",
            rule.id, rule.check
        ));
    }
}

/// Statically collects test function names from `.rs` files under `crates/` and `xtask/`.
fn collect_test_names(root: &Path) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    for dir_name in ["crates", "xtask"] {
        let dir = root.join(dir_name);
        if !dir.is_dir() {
            continue;
        }
        for path in scan::rust_files(&dir)? {
            let text = scan::read_to_string(&path)?;
            extract_test_names(&text, &mut names);
        }
    }
    Ok(names)
}

fn extract_test_names(text: &str, out: &mut BTreeSet<String>) {
    let lines: Vec<&str> = text.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        if !is_test_attr(line.trim()) {
            continue;
        }
        if let Some(name) = find_following_test_fn(&lines, idx) {
            out.insert(name);
        }
    }
}

fn is_test_attr(trimmed: &str) -> bool {
    for prefix in ["#[test", "#[tokio::test", "#[gpui::test"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let after = rest.trim_start();
            return after.starts_with(']') || after.starts_with('(');
        }
    }
    false
}

fn find_following_test_fn(lines: &[&str], attr_idx: usize) -> Option<String> {
    let mut bracket_depth = bracket_delta(lines[attr_idx]);
    let mut non_attr_lines = 0usize;
    for &line in &lines[attr_idx + 1..] {
        let trimmed = line.trim();
        if bracket_depth > 0 {
            bracket_depth += bracket_delta(trimmed);
            continue;
        }
        if trimmed.starts_with("#[") {
            bracket_depth = bracket_delta(trimmed);
            continue;
        }
        non_attr_lines += 1;
        if let Some(name) = extract_fn_name(trimmed) {
            return Some(name);
        }
        if non_attr_lines >= 3 {
            break;
        }
    }
    None
}

fn bracket_delta(s: &str) -> isize {
    let mut delta = 0isize;
    for ch in s.chars() {
        match ch {
            '[' => delta += 1,
            ']' => delta -= 1,
            _ => {}
        }
    }
    delta
}

fn extract_fn_name(trimmed: &str) -> Option<String> {
    let after_async = trimmed
        .strip_prefix("async ")
        .unwrap_or(trimmed)
        .trim_start();
    let after_fn = after_async.strip_prefix("fn ")?.trim_start();
    let name: String = after_fn
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() { None } else { Some(name) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn setup_minimal_repo(rules_toml: &str, allow_txt: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        write_file(dir.path(), RULES_FILE, rules_toml);
        if let Some(allow) = allow_txt {
            write_file(dir.path(), "xtask/allow/rules.txt", allow);
        }
        dir
    }

    #[test]
    fn qual_030_unknown_check_fails() {
        let rules = r#"
[[rule]]
id = "RULE-001"
source = "README.md"
quote = "Everything must pass"
check = "nonexistent_check"
"#;
        let dir = setup_minimal_repo(rules, None);
        write_file(dir.path(), "README.md", "Everything must pass.\n");
        let err = check_repo(dir.path()).unwrap_err();
        assert!(err.contains("unknown check `nonexistent_check`"), "{err}");
    }

    #[test]
    fn qual_030_gate_step_and_test_name_checks_pass() {
        let rules = r#"
[[rule]]
id = "RULE-001"
source = "README.md"
quote = "Every commit must pass layering"
check = "layering"

[[rule]]
id = "RULE-002"
source = "CONTEXT.md"
quote = "Tests must always run"
check = "my_async_test"
"#;
        let dir = setup_minimal_repo(rules, None);
        write_file(
            dir.path(),
            "README.md",
            "Every commit must pass layering.\n",
        );
        write_file(dir.path(), "CONTEXT.md", "Tests must always run.\n");
        write_file(
            dir.path(),
            "crates/a/src/lib.rs",
            "#[tokio::test(flavor = \"multi_thread\")]\n#[ignore = \"later\"]\nasync fn my_async_test() {}\n",
        );
        assert_eq!(check_repo(dir.path()).unwrap(), 0);
    }

    #[test]
    fn qual_030_quote_missing_from_source_fails() {
        let rules = r#"
[[rule]]
id = "RULE-001"
source = "README.md"
quote = "absent quote"
check = "fmt"
"#;
        let dir = setup_minimal_repo(rules, None);
        write_file(dir.path(), "README.md", "# Readme\n");
        let err = check_repo(dir.path()).unwrap_err();
        assert!(
            err.contains("quote `absent quote` not found in `README.md`"),
            "{err}"
        );
    }

    #[test]
    fn qual_030_uncovered_rule_line_fails() {
        let dir = setup_minimal_repo("", None);
        write_file(
            dir.path(),
            "README.md",
            "Normal line.\nAgents must never do this.\nNo user may skip this.\n",
        );
        let err = check_repo(dir.path()).unwrap_err();
        assert!(
            err.contains("README.md:2: rule-like prose without a docs/rules.toml entry or <!-- not a rule --> marker: Agents must never do this."),
            "{err}"
        );
        assert!(
            err.contains("README.md:3: rule-like prose without a docs/rules.toml entry or <!-- not a rule --> marker: No user may skip this."),
            "{err}"
        );
    }

    #[test]
    fn qual_030_marker_line_and_paragraph_marker_cover() {
        let dir = setup_minimal_repo("", None);
        write_file(
            dir.path(),
            "CONTEXT.md",
            "This line must be covered. <!-- not a rule -->\n\n<!-- not a rule -->\nThis paragraph always explains context.\nIt only describes background.\n",
        );
        assert_eq!(check_repo(dir.path()).unwrap(), 0);
    }

    #[test]
    fn qual_030_code_blocks_are_skipped() {
        let dir = setup_minimal_repo("", None);
        write_file(
            dir.path(),
            "docs/adr/0001-test.md",
            "# ADR\n\n```rust\n// must never always only no may\n```\n",
        );
        assert_eq!(check_repo(dir.path()).unwrap(), 0);
    }

    #[test]
    fn qual_030_unchecked_rule_needs_allowlist_entry() {
        let rules = r#"
[[rule]]
id = "RULE-001"
source = "README.md"
quote = "Never do X"
check = ""
"#;
        let dir = setup_minimal_repo(rules, None);
        write_file(dir.path(), "README.md", "Never do X.\n");
        let err = check_repo(dir.path()).unwrap_err();
        assert!(err.contains("RULE-001"), "{err}");

        write_file(dir.path(), "xtask/allow/rules.txt", "RULE-001 # tracked\n");
        assert_eq!(check_repo(dir.path()).unwrap(), 1);
    }

    #[test]
    fn qual_030_the_repository_rules_pass() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        check_repo(root).unwrap();
    }
}
