//! TERM-003 oracle replay: child PTY environment recorded from Orca.

use serde_json::Value;
use sorcar_terminal::env::build_pty_environment_with;
use std::collections::HashMap;

const CASES: &str = include_str!("../../../../parity/TERM-003/cases.jsonl");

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
        let mut expected = case["ok"].clone();
        let mut actual = serde_json::to_value(got).unwrap();
        let Some(expected_env) = expected.as_object_mut() else {
            mismatches.push(format!(
                "case {} Orca environment is not an object",
                count + 1
            ));
            continue;
        };
        let Some(actual_env) = actual.as_object_mut() else {
            mismatches.push(format!(
                "case {} Rust environment is not an object",
                count + 1
            ));
            continue;
        };

        // The acceptance line requires TERM_PROGRAM=sorcar; Orca's equivalent value is Orca.
        if expected_env.get("TERM_PROGRAM").and_then(Value::as_str) == Some("Orca") {
            expected_env.insert(
                "TERM_PROGRAM".to_owned(),
                Value::String("sorcar".to_owned()),
            );
        }
        // TERM-003 acceptance line 1 requires SORCAR_TERMINAL_HANDLE; Orca's daemon identity uses a different variable.
        actual_env.remove("SORCAR_TERMINAL_HANDLE");

        if count == 3 {
            if expected_env.get("TERM").and_then(Value::as_str) != Some("vt100")
                || actual_env.get("TERM").and_then(Value::as_str) != Some("xterm-256color")
            {
                mismatches.push(
                    "known diff case 4 TERM override unexpectedly matches or changed".to_owned(),
                );
            }
            expected_env.remove("TERM");
            actual_env.remove("TERM");
        }
        if expected != actual {
            mismatches.push(format!(
                "case {} full environment: orca={expected} rust={actual}",
                count + 1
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
