//! `cargo xtask ci-policy` (gate step `ci-policy`): rules for the CI workflows and the nextest
//! configuration, so the pipeline itself cannot drift (QUAL-040, 050..054).
//!
//! - every workflow: job timeouts, actions pinned to a commit SHA, PR concurrency with
//!   cancel-in-progress, PR `paths-ignore` for prose-only changes ([`workflow`]);
//! - `ci.yml`: the lint job, the OS test jobs and their gates, caches, JUnit upload, the
//!   `ci-ok` aggregate, and that the jobs together run every gate step ([`ci_workflow`]);
//! - `.config/nextest.toml`: timeouts, the CI profile and the SO test group ([`nextest`]).

mod ci_workflow;
mod nextest;
mod workflow;

use std::fmt;
use std::path::Path;

/// The workflow that runs the gate.
pub(crate) const CI_WORKFLOW: &str = ".github/workflows/ci.yml";
/// The nextest configuration.
pub(crate) const NEXTEST_CONFIG: &str = ".config/nextest.toml";

/// One broken rule, reported as `file:line: rule: message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Violation {
    pub file: String,
    pub line: usize,
    pub rule: &'static str,
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: {}: {}",
            self.file, self.line, self.rule, self.message
        )
    }
}

/// Collects violations for one file; `line_of` finds where a key is written.
pub(crate) struct Report<'a> {
    file: &'a str,
    text: &'a str,
    pub(crate) found: Vec<Violation>,
}

impl<'a> Report<'a> {
    pub(crate) fn new(file: &'a str, text: &'a str) -> Self {
        Self {
            file,
            text,
            found: Vec::new(),
        }
    }

    /// Records a violation at the first line containing `needle` (line 1 when absent).
    pub(crate) fn at(&mut self, needle: &str, rule: &'static str, message: impl Into<String>) {
        let line = line_of(self.text, needle);
        self.found.push(Violation {
            file: self.file.to_string(),
            line,
            rule,
            message: message.into(),
        });
    }
}

/// 1-based line of the first occurrence of `needle`, or 1.
pub(crate) fn line_of(text: &str, needle: &str) -> usize {
    text.lines()
        .position(|l| l.contains(needle))
        .map_or(1, |i| i + 1)
}

/// Runs every rule against the repository.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let found = check_repo(root)?;
    if found.is_empty() {
        println!("ci-policy: workflows and nextest configuration follow the rules");
        Ok(())
    } else {
        Err(found
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

/// All violations in the repository at `root`.
pub(crate) fn check_repo(root: &Path) -> Result<Vec<Violation>, String> {
    let mut found = Vec::new();
    let dir = root.join(".github/workflows");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yml" || x == "yaml"))
        .collect();
    files.sort();
    for path in files {
        let name = format!(
            ".github/workflows/{}",
            path.file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default()
        );
        let text = read(&path)?;
        found.extend(workflow::check(&name, &text)?);
        if name == CI_WORKFLOW {
            found.extend(ci_workflow::check(&name, &text)?);
        }
    }
    if !root.join(CI_WORKFLOW).is_file() {
        found.push(Violation {
            file: CI_WORKFLOW.to_string(),
            line: 1,
            rule: "ci-workflow",
            message: "the gate workflow is missing".into(),
        });
    }
    found.extend(test_crate_docs(root)?);
    let nextest = root.join(NEXTEST_CONFIG);
    let text = if nextest.is_file() {
        read(&nextest)?
    } else {
        String::new()
    };
    found.extend(nextest::check(NEXTEST_CONFIG, &text)?);
    Ok(found)
}

/// Integration-test crate roots (`crates/*/tests/*.rs`) whose first item is a `#![cfg(...)]`
/// before the `//!` docs: on the other OS the cfg removes the docs with the crate and
/// `missing_docs` fails clippy there only (PR #1, Windows).
fn test_crate_docs(root: &Path) -> Result<Vec<Violation>, String> {
    let mut found = Vec::new();
    let crates = root.join("crates");
    let Ok(dirs) = std::fs::read_dir(&crates) else {
        return Ok(found);
    };
    let mut files: Vec<_> = dirs
        .filter_map(Result::ok)
        .filter_map(|d| std::fs::read_dir(d.path().join("tests")).ok())
        .flat_map(|r| r.filter_map(Result::ok).map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    for path in files {
        let text = read(&path)?;
        if let Some(line) = cfg_before_docs(&text) {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            found.push(Violation {
                file: rel.to_string_lossy().replace('\\', "/"),
                line,
                rule: "test-crate-docs",
                message: "put the `//!` crate docs before `#![cfg(...)]`, or the cfg removes \
                          them on the other OS and missing_docs fails there"
                    .into(),
            });
        }
    }
    Ok(found)
}

/// The line of a leading `#![cfg(` that comes before any `//!` line.
pub(crate) fn cfg_before_docs(text: &str) -> Option<usize> {
    for (i, line) in text.lines().enumerate() {
        let t = line.trim_start();
        if t.is_empty() || t.starts_with("// ") || t == "//" {
            continue;
        }
        if t.starts_with("//!") {
            return None;
        }
        return t.starts_with("#![cfg(").then_some(i + 1);
    }
    None
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qual_050_the_repository_follows_the_ci_policy() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let found = check_repo(root).unwrap();
        assert!(
            found.is_empty(),
            "{}",
            found
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    #[test]
    fn qual_054_cfg_before_crate_docs_is_reported() {
        assert_eq!(cfg_before_docs("#![cfg(unix)]\n//! docs\n"), Some(1));
        assert_eq!(cfg_before_docs("\n#![cfg(windows)]\n"), Some(2));
        assert_eq!(cfg_before_docs("//! docs\n#![cfg(unix)]\n"), None);
        assert_eq!(cfg_before_docs("#![allow(x)]\n#![cfg(unix)]\n"), None);
    }

    #[test]
    fn violations_print_as_file_line_rule_message() {
        let v = Violation {
            file: "a.yml".into(),
            line: 3,
            rule: "job-timeout",
            message: "x".into(),
        };
        assert_eq!(v.to_string(), "a.yml:3: job-timeout: x");
        assert_eq!(line_of("a\nb: c\n", "b:"), 2);
        assert_eq!(line_of("a\n", "zzz"), 1);
    }
}
