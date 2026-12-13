//! GIT-004 oracle replay: every call rust-anything recorded from Orca's
//! `compareGitStatusEntries` (parity/GIT-004/cases.jsonl) is replayed through
//! `sort_status_entries`. Runs without node.

use serde_json::Value;
use sorcar_git::status::{
    ConflictResolution, FileStatus, GitStatusEntry, StatusArea, sort_status_entries,
};

const CASES: &str = include_str!("../../../../parity/GIT-004/cases.jsonl");

fn entry(v: &Value, tag: &str) -> GitStatusEntry {
    let s = |k: &str| v.get(k).and_then(Value::as_str);
    GitStatusEntry {
        path: s("path").unwrap_or_default().to_string(),
        status: match s("status") {
            Some("added") => FileStatus::Added,
            Some("deleted") => FileStatus::Deleted,
            Some("renamed") => FileStatus::Renamed,
            Some("copied") => FileStatus::Copied,
            Some("untracked") => FileStatus::Untracked,
            _ => FileStatus::Modified,
        },
        area: match s("area") {
            Some("staged") => StatusArea::Staged,
            Some("untracked") => StatusArea::Untracked,
            _ => StatusArea::Unstaged,
        },
        // Not read by the sort: marks which input ended up first.
        old_path: Some(tag.to_string()),
        index_oid: None,
        conflict_kind: None,
        conflict_resolution: match s("conflictStatus") {
            Some("unresolved") => Some(ConflictResolution::Unresolved),
            Some("resolved_locally") => Some(ConflictResolution::ResolvedLocally),
            _ => None,
        },
    }
}

/// The sign of the comparison as the Rust sort sees it: sorting [a, b] and [b, a]
/// tells "a first", "b first" and "equal" (stable order kept both times) apart.
fn rust_sign(a: &Value, b: &Value) -> i64 {
    let first = |x: &Value, xt: &str, y: &Value, yt: &str| {
        let mut v = vec![entry(x, xt), entry(y, yt)];
        sort_status_entries(&mut v);
        v[0].old_path.clone().unwrap_or_default()
    };
    match (
        first(a, "a", b, "b").as_str(),
        first(b, "b", a, "a").as_str(),
    ) {
        ("a", "a") => -1,
        ("b", "b") => 1,
        _ => 0,
    }
}

#[test]
fn git_004_oracle_replay_compare_status_entries() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|l| !l.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).expect("case is JSON");
        assert_eq!(case["fn"], "compareGitStatusEntries");
        let args = case["args"].as_array().expect("args");
        let ok = case["ok"].as_f64().expect("recorded a number");
        let want = if ok < 0.0 {
            -1
        } else if ok > 0.0 {
            1
        } else {
            0
        };
        let got = rust_sign(&args[0], &args[1]);
        n += 1;
        if want != got {
            mismatches.push(format!(
                "case {n}: {} vs {}: orca {want}, rust {got}",
                args[0]["path"], args[1]["path"]
            ));
        }
    }
    assert!(n > 0, "no recorded cases");
    assert!(
        mismatches.is_empty(),
        "{} of {n} recorded cases differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
