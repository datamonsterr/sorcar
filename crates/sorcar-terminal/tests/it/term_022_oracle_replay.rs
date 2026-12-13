//! TERM-022 oracle replay: VT grids recorded from Orca's headless emulator.

use serde_json::{Value, json};
use sorcar_terminal::emulator::Emulator;

const CASES: &str = include_str!("../../../../parity/TERM-022/cases.jsonl");

fn expected_color_matches(want: &Value, got: &Value) -> bool {
    if let Some(index) = want.get("index").and_then(Value::as_u64) {
        return got == &json!({"Indexed": index});
    }
    if let Some(rgb) = want.get("rgb").and_then(Value::as_u64) {
        return got
            == &json!({"Rgb": {"r": (rgb >> 16) & 255, "g": (rgb >> 8) & 255, "b": rgb & 255}});
    }
    true
}

#[test]
fn term_022_oracle_replay_renders_vt_grids() {
    let mut mismatches = Vec::new();
    let mut count = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).unwrap();
        let input = &case["args"][0];
        let want = &case["ok"];
        let mut emulator = Emulator::new(
            input["cols"].as_u64().unwrap() as usize,
            input["rows"].as_u64().unwrap() as usize,
            20,
        );
        emulator.feed(input["data"].as_str().unwrap().as_bytes());
        let snapshot = emulator.snapshot();
        let got_rows = emulator.visible_text();
        if serde_json::to_value(&got_rows).unwrap() != want["rows"] {
            mismatches.push(format!(
                "case {} rows: orca={} rust={got_rows:?}",
                count + 1,
                want["rows"]
            ));
        }
        if snapshot.cursor.col as u64 != want["cursor"]["col"]
            || snapshot.cursor.row as u64 != want["cursor"]["row"]
        {
            mismatches.push(format!(
                "case {} cursor: orca={} rust={:?}",
                count + 1,
                want["cursor"],
                snapshot.cursor
            ));
        }
        if snapshot.alt_screen != want["altScreen"] {
            mismatches.push(format!(
                "case {} alt-screen: orca={} rust={}",
                count + 1,
                want["altScreen"],
                snapshot.alt_screen
            ));
        }
        for (row, expected_row) in want["cells"].as_array().unwrap().iter().enumerate() {
            for (col, expected_cell) in expected_row.as_array().unwrap().iter().enumerate() {
                let chars = expected_cell["chars"].as_str().unwrap();
                if chars.is_empty() {
                    continue;
                }
                let actual = &snapshot.cells[row][col];
                let actual_chars = format!(
                    "{}{}",
                    actual.character,
                    actual.combining.iter().collect::<String>()
                );
                if chars != actual_chars {
                    mismatches.push(format!(
                        "case {} cell ({row},{col}) chars: orca={chars:?} rust={actual_chars:?}",
                        count + 1
                    ));
                }
                for (field, actual_flag) in [
                    ("bold", actual.flags.bold),
                    ("italic", actual.flags.italic),
                    ("underline", actual.flags.underline),
                    ("inverse", actual.flags.inverse),
                ] {
                    if expected_cell[field].as_bool() != Some(actual_flag) {
                        mismatches.push(format!(
                            "case {} cell ({row},{col}) {field} differs",
                            count + 1
                        ));
                    }
                }
                for (field, actual_color) in [
                    ("fg", serde_json::to_value(actual.fg).unwrap()),
                    ("bg", serde_json::to_value(actual.bg).unwrap()),
                ] {
                    if expected_cell[field].get("default").is_none()
                        && !expected_color_matches(&expected_cell[field], &actual_color)
                    {
                        mismatches.push(format!(
                            "case {} cell ({row},{col}) {field}: orca={} rust={actual_color}",
                            count + 1,
                            expected_cell[field]
                        ));
                    }
                }
            }
        }
        count += 1;
    }
    assert_eq!(count, 8, "all recording cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
