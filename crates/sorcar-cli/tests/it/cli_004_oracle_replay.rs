//! CLI-004 replay of Orca flag parsing rules.
use serde_json::Value;
use sorcar_cli::args::{FlagValue, parse_args, validate_command_and_flags};
use sorcar_cli::spec::COMMAND_SPECS;

const CASES: &str = include_str!("../../../../parity/CLI-004/cases.jsonl");

#[test]
fn cli_004_oracle_replay_flag_parsing_rules() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).expect("case JSON");
        let argv: Vec<String> = serde_json::from_value(case["args"][0].clone()).unwrap();
        let parsed = parse_args(&argv, COMMAND_SPECS);
        let flags: serde_json::Map<String, Value> = parsed
            .flags
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    match v {
                        FlagValue::Switch => Value::Bool(true),
                        FlagValue::Str(s) => Value::String(s.clone()),
                    },
                )
            })
            .collect();
        let error = validate_command_and_flags(COMMAND_SPECS, &parsed)
            .err()
            .map(|e| e.message);
        let want = &case["ok"];
        n += 1;
        if parsed.command_path
            != serde_json::from_value::<Vec<String>>(want["commandPath"].clone()).unwrap()
            || Value::Object(flags) != want["flags"]
            || error.as_deref() != want["error"].as_str()
        {
            mismatches.push(format!(
                "case {n}: args {}, Orca {}, Rust path={:?} flags={:?} error={:?}",
                case["args"][0], want, parsed.command_path, parsed.flags, error
            ));
        }
    }
    assert_eq!(n, 12, "all CLI-004 cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
