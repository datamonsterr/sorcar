//! TERM-017 oracle replay: agent status payloads recorded from Orca.

use serde_json::Value;
use sorcar_terminal::agent::status::{
    AgentStatusEvent, AgentStatusState, AgentStatusTracker, parse_agent_status_osc,
};
use sorcar_terminal::utf8::OscScanner;

const CASES: &str = include_str!("../../../../parity/TERM-017/cases.jsonl");

#[test]
fn term_017_oracle_replay_parses_agent_status_output() {
    let mut mismatches = Vec::new();
    let mut count = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).unwrap();
        let chunks = case["args"][0].as_array().unwrap();
        let mut scanner = OscScanner::new();
        let mut tracker = AgentStatusTracker::new();
        let mut got = Vec::new();
        let mut finish_events = 0;
        for chunk in chunks {
            finish_events += tracker
                .push_bytes(chunk.as_str().unwrap().as_bytes())
                .iter()
                .filter(|event| **event == AgentStatusEvent::Finish)
                .count();
            got.push(
                scanner
                    .push(chunk.as_str().unwrap().as_bytes())
                    .into_iter()
                    .filter_map(|raw| {
                        parse_agent_status_osc(&raw)
                            // Orca's OSC payload contract excludes internal idle updates; the Rust
                            // lifecycle tracker consumes idle below to produce its finish event.
                            .filter(|update| update.state != AgentStatusState::Idle)
                            .map(|update| {
                                serde_json::json!({
                                    "state": serde_json::to_value(update.state).unwrap(),
                                    "prompt": update.prompt
                                })
                            })
                    })
                    .collect::<Vec<_>>(),
            );
        }
        let got = serde_json::to_value(got).unwrap();
        if count == 7 && (finish_events != 1 || tracker.state() != AgentStatusState::Done) {
            mismatches.push(format!(
                "case 8 working->idle lifecycle: finish_events={finish_events} state={:?}",
                tracker.state()
            ));
        }
        if count == 8 && (finish_events != 0 || tracker.state() != AgentStatusState::Idle) {
            mismatches.push(format!(
                "case 9 idle-only lifecycle: finish_events={finish_events} state={:?}",
                tracker.state()
            ));
        }
        if got != case["ok"] {
            mismatches.push(format!(
                "case {} input={chunks:?}: orca={} rust={got:?}",
                count + 1,
                case["ok"]
            ));
        }
        count += 1;
    }
    assert_eq!(count, 12, "all recording cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
