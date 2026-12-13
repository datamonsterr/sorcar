//! Replays Orca's pure branch ref label helper (upstream counts are Git process data).
use serde_json::Value;
use sorcar_git::branch::branch_ref_label;
const CASES: &str = include_str!("../../../../parity/GIT-008/cases.jsonl");
#[test]
fn git_008_oracle_replay_branch_ref_label() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|l| !l.trim().is_empty()) {
        let c: Value = serde_json::from_str(line).unwrap();
        assert_eq!(c["fn"], "branchRefLabel");
        let input = c["args"][0].as_str().unwrap();
        let got = serde_json::json!(branch_ref_label(input));
        n += 1;
        if got != c["ok"] {
            mismatches.push(format!(
                "case {n} input {input:?}: orca {}, rust {got}",
                c["ok"]
            ));
        }
    }
    assert_eq!(n, 16, "all recorded cases replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
