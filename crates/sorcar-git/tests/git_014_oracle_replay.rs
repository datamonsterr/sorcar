//! Replays Orca's diff line stats. It includes the status-specific added/deleted fast paths from Orca.
use serde_json::Value;
use sorcar_git::diff::compute_line_stats_with_status;
const CASES: &str = include_str!("../../../parity/GIT-014/cases.jsonl");
#[test]
fn git_014_oracle_replay_compute_line_stats() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|l| !l.trim().is_empty()) {
        let c: Value = serde_json::from_str(line).unwrap();
        assert_eq!(c["fn"], "computeLineStats");
        let a = &c["args"];
        let got = serde_json::to_value(compute_line_stats_with_status(
            a[0].as_str().unwrap(),
            a[1].as_str().unwrap(),
            a[2].as_str().unwrap(),
        ))
        .unwrap();
        let want = &c["ok"];
        n += 1;
        if got != *want {
            mismatches.push(format!(
                "case {n} status {} original {:?} modified {:?}: orca {want}, rust {got}",
                a[2], a[0], a[1]
            ));
        }
    }
    assert_eq!(n, 17, "all recorded cases replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
