//! CHAT-014 replay of Orca notification cooldown sequences.
use serde_json::Value;
use sorcar_agents::notify::Cooldown;

const CASES: &str = include_str!("../../../../parity/CHAT-014/cases.jsonl");

#[test]
fn chat_014_oracle_replay_notification_cooldown_sequences() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).expect("case JSON");
        let stamps = case["args"][0].as_array().expect("timestamps");
        let mut cooldown = Cooldown::new();
        let got: Vec<bool> = stamps
            .iter()
            .map(|stamp| cooldown.reserve("key", stamp.as_i64().expect("timestamp")))
            .collect();
        let want: Vec<bool> = serde_json::from_value(case["ok"].clone()).expect("boolean result");
        n += 1;
        if got != want {
            mismatches.push(format!(
                "case {n}: input {stamps:?}, Orca {want:?}, Rust {got:?}"
            ));
        }
    }
    assert_eq!(n, 14, "all CHAT-014 cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
