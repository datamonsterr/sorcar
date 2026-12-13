//! WS-003 replay of Orca worktree display-name sanitization.
use serde_json::Value;
use sorcar_core::naming::sanitize_display_name;

const CASES: &str = include_str!("../../../../parity/WS-003/cases.jsonl");
const KNOWN_DIFFS: &str = include_str!("../../../../parity/WS-003/known-diffs.txt");

#[test]
fn ws_003_oracle_replay_display_name_sanitization() {
    let diffs: std::collections::HashMap<usize, &str> = KNOWN_DIFFS
        .lines()
        .filter_map(|line| {
            let (n, why) = line.split_once(' ')?;
            Some((n.parse().ok()?, why))
        })
        .collect();
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).expect("case JSON");
        let input = case["args"][0].as_str().expect("string input");
        let got = sanitize_display_name(input);
        let want = case.get("ok").cloned().unwrap_or(Value::Null);
        let want = if want.get("$undefined").is_some() {
            Value::Null
        } else {
            want
        };
        let got_json = serde_json::to_value(&got).unwrap();
        n += 1;
        if let Some(reason) = diffs.get(&n) {
            if got_json == want {
                mismatches.push(format!(
                    "case {n} is listed as known-different ({reason}) but now matches"
                ));
            }
        } else if got_json != want {
            mismatches.push(format!(
                "case {n}: input {input:?}, Orca {want}, Rust {got_json}"
            ));
        }
    }
    assert_eq!(n, 13, "all WS-003 cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
