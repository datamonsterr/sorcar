use super::*;
use crate::test_repo::TestRepo;

#[test]
fn git_013_reads_cached_removed_file_as_added_worktree_content() {
    let repo = TestRepo::with_commit();
    repo.git(&["rm", "-q", "--cached", "README.md"]);
    let result = read_diff_content(&repo.runner(), "README.md", DiffScope::Unstaged).unwrap();
    assert_eq!(result.original, "");
    assert_eq!(result.modified, "hello\n");
    assert_eq!(result.kind, DiffKind::Text);
}

#[test]
fn git_013_marks_nul_content_binary_and_applies_textconv() {
    let repo = TestRepo::empty();
    repo.write(".gitattributes", "*.bin diff=nul\n");
    repo.write("data.bin", "one\0");
    repo.git(&["config", "diff.nul.textconv", "git hash-object --stdin <"]);
    repo.git(&["add", ".gitattributes", "data.bin"]);
    repo.commit_all("base");
    repo.write("raw.dat", "binary\0");
    let raw = read_diff_content(&repo.runner(), "raw.dat", DiffScope::Unstaged).unwrap();
    assert_eq!(raw.kind, DiffKind::Binary);
    repo.write("data.bin", "two\0");
    let unstaged = read_diff_content(&repo.runner(), "data.bin", DiffScope::Unstaged).unwrap();
    assert_eq!(unstaged.kind, DiffKind::Text);
    assert_ne!(unstaged.original, "");
    assert_ne!(unstaged.modified, "");
    repo.git(&["add", "data.bin"]);
    let result = read_diff_content(&repo.runner(), "data.bin", DiffScope::Staged).unwrap();
    assert_eq!(result.kind, DiffKind::Text);
    assert_ne!(result.original, "");
    assert_ne!(result.modified, "");
}

#[test]
fn git_014_counts_added_and_removed_lines_with_crlf_insensitivity() {
    assert_eq!(
        compute_line_stats("", "first\nsecond\n"),
        DiffLineStats {
            added: 2,
            removed: 0
        }
    );
    assert_eq!(
        compute_line_stats("one\ntwo\nthree\n", "one\r\ntwo changed\r\nthree\r\n"),
        DiffLineStats {
            added: 1,
            removed: 1
        }
    );
}

#[test]
fn git_015_builds_hunks_rows_and_navigates_changes() {
    let model = build_diff_model(
        "src/hello.ts",
        "export const hello = \"world\"",
        "export const hello = \"golden daily loop\"",
        DiffOptions::default(),
    );
    assert_eq!(model.title, "src/hello.ts (diff)");
    assert_eq!(model.original, "export const hello = \"world\"");
    assert_eq!(model.modified, "export const hello = \"golden daily loop\"");
    assert_eq!(model.hunks.len(), 1);
    assert_eq!(model.side_by_side_rows.len(), 1);
    let ignored = build_diff_model(
        "f",
        "word  ",
        "word",
        DiffOptions {
            ignore_whitespace: true,
            context_lines: 3,
        },
    );
    assert!(ignored.hunks.is_empty());
    let mut cursor = NavigationCursor::default();
    assert_eq!(cursor.next_change(2), Some(0));
    assert_eq!(cursor.next_change(2), Some(1));
}
