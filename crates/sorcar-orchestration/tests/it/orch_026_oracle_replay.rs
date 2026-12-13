//! ORCH-026 replay of Orca's exported surrogate-safe task-title slicer.

use serde_json::{Value, json};
use sorcar_orchestration::listing::slice_at_utf16_limit;

const CASES: &str = include_str!("../../../../parity/ORCH-026/cases.jsonl");

#[test]
fn orch_026_oracle_replay_title_code_unit_slicing() {
    let mut count = 0;
    let mut mismatches = Vec::new();
    for (index, line) in CASES
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        let case: Value = serde_json::from_str(line).expect("recorded case is JSON");
        assert_eq!(case["fn"], "sliceAtCodeUnitLimit");
        let args = case["args"].as_array().expect("arguments");
        let text = args[0].as_str().expect("text");
        let limit = args[1].as_u64().expect("code-unit limit") as usize;
        let got = json!(slice_at_utf16_limit(text, limit));
        if got != case["ok"] {
            mismatches.push(format!(
                "case {}: Orca={}, Rust={got}",
                index + 1,
                case["ok"]
            ));
        }
        count += 1;
    }
    assert_eq!(count, 5, "all recording cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
