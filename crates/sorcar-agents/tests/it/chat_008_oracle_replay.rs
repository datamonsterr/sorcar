//! CHAT-008 replay of Orca structured agent status.
use serde_json::Value;
use so_core::RunState;
use sorcar_agents::status::ChatStatus;

const CASES: &str = include_str!("../../../../parity/CHAT-008/cases.jsonl");
const KNOWN_DIFFS: &str = include_str!("../../../../parity/CHAT-008/known-diffs.txt");

// Orca's structured status receives a projected summary rather than SO RunState. This replay
// maps its lead-state output to the closest Rust run state: working→Running, waiting→Waiting,
// done→Succeeded. Orca's blocked lead state has no Rust chat-status equivalent; PendingReview
// is used to make that vocabulary difference explicit.
#[test]
fn chat_008_oracle_replay_structured_status_mapping() {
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
        let lead = case["ok"]["mainAgent"]["state"]
            .as_str()
            .expect("Orca lead state");
        let run_state = match lead {
            "working" => RunState::Running,
            "waiting" => RunState::Waiting,
            "done" => RunState::Succeeded,
            "blocked" => RunState::PendingReview,
            other => panic!("unexpected Orca state {other}"),
        };
        let got = ChatStatus::from_run_state(run_state).as_str();
        n += 1;
        if let Some(reason) = diffs.get(&n) {
            if got == lead {
                mismatches.push(format!(
                    "case {n} is listed as known-different ({reason}) but now matches"
                ));
            }
        } else if got != lead {
            mismatches.push(format!(
                "case {n}: input {}, Orca {lead}, Rust {got}",
                case["args"][0]
            ));
        }
    }
    assert_eq!(n, 14, "all CHAT-008 cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
