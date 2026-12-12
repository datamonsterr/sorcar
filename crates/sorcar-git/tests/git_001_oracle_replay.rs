//! Replays Orca's pure porcelain status character mapping. The incremental parser
//! itself is exercised by its GIT-001 unit tests in the status parser module.
use serde_json::Value;
use sorcar_git::status::{FileStatus, parse_status_char};
const CASES: &str = include_str!("../../../parity/GIT-001/cases.jsonl");
#[test]
fn git_001_oracle_replay_parse_status_char() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|l| !l.trim().is_empty()) {
        let c: Value = serde_json::from_str(line).unwrap();
        assert_eq!(c["fn"], "parseStatusChar");
        let arg = c["args"][0].as_str().unwrap();
        let want = &c["ok"];
        let got = serde_json::to_value(parse_status_char(arg)).unwrap();
        n += 1;
        if &got != want {
            mismatches.push(format!("case {n} input {arg:?}: orca {want}, rust {got}"));
        }
    }
    assert_eq!(n, 15, "all recorded cases replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
    let _ = FileStatus::Modified;
}
