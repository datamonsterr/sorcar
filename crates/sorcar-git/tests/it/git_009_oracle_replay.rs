//! Replays Orca's primary action decision against the Rust core action selector.
use serde_json::Value;
use sorcar_git::actions::{PrimaryAction, PrimaryActionInput, primary_action};
const CASES: &str = include_str!("../../../../parity/GIT-009/cases.jsonl");
#[test]
fn git_009_oracle_replay_primary_action() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    let known_diffs = [4usize, 8usize];
    let mut seen_known_diffs = Vec::new();
    for line in CASES.lines().filter(|l| !l.trim().is_empty()) {
        let c: Value = serde_json::from_str(line).unwrap();
        assert_eq!(c["fn"], "resolveSourceControlPrimaryActionDecision");
        let a = &c["args"][0];
        let u = &a["upstreamStatus"];
        let input = PrimaryActionInput {
            staged: a["stagedCount"].as_u64().unwrap_or(0) as usize,
            has_unstaged: a["hasUnstagedChanges"].as_bool().unwrap_or(false),
            ahead: u["ahead"].as_u64().unwrap_or(0) as usize,
            behind: u["behind"].as_u64().unwrap_or(0) as usize,
            has_upstream: u["hasUpstream"].as_bool().unwrap_or(false),
        };
        let got = serde_json::to_value(primary_action(input)).unwrap();
        let want = &c["ok"]["kind"];
        n += 1;
        if known_diffs.contains(&n) {
            if got == *want {
                mismatches.push(format!(
                    "case {n} was listed as a known diff but now matches: {got}"
                ));
            } else {
                seen_known_diffs.push(n);
            }
        } else if got != *want {
            mismatches.push(format!("case {n} input {a}: orca {want}, rust {got}"));
        }
    }
    assert_eq!(n, 15, "all recorded cases replayed");
    assert_eq!(
        seen_known_diffs, known_diffs,
        "all known-diff cases were replayed"
    );
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
    let _ = PrimaryAction::Commit;
}
