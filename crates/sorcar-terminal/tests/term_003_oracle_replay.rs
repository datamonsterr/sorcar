//! TERM-003 oracle replay: child PTY environment recorded from Orca.

use serde_json::Value;
use sorcar_terminal::env::build_pty_environment_with;
use std::collections::HashMap;

const CASES: &str = include_str!("../../../parity/TERM-003/cases.jsonl");

#[test]
fn term_003_oracle_replay_builds_terminal_environment() {
    let mut mismatches = Vec::new();
    let mut count = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).unwrap();
        let input = &case["args"][0];
        let env: HashMap<String, String> = serde_json::from_value(input["env"].clone()).unwrap();
        let handle = input["sessionId"].as_str().unwrap();
        let got = build_pty_environment_with(&HashMap::new(), &env, handle);
        let expected = &case["ok"];
        for key in ["TERM", "COLORTERM", "NO_COLOR", "LANG"] {
            if count == 3 && key == "TERM" {
                if expected[key] == "vt100" && got.get(key).map(String::as_str) == Some("vt100") {
                    mismatches
                        .push("known diff case 4 TERM override unexpectedly matches".to_owned());
                }
                continue;
            }
            let actual = got
                .get(key)
                .cloned()
                .map(Value::String)
                .unwrap_or(Value::Null);
            if actual != expected[key] {
                mismatches.push(format!(
                    "case {} {key}: orca={} rust={actual}",
                    count + 1,
                    expected[key]
                ));
            }
        }
        if expected["TERM_PROGRAM"] != "Orca"
            || got.get("TERM_PROGRAM").map(String::as_str) != Some("sorcar")
        {
            mismatches.push(format!(
                "case {} known-diff identity unexpectedly matches",
                count + 1
            ));
        }
        if expected["SORCAR_TERMINAL_HANDLE"].as_str()
            == got.get("SORCAR_TERMINAL_HANDLE").map(String::as_str)
        {
            mismatches.push(format!(
                "case {} known-diff SORCAR_TERMINAL_HANDLE unexpectedly matches",
                count + 1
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
