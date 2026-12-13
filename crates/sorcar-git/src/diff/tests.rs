use super::*;
use crate::test_repo::TestRepo;

fn is_hash(s: &str) -> bool {
    let s = s.trim();
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[test]
fn git_013_reads_cached_removed_file_as_added_worktree_content() {
    let repo = TestRepo::empty();
    repo.write("f.txt", "line one\n");
    repo.commit_all("add f");
    repo.git(&["rm", "-q", "--cached", "f.txt"]);
    let result = read_diff_content(&repo.runner(), "f.txt", DiffScope::Unstaged).unwrap();
    assert_eq!(result.original, "");
    assert_eq!(result.modified, "line one\n");
    assert_eq!(result.kind, DiffKind::Text);
}

#[test]
fn git_013_marks_a_bin_file_with_nul_as_binary() {
    let repo = TestRepo::with_commit();
    repo.write("raw.bin", "binary\0data");
    repo.git(&["add", "-N", "raw.bin"]);
    let raw = read_diff_content(&repo.runner(), "raw.bin", DiffScope::Unstaged).unwrap();
    assert_eq!(raw.kind, DiffKind::Binary);
}

#[test]
fn git_013_applies_textconv_to_index_head_and_worktree_sides() {
    let repo = TestRepo::empty();
    repo.write(".gitattributes", "*.bin diff=nul\n");
    repo.write("data.bin", "one\0");
    // Portable textconv: git runs it through sh (also on Git for Windows) and prints a hash.
    repo.git(&["config", "diff.nul.textconv", "git hash-object --stdin <"]);
    repo.commit_all("base");
    repo.write("data.bin", "two\0");
    let unstaged = read_diff_content(&repo.runner(), "data.bin", DiffScope::Unstaged).unwrap();
    assert_eq!(unstaged.kind, DiffKind::Text);
    assert!(is_hash(&unstaged.original), "{:?}", unstaged.original);
    assert!(is_hash(&unstaged.modified), "{:?}", unstaged.modified);
    assert_ne!(unstaged.original, unstaged.modified);
    repo.git(&["add", "data.bin"]);
    let staged = read_diff_content(&repo.runner(), "data.bin", DiffScope::Staged).unwrap();
    assert_eq!(staged.kind, DiffKind::Text);
    assert_eq!(staged.original, unstaged.original);
    assert_eq!(staged.modified, unstaged.modified);
}

#[test]
fn git_014_counts_an_added_file() {
    assert_eq!(
        compute_line_stats("", "first\nsecond\n", "added"),
        DiffLineStats {
            added: 2,
            removed: 0
        }
    );
}

#[test]
fn git_014_ignores_crlf_against_an_lf_index_version() {
    assert_eq!(
        compute_line_stats(
            "one\ntwo\nthree\n",
            "one\r\ntwo changed\r\nthree\r\n",
            "modified"
        ),
        DiffLineStats {
            added: 1,
            removed: 1
        }
    );
}

#[test]
fn git_015_aligns_one_changed_hunk_with_title() {
    let original = "export const hello = \"world\"";
    let modified = "export const hello = \"golden daily loop\"";
    let model = build_diff_model("src/hello.ts", original, modified, DiffOptions::default());
    assert_eq!(model.title, "src/hello.ts (diff)");
    assert_eq!(model.hunks.len(), 1);
    let row = &model.side_by_side_rows[0];
    assert_eq!(model.side_by_side_rows.len(), 1);
    assert_eq!(
        row.original.as_ref().map(|c| c.text.as_str()),
        Some(original)
    );
    assert_eq!(
        row.modified.as_ref().map(|c| c.text.as_str()),
        Some(modified)
    );
    let kinds: Vec<_> = model.inline_rows.iter().map(|l| l.kind).collect();
    assert_eq!(kinds, [DiffLineKind::Removed, DiffLineKind::Added]);
}

#[test]
fn git_015_next_change_visits_first_then_second_hunk() {
    let original: String = (1..=20).map(|i| format!("line {i}\n")).collect();
    let modified = original
        .replace("line 2\n", "line two\n")
        .replace("line 18\n", "line eighteen\n");
    let model = build_diff_model(
        "f",
        &original,
        &modified,
        DiffOptions {
            ignore_whitespace: false,
            context_lines: 1,
        },
    );
    assert_eq!(model.hunks.len(), 2);
    let mut cursor = NavigationCursor::default();
    assert_eq!(cursor.next_change(model.hunks.len()), Some(0));
    assert_eq!(cursor.next_change(model.hunks.len()), Some(1));
    assert_eq!(model.hunks[1].original_range.start, 16);
}

#[test]
fn git_015_ignore_whitespace_hides_trailing_space_changes() {
    let opts = DiffOptions {
        ignore_whitespace: true,
        context_lines: 3,
    };
    assert!(
        build_diff_model("f", "word  \nnext\n", "word\nnext\n", opts)
            .hunks
            .is_empty()
    );
    let shown = build_diff_model("f", "word  \n", "word\n", DiffOptions::default());
    assert_eq!(shown.hunks.len(), 1);
}

#[test]
fn git_013_unified_diff_text_has_headers_and_hunks() {
    let content = DiffContent {
        original: "old line\nkeep\n".to_string(),
        modified: "new line\nkeep\n".to_string(),
        kind: DiffKind::Text,
    };
    let out = unified_diff("src/lib.rs", &content);
    assert!(
        out.starts_with("--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ "),
        "{out}"
    );
    assert!(out.contains("-old line\n"), "{out}");
    assert!(out.contains("+new line\n"), "{out}");
}

#[test]
fn git_013_unified_diff_binary() {
    let content = DiffContent {
        original: "a\0b".to_string(),
        modified: "c\0d".to_string(),
        kind: DiffKind::Binary,
    };
    assert_eq!(unified_diff("img.bin", &content), "Binary files differ");
}

#[test]
fn git_013_unified_diff_added_file() {
    let content = DiffContent {
        original: String::new(),
        modified: "first\nsecond\n".to_string(),
        kind: DiffKind::Text,
    };
    let out = unified_diff("new.txt", &content);
    assert!(out.contains("--- a/new.txt\n+++ b/new.txt\n"), "{out}");
    assert!(out.contains("+first\n+second\n"), "{out}");
}
