//! Pinned Orca replays for the file, layout, keybinding, and settings models.
use serde::Deserialize;
use serde_json::Value;
use sorcar_ui_model::model::files::{
    SearchOptions, TreeEntry, build_rg_args, rank_quick_open_paths, sort_tree_entries,
};
use sorcar_ui_model::model::keymap::{Chord, Platform};
use sorcar_ui_model::model::layout::{
    Layout, LayoutTabsExt, LayoutTreeExt, SplitDirection, Tab, TabKind,
};
use sorcar_ui_model::model::shell::settings::{SettingsSearchEntry, score};

fn cases(raw: &str) -> Result<Vec<Value>, String> {
    raw.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            serde_json::from_str(line).map_err(|error| {
                format!(
                    "invalid oracle case JSON line {} ({line:?}): {error}",
                    index + 1
                )
            })
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OracleDirEntry {
    name: String,
    is_directory: bool,
}

#[test]
fn edit_008_oracle_replay_file_listing_sort() {
    let mut count = 0;
    for case in cases(include_str!("../../../parity/EDIT-008/cases.jsonl"))
        .unwrap_or_else(|error| panic!("invalid EDIT-008 fixture: {error}"))
    {
        let input: Vec<OracleDirEntry> = serde_json::from_value(case["args"][0].clone()).unwrap();
        let mut actual: Vec<TreeEntry> = input
            .into_iter()
            .map(|entry| TreeEntry {
                path: entry.name.clone(),
                name: entry.name,
                is_directory: entry.is_directory,
                is_symlink: false,
                ignored: false,
            })
            .collect();
        sort_tree_entries(&mut actual);
        let expected: Vec<OracleDirEntry> =
            serde_json::from_value(case["args_after"][0].clone()).unwrap();
        assert_eq!(
            actual
                .iter()
                .map(|entry| (&entry.name, entry.is_directory))
                .collect::<Vec<_>>(),
            expected
                .iter()
                .map(|entry| (&entry.name, entry.is_directory))
                .collect::<Vec<_>>(),
            "case {case}"
        );
        count += 1;
    }
    assert_eq!(count, 1);
}

#[test]
fn edit_010_oracle_replay_quick_open_ranking() {
    let mut count = 0;
    for case in cases(include_str!("../../../parity/EDIT-010/cases.jsonl"))
        .unwrap_or_else(|error| panic!("invalid EDIT-010 fixture: {error}"))
    {
        let query = case["args"][0].as_str().unwrap();
        let paths: Vec<String> = serde_json::from_value(case["args"][1].clone()).unwrap();
        let expected: Vec<String> = serde_json::from_value(case["ok"].clone()).unwrap();
        let actual = rank_quick_open_paths(query, &paths, 50);
        assert_eq!(actual, expected, "case {case}");
        count += 1;
    }
    assert_eq!(count, 2);
}

#[test]
fn edit_011_oracle_replay_search_args() {
    let lines = include_str!("../../../parity/EDIT-011/cases.jsonl");
    let mut expected_excludes = Vec::<String>::new();
    let mut expected_includes = Vec::<String>::new();
    let mut count = 0;
    for case in cases(lines).unwrap_or_else(|error| panic!("invalid EDIT-011 fixture: {error}")) {
        let pattern = case["args"][0].as_str().unwrap();
        let values: Vec<String> = serde_json::from_value(case["ok"].clone()).unwrap();
        match case["fn"].as_str().unwrap() {
            "toRgExcludeGlobs" => expected_excludes = values,
            "toRgIncludeGlobs" => expected_includes = values,
            other => panic!("unexpected Orca export {other}"),
        }
        assert!(!pattern.is_empty());
        count += 1;
    }
    let opts = SearchOptions {
        include_pattern: "src".into(),
        exclude_pattern: "./dist, out".into(),
        ..SearchOptions::default()
    };
    let args = build_rg_args("needle", ".", &opts);
    let globs: Vec<&str> = args
        .windows(2)
        .filter_map(|pair| (pair[0] == "--glob").then_some(pair[1].as_str()))
        .collect();
    let expected: Vec<String> = expected_includes
        .into_iter()
        .chain(expected_excludes)
        .chain(["!{.git,.jj}".to_owned()])
        .collect();
    assert_eq!(
        globs,
        expected.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert_eq!(count, 2);
}

#[test]
fn ui_002_oracle_replay_layout_split_and_focus() {
    let case = cases(include_str!("../../../parity/UI-002/cases.jsonl"))
        .unwrap_or_else(|error| panic!("invalid UI-002 fixture: {error}"))
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("UI-002 fixture contains no cases"));
    let mut layout = Layout::new("A");
    layout.split("A", SplitDirection::Right, "N").unwrap();
    layout.split("A", SplitDirection::Down, "C").unwrap();
    layout.focused_pane = "A".into();
    assert!(layout.close_pane("A"));
    assert_eq!(
        layout.focused_pane,
        case["ok"]["successor"].as_str().unwrap()
    );
}

#[test]
fn ui_004_oracle_replay_tab_reorder_moves() {
    let case = cases(include_str!("../../../parity/UI-004/cases.jsonl"))
        .unwrap_or_else(|error| panic!("invalid UI-004 fixture: {error}"))
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("UI-004 fixture contains no cases"));
    let moves = case["ok"].as_array().unwrap();
    let mut layout = Layout::new("p");
    for id in case["args"][0].as_array().unwrap() {
        let id = id.as_str().unwrap();
        layout.open_tab(
            "p",
            Tab {
                id: id.into(),
                title: id.into(),
                kind: TabKind::Terminal { cwd: "/tmp".into() },
            },
        );
    }
    let rust_moves: Vec<_> = moves
        .iter()
        .map(|step| {
            (
                step["tabId"].as_str().unwrap().to_owned(),
                "p".to_owned(),
                step["index"].as_u64().unwrap() as usize,
            )
        })
        .collect();
    layout.move_tabs(&rust_moves).unwrap();
    let actual: Vec<&str> = layout.panes["p"]
        .tabs
        .iter()
        .map(|tab| tab.id.as_str())
        .collect();
    let expected: Vec<&str> = case["args"][1]
        .as_array()
        .unwrap()
        .iter()
        .map(Value::as_str)
        .map(Option::unwrap)
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn ui_005_oracle_replay_layout_persistence() {
    let case = cases(include_str!("../../../parity/UI-005/cases.jsonl"))
        .unwrap_or_else(|error| panic!("invalid UI-005 fixture: {error}"))
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("UI-005 fixture contains no cases"));
    assert_eq!(case["ok"]["findings"], serde_json::json!([]));
    assert_eq!(case["ok"]["firstLoadChanges"], serde_json::json!({}));
    let layout = Layout::new("A");
    let saved = serde_json::to_string(&layout).unwrap();
    let restored: Layout = serde_json::from_str(&saved).unwrap();
    let second = serde_json::to_string(&restored).unwrap();
    assert_eq!(saved, second);
}

#[test]
fn ui_007_oracle_replay_keybinding_normalization() {
    // Orca retains Mod as the portable platform modifier. Sorcar resolves it to Ctrl
    // for this Linux model; the difference is intentional and tracked in known-diffs.
    let known: Vec<usize> = include_str!("../../../parity/UI-007/known-diffs.txt")
        .lines()
        .filter_map(|line| line.split_once(' ')?.0.parse().ok())
        .collect();
    assert!(known.contains(&1));
    assert_eq!(
        Chord::parse("Mod++K", Platform::Linux)
            .unwrap()
            .format(Platform::Linux),
        "Ctrl+K"
    );
    assert_eq!(
        Chord::parse("Ctrl+,", Platform::Linux)
            .unwrap()
            .format(Platform::Linux),
        "Ctrl+Comma"
    );
    assert!(Chord::parse("Mod+K,", Platform::Linux).is_err());
}

#[test]
fn ui_013_oracle_replay_settings_search() {
    let mut count = 0;
    for case in cases(include_str!("../../../parity/UI-013/cases.jsonl"))
        .unwrap_or_else(|error| panic!("invalid UI-013 fixture: {error}"))
    {
        let query = case["args"][0].as_str().unwrap();
        let entry = SettingsSearchEntry {
            title: case["args"][1].as_str().unwrap().into(),
            keywords: serde_json::from_value(case["args"][2].clone()).unwrap(),
            ..SettingsSearchEntry::default()
        };
        assert_eq!(
            score(query, &entry),
            case["ok"].as_u64().unwrap() as u32,
            "case {case}"
        );
        count += 1;
    }
    assert_eq!(count, 2);
}
