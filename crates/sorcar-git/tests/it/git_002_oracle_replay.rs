//! Replays Orca's status limit normalization and generic cap helper.
use serde_json::Value;
use sorcar_git::status::{cap_status_entries, resolve_status_limit};
const CASES: &str = include_str!("../../../../parity/GIT-002/cases.jsonl");
#[test]
fn git_002_oracle_replay_status_limit_helpers() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|l| !l.trim().is_empty()) {
        let c: Value = serde_json::from_str(line).unwrap();
        let args = &c["args"];
        let got = match c["fn"].as_str().unwrap() {
            "resolveGitStatusLimit" => {
                let value = args[0].as_u64().map(|v| v as usize);
                serde_json::json!(resolve_status_limit(value))
            }
            "capGitStatusEntries" => {
                let vals = args[0].as_array().unwrap();
                let limit = args[1].as_u64().unwrap() as usize;
                let prev = &args[2];
                let (entries, status_length) = cap_status_entries(
                    vals,
                    limit,
                    prev["didHitLimit"] == true,
                    prev["statusLength"].as_u64().unwrap_or(0) as usize,
                    vals.len(),
                );
                match status_length {
                    Some(length) => {
                        serde_json::json!({"entries":entries,"didHitLimit":true,"statusLength":length})
                    }
                    None => serde_json::json!({"entries":entries}),
                }
            }
            _ => panic!("unknown fn"),
        };
        n += 1;
        if got != c["ok"] {
            mismatches.push(format!(
                "case {n} input {}: orca {}, rust {}",
                args, c["ok"], got
            ));
        }
    }
    assert_eq!(n, 31, "all recorded cases replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
