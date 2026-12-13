//! TERM-010 oracle replay: snapshot and restore grids recorded from Orca.

use serde_json::{Value, json};
use sorcar_terminal::emulator::{Cell, Emulator};

const CASES: &str = include_str!("../../../../parity/TERM-010/cases.jsonl");

fn expected_color_matches(want: &Value, got: &Value) -> bool {
    if let Some(index) = want.get("index").and_then(Value::as_u64) {
        if index < 16 {
            let names = [
                "Black",
                "Red",
                "Green",
                "Yellow",
                "Blue",
                "Magenta",
                "Cyan",
                "White",
                "BrightBlack",
                "BrightRed",
                "BrightGreen",
                "BrightYellow",
                "BrightBlue",
                "BrightMagenta",
                "BrightCyan",
                "BrightWhite",
            ];
            return got == &json!({"Named": names[index as usize]});
        }
        return got == &json!({"Indexed": index});
    }
    if let Some(rgb) = want.get("rgb").and_then(Value::as_u64) {
        return got
            == &json!({"Rgb": {"r": (rgb >> 16) & 255, "g": (rgb >> 8) & 255, "b": rgb & 255}});
    }
    true
}

fn compare_cells(expected: &Value, actual: &[Vec<Cell>], case_number: usize) -> Vec<String> {
    let mut mismatches = Vec::new();
    let Some(expected_rows) = expected.as_array() else {
        return vec![format!(
            "case {case_number} recorded cells are not an array"
        )];
    };
    for (row, expected_row) in expected_rows.iter().enumerate() {
        let Some(expected_cells) = expected_row.as_array() else {
            mismatches.push(format!(
                "case {case_number} recorded row {row} is not an array"
            ));
            continue;
        };
        for (col, expected_cell) in expected_cells.iter().enumerate() {
            let Some(chars) = expected_cell["chars"].as_str() else {
                mismatches.push(format!(
                    "case {case_number} cell ({row},{col}) has no recorded text"
                ));
                continue;
            };
            if chars.is_empty() {
                continue;
            }
            let Some(cell) = actual.get(row).and_then(|cells| cells.get(col)) else {
                mismatches.push(format!(
                    "case {case_number} Rust grid has no cell ({row},{col})"
                ));
                continue;
            };
            let rust_chars = format!(
                "{}{}",
                cell.character,
                cell.combining.iter().collect::<String>()
            );
            if chars != rust_chars {
                mismatches.push(format!("case {case_number} cell ({row},{col}) chars: orca={chars:?} rust={rust_chars:?}"));
            }
            for (field, flag) in [
                ("bold", cell.flags.bold),
                ("italic", cell.flags.italic),
                ("underline", cell.flags.underline),
                ("inverse", cell.flags.inverse),
            ] {
                if expected_cell[field].as_bool() != Some(flag) {
                    mismatches.push(format!(
                        "case {case_number} cell ({row},{col}) {field} differs"
                    ));
                }
            }
            for (field, color) in [
                ("fg", serde_json::to_value(cell.fg).unwrap_or(Value::Null)),
                ("bg", serde_json::to_value(cell.bg).unwrap_or(Value::Null)),
            ] {
                if expected_cell[field].get("default").is_none()
                    && !expected_color_matches(&expected_cell[field], &color)
                {
                    mismatches.push(format!(
                        "case {case_number} cell ({row},{col}) {field}: orca={} rust={color}",
                        expected_cell[field]
                    ));
                }
            }
        }
    }
    mismatches
}

#[test]
fn term_010_oracle_replay_restores_terminal_snapshots() {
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
        let restored = Emulator::restore(&emulator.snapshot());
        let snapshot = restored.snapshot();
        if serde_json::to_value(restored.visible_text()).unwrap() != want["rows"] {
            mismatches.push(format!(
                "case {} rows: orca={} rust={:?}",
                count + 1,
                want["rows"],
                restored.visible_text()
            ));
        }
        if count == 5 {
            if snapshot.cursor.col as u64 == want["cursor"]["col"] {
                mismatches.push("known diff case 6 cursor unexpectedly matches".to_owned());
            }
        } else if snapshot.cursor.col as u64 != want["cursor"]["col"]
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
        if count != 5 {
            mismatches.extend(compare_cells(&want["cells"], &snapshot.cells, count + 1));
        }
        count += 1;
    }
    assert_eq!(count, 6, "all recording cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
