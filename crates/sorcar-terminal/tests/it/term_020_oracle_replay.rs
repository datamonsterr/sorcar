//! TERM-020 oracle replay: terminal paste byte encoding recorded from Orca.

use serde_json::Value;
use sorcar_terminal::input::{encode_bracketed_paste, encode_paste};

const CASES: &str = include_str!("../../../../parity/TERM-020/cases.jsonl");

#[test]
fn term_020_oracle_replay_encodes_native_chat_pastes() {
    let mut mismatches = Vec::new();
    let mut count = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).unwrap();
        let text = case["args"][0].as_str().unwrap();
        let got = if case["fn"] == "buildNativeChatImagePasteBytes" {
            String::from_utf8(encode_bracketed_paste(text)).unwrap()
        } else {
            String::from_utf8(encode_paste(text)).unwrap()
        };
        if got != case["ok"].as_str().unwrap() {
            mismatches.push(format!(
                "case {} input={text:?}: orca={:?} rust={got:?}",
                count + 1,
                case["ok"]
            ));
        }
        count += 1;
    }
    assert_eq!(count, 13, "all recording cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
