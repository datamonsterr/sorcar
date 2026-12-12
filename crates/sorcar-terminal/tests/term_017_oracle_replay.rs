//! TERM-017 oracle replay: agent status payloads recorded from Orca.

use serde_json::Value;
use sorcar_terminal::agent::status::parse_agent_status_osc;
use sorcar_terminal::utf8::OscScanner;

const CASES: &str = include_str!("../../../parity/TERM-017/cases.jsonl");

#[test]
fn term_017_oracle_replay_parses_agent_status_output() {
    let mut mismatches = Vec::new();
    let mut count = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).unwrap();
        let chunks = case["args"][0].as_array().unwrap();
        let mut scanner = OscScanner::new();
        let mut got = Vec::new();
        for chunk in chunks {
            got.push(
                scanner
                    .push(chunk.as_str().unwrap().as_bytes())
                    .into_iter()
                    .filter_map(|raw| {
                        parse_agent_status_osc(&raw).map(|update| serde_json::json!({
                    "state": serde_json::to_value(update.state).unwrap(), "prompt": update.prompt
                }))
                    })
                    .collect::<Vec<_>>(),
            );
        }
        let got = serde_json::to_value(got).unwrap();
        if got != case["ok"] {
            mismatches.push(format!(
                "case {} input={chunks:?}: orca={} rust={got:?}",
                count + 1,
                case["ok"]
            ));
        }
        count += 1;
    }
    assert_eq!(count, 7, "all recording cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
