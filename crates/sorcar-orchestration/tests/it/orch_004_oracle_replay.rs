//! ORCH-004 replay of Orca's exported `parseOrchestrationTaskDepsFlag`.

use serde_json::{Value, json};
use sorcar_orchestration::deps_flag::parse_deps_flag;

const CASES: &str = include_str!("../../../../parity/ORCH-004/cases.jsonl");

#[test]
fn orch_004_oracle_replay_deps_flag_parser() {
    let mut count = 0;
    let mut mismatches = Vec::new();
    for (index, line) in CASES
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        let case: Value = serde_json::from_str(line).expect("recorded case is JSON");
        assert_eq!(case["fn"], "parseOrchestrationTaskDepsFlag");
        let raw = case["args"][0].as_str().expect("raw flag argument");
        let got = parse_deps_flag(raw).map(|deps| json!(deps));
        match (&case["ok"], case.get("error")) {
            (want, None) if !want.is_null() => match got {
                Ok(got) if got == *want => {}
                other => {
                    mismatches.push(format!("case {}: Orca={want}, Rust={other:?}", index + 1))
                }
            },
            (_, Some(error)) => match got {
                Err(got) if got.message == error.as_str().unwrap_or_default() => {}
                other => mismatches.push(format!(
                    "case {}: Orca error={error}, Rust={other:?}",
                    index + 1
                )),
            },
            _ => mismatches.push(format!("case {} has no result or error", index + 1)),
        }
        count += 1;
    }
    assert_eq!(count, 6, "all recording cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
