//! CLI-003 replay of Orca command and flag validation.
use serde_json::Value;
use sorcar_cli::args::{FlagValue, parse_args, validate_command_and_flags};
use sorcar_cli::spec::COMMAND_SPECS;

const CASES: &str = include_str!("../../../../parity/CLI-003/cases.jsonl");
const KNOWN_DIFFS: &str = include_str!("../../../../parity/CLI-003/known-diffs.txt");

#[test]
fn cli_003_oracle_replay_unknown_command_and_flag_errors() {
    // These inputs use Orca's and sorcar's shared command vocabulary for the other cases;
    // their unknown-command suggestions can differ because the command tables are different.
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
        let rust_error = validate_command_and_flags(COMMAND_SPECS, &parsed).err();
        let error = rust_error.as_ref().map(|e| e.message.as_str());
        let rust_suggestions = rust_error
            .as_ref()
            .and_then(|e| e.data.as_ref())
            .and_then(|data| data.get("suggestions"))
            .cloned()
            .unwrap_or(Value::Null);
        let want = &case["ok"];
        n += 1;
        let matches = parsed.command_path
            == serde_json::from_value::<Vec<String>>(want["commandPath"].clone()).unwrap()
            && Value::Object(flags.clone()) == want["flags"]
            && error == want["error"].as_str()
            && (want["errorData"].is_null()
                || rust_suggestions == want["errorData"]["suggestions"]);
        if let Some(reason) = diffs.get(&n) {
            let now_matches = parsed.command_path
                == serde_json::from_value::<Vec<String>>(want["commandPath"].clone()).unwrap()
                && Value::Object(flags.clone()) == want["flags"]
                && error == want["error"].as_str()
                && (want["errorData"].is_null()
                    || rust_suggestions == want["errorData"]["suggestions"]);
            if now_matches {
                mismatches.push(format!(
                    "case {n} is listed as known-different ({reason}) but now matches"
                ));
            }
        } else if !matches {
            mismatches.push(format!(
                "case {n}: args {}, Orca {}, Rust path={:?} flags={:?} error={:?} suggestions={:?}",
                case["args"][0], want, parsed.command_path, parsed.flags, error, rust_suggestions
            ));
        }
    }
    assert_eq!(n, 12, "all CLI-003 cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
