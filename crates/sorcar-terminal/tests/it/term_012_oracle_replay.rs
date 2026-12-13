//! TERM-012 oracle replay: terminal title resolution recorded from Orca.

use serde_json::Value;
use sorcar_terminal::title::{TitleInputs, TitleNumbering, extract_folder_title, resolve_title};

const CASES: &str = include_str!("../../../../parity/TERM-012/cases.jsonl");

#[test]
fn term_012_oracle_replay_resolves_terminal_tab_titles() {
    let mut mismatches = Vec::new();
    let mut count = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).unwrap();
        let input = &case["args"][0];
        let got = if case["fn"] == "recordTitleNumbering" {
            let tabs = input["tabs"].as_array().unwrap();
            let mut numbering = TitleNumbering::new();
            let initial: Vec<String> = tabs
                .iter()
                .map(|tab| {
                    numbering.assign(
                        tab["id"].as_str().unwrap(),
                        &extract_folder_title(tab["startupCwd"].as_str().unwrap()),
                    )
                })
                .collect();
            numbering.remove(input["closeId"].as_str().unwrap());
            let after_close: Vec<Value> = tabs
                .iter()
                .filter(|tab| tab["id"] != input["closeId"])
                .map(|tab| {
                    numbering
                        .label(tab["id"].as_str().unwrap())
                        .map(Value::String)
                        .unwrap_or(Value::Null)
                })
                .collect();
            serde_json::json!({"initial": initial, "afterClose": after_close})
        } else {
            let tab = input;
            let inputs = TitleInputs {
                user_rename: tab
                    .get("customTitle")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                agent_title: tab
                    .get("aiVaultTitle")
                    .and_then(|v| v.get("title"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                osc_title: tab.get("title").and_then(Value::as_str).map(str::to_owned),
                startup_cwd: tab
                    .get("startupCwd")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            };
            Value::String(resolve_title(&inputs))
        };
        if got != case["ok"] {
            mismatches.push(format!(
                "case {} input={input}: orca={} rust={got}",
                count + 1,
                case["ok"]
            ));
        }
        count += 1;
    }
    assert_eq!(count, 10, "all recording cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
