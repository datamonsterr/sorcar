//! CHAT-017 replay of Orca native-chat tool-row labels.
use serde_json::Value;
use sorcar_agents::tools::{ToolState, tool_label};

const CASES: &str = include_str!("../../../../parity/CHAT-017/cases.jsonl");
const KNOWN_DIFFS: &str = include_str!("../../../../parity/CHAT-017/known-diffs.txt");

#[test]
fn chat_017_oracle_replay_tool_row_labels() {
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
        let call = &case["args"][0];
        let name = call["name"].as_str().expect("tool name");
        let state = match call["state"].as_str() {
            Some("running") => ToolState::Running,
            Some("failed") => ToolState::Failed,
            _ => ToolState::Done,
        };
        let input = call.get("input");
        let got = tool_label(name, state, input);
        let want_target = case["ok"]["target"].as_str().unwrap_or_default();
        let want_verb = case["ok"]["verb"].as_str();
        let got_verb = got.verb.as_deref().map(|v| match v {
            "Updating plan" => "updatingPlan",
            "Updated plan" => "updatedPlan",
            other => other,
        });
        let matches = got.target == want_target && got_verb == want_verb;
        n += 1;
        if let Some(reason) = diffs.get(&n) {
            if matches {
                mismatches.push(format!(
                    "case {n} is listed as known-different ({reason}) but now matches"
                ));
            }
        } else if !matches {
            mismatches.push(format!("case {n}: input {call}, Orca target={want_target:?} verb={want_verb:?}, Rust target={:?} verb={got_verb:?}", got.target));
        }
    }
    assert_eq!(n, 15, "all CHAT-017 cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
