//! ACCT-007 replay of Orca reset-window labels.
use serde_json::Value;
use sorcar_agents::accounts::reset_chip_label;

const CASES: &str = include_str!("../../../../parity/ACCT-007/cases.jsonl");

#[test]
fn acct_007_oracle_replay_reset_window_labels() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).expect("case JSON");
        let args = case["args"].as_array().expect("args");
        let win = args[0]["windowMinutes"].as_u64().expect("windowMinutes");
        let at = args[0]["resetsAt"].as_f64();
        let now = args[1].as_f64().expect("now");
        let got = reset_chip_label(win, at, now);
        let want = case["ok"].as_str().expect("label");
        n += 1;
        if got != want {
            mismatches.push(format!(
                "case {n}: input {}, Orca {want:?}, Rust {got:?}",
                args[0]
            ));
        }
    }
    assert_eq!(n, 15, "all ACCT-007 cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
