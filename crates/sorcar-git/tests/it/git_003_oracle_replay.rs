//! Replays Orca's index stage mask and unmerged stage record helpers.
use serde_json::Value;
use sorcar_git::status::{conflict_xy_from_stages, parse_unmerged_stage_record};
const CASES: &str = include_str!("../../../../parity/GIT-003/cases.jsonl");
#[test]
fn git_003_oracle_replay_conflict_stage_helpers() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|l| !l.trim().is_empty()) {
        let c: Value = serde_json::from_str(line).unwrap();
        let a = &c["args"][0];
        let got = match c["fn"].as_str().unwrap() {
            "unmergedXyFromStages" => serde_json::json!(conflict_xy_from_stages(
                &a.as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_i64().unwrap_or(-1) as u8)
                    .collect::<Vec<_>>()
            )),
            "parseUnmergedStageRecord" => {
                let b = a.as_str().unwrap();
                match parse_unmerged_stage_record(b.as_bytes()) {
                    Some(r) => serde_json::json!({"path":r.path,"mode":r.mode,"stage":r.stage}),
                    None => Value::Null,
                }
            }
            _ => panic!("unknown fn"),
        };
        n += 1;
        if got != c["ok"] {
            mismatches.push(format!("case {n} input {a}: orca {}, rust {got}", c["ok"]));
        }
    }
    assert_eq!(n, 25, "all recorded cases replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
