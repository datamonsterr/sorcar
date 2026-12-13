//! CLI-009 replay of Orca workspace selector recovery.
use serde_json::Value;
use sorcar_core::selector_suggestions;

const CASES: &str = include_str!("../../../../parity/CLI-009/cases.jsonl");
const KNOWN_DIFFS: &str = include_str!("../../../../parity/CLI-009/known-diffs.txt");

#[test]
fn cli_009_oracle_replay_selector_recovery_suggestions() {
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
        let selector = case["args"][0].as_str().expect("selector");
        let want: Vec<String> = case["ok"]
            .get("suggestions")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.starts_with("id:"))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let got = selector_suggestions(selector);
        n += 1;
        // Orca recognizes both Unix and Windows absolute paths on every host;
        // Rust follows the host's native Path::is_absolute behavior. Thus `/x/y`
        // matches only on Unix, while `C:\\work\\tree` matches only on Windows.
        let host_dependent_match = match n {
            2 => Some(!cfg!(windows)),
            3 => Some(cfg!(windows)),
            _ => None,
        };
        if let Some(expected_to_match) = host_dependent_match {
            if (got == want) != expected_to_match {
                mismatches.push(format!(
                    "case {n} has unexpected platform parity; Orca {want:?}, Rust {got:?}"
                ));
            }
        } else if let Some(reason) = diffs.get(&n) {
            if got == want {
                mismatches.push(format!(
                    "case {n} has unexpected parity for known difference ({reason}); Orca {want:?}, Rust {got:?}"
                ));
            }
        } else if got != want {
            mismatches.push(format!(
                "case {n}: selector {selector:?}, Orca {:?}, Rust {got:?}",
                want
            ));
        }
    }
    assert_eq!(n, 15, "all CLI-009 cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
