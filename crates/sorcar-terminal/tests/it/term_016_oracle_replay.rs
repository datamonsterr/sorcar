//! TERM-016 oracle replay: foreground agent command recognition.

use serde_json::Value;
use sorcar_terminal::agent::recognize_agent_process_from_command_line;

const CASES: &str = include_str!("../../../../parity/TERM-016/cases.jsonl");

#[test]
fn term_016_oracle_replay_recognizes_foreground_agent_commands() {
    let mut mismatches = Vec::new();
    let mut count = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).unwrap();
        let cmd = case["args"][0].as_str().unwrap();
        let got = recognize_agent_process_from_command_line(cmd)
            .map(|agent| serde_json::to_value(agent).unwrap());
        let want = case["ok"].get("agent").cloned();
        if got != want {
            mismatches.push(format!(
                "case {} input={cmd:?}: orca={} rust={got:?}",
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
