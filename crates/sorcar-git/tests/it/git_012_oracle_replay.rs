//! Replays Orca's NUL-separated git change list parser.
use serde_json::Value;
use sorcar_git::changes::parse_change_list;
const CASES: &str = include_str!("../../../../parity/GIT-012/cases.jsonl");
#[test]
fn git_012_oracle_replay_parse_change_list() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    let known_diffs = [9usize];
    let mut seen_known_diffs = Vec::new();
    for line in CASES.lines().filter(|l| !l.trim().is_empty()) {
        let c: Value = serde_json::from_str(line).unwrap();
        assert_eq!(c["fn"], "parseGitChangeList");
        let input = c["args"][0].as_str().unwrap();
        let got = match parse_change_list(input.as_bytes()) {
            Ok(v) => serde_json::to_value(v).unwrap(),
            Err(e) => serde_json::json!({"error":e.to_string()}),
        };
        let want = if c.get("error").is_some() {
            serde_json::json!({"error":c["error"]})
        } else {
            c["ok"].clone()
        };
        n += 1;
        if known_diffs.contains(&n) {
            if got == want {
                mismatches.push(format!(
                    "case {n} was listed as a known diff but now matches: {got}"
                ));
            } else {
                seen_known_diffs.push(n);
            }
        } else if got != want {
            mismatches.push(format!("case {n} input {input:?}: orca {want}, rust {got}"));
        }
    }
    assert_eq!(n, 16, "all recorded cases replayed");
    assert_eq!(
        seen_known_diffs, known_diffs,
        "all known-diff cases were replayed"
    );
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
