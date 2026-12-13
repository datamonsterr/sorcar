//! `cargo xtask features`: the feature catalogue in `features/*.toml` and its test ratchet.
//!
//! A feature with `status = "done"` needs a test whose name starts with its lowercase ID
//! (`WS-001` -> `ws_001_`). A test named like a feature ID that is not in the catalogue is an
//! orphan. Ignored tests are not allowed anywhere. Planned features are only counted.

mod check;
mod report;
mod schema;

use std::path::Path;

use check::{check_oracle, evaluate, merge_verdicts, parse_test_list};
use report::OracleSummary;
use schema::{Feature, Parity, Status, parse_all};

use crate::allowlist::Allowlist;
use crate::util;

const ALLOWLIST_NAME: &str = "oracle-parity";

/// Runs the check against the real workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let features = load_dir(&root.join("features"))?;
    let tests = list_tests(root, false)?;
    let ignored = list_tests(root, true)?;
    let outcome = evaluate(&features, &tests, &ignored);
    let allowlist = Allowlist::load(root, ALLOWLIST_NAME)?;
    let oracle_violations = check_oracle(&features, &tests, |id| has_oracle_recording(root, id));
    let oracle_verdict = allowlist.check(ALLOWLIST_NAME, &oracle_violations);
    let oracle_summary =
        summarize_oracle(&features, &allowlist, |id| has_oracle_recording(root, id));
    println!("{}", report::render(&features, &outcome, oracle_summary));
    merge_verdicts(&outcome, oracle_verdict)
}

fn has_oracle_recording(root: &Path, id: &str) -> bool {
    let path = root.join("parity").join(id).join("cases.jsonl");
    std::fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

fn summarize_oracle(
    features: &[Feature],
    allowlist: &Allowlist,
    has_recording: impl Fn(&str) -> bool,
) -> OracleSummary {
    let done_oracle: Vec<&Feature> = features
        .iter()
        .filter(|f| f.status == Status::Done && f.parity == Parity::Oracle)
        .collect();
    let with_recordings = done_oracle.iter().filter(|f| has_recording(&f.id)).count();
    OracleSummary {
        done: done_oracle.len(),
        with_recordings,
        allowlisted: allowlist.keys.len(),
    }
}

/// Parses and validates every `*.toml` file in `dir`, in file-name order.
pub(crate) fn load_dir(dir: &Path) -> Result<Vec<Feature>, String> {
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
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| format!("features/{}", n.to_string_lossy()),
        );
        sources.push((name, text));
    }
    parse_all(&sources)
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

#[cfg(test)]
mod tests {
    use super::schema::Status;
    use super::*;

    #[test]
    fn the_real_catalogue_parses_under_the_strict_schema() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../features");
        let features = load_dir(&dir).unwrap();
        let boot = features.iter().find(|f| f.id == "BOOT-001").unwrap();
        assert_eq!(boot.status, Status::Done);
        assert!(features.len() > 1);
    }

    #[test]
    fn qual_045_the_real_allowlist_matches_the_catalogue() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let features = load_dir(&root.join("features")).unwrap();
        let allowlist = Allowlist::load(&root, ALLOWLIST_NAME).unwrap();
        let mut tests = Vec::new();
        for path in crate::scan::rust_files(&root.join("crates")).unwrap() {
            let source = std::fs::read_to_string(path).unwrap();
            for line in source.lines() {
                if let Some((_, rest)) = line.split_once("fn ") {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if name.contains("_oracle_replay") {
                        tests.push(name);
                    }
                }
            }
        }
        let violations = check_oracle(&features, &tests, |id| has_oracle_recording(&root, id));
        allowlist.check(ALLOWLIST_NAME, &violations).unwrap();
    }
}
