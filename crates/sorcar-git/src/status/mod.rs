//! Git status models and porcelain v2 reader.

mod conflict;
mod parse;
pub mod paths;
mod sort;

use crate::Git;
use serde::Serialize;

pub use conflict::{
    UnmergedStageRecord, conflict_kind_from_stages, conflict_xy_from_stages,
    parse_unmerged_stage_record,
};
pub use parse::{StatusParser, StatusRecord};
pub use sort::sort_status_entries;

/// Status of a changed path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileStatus {
    /// Content changed.
    Modified,
    /// New path.
    Added,
    /// Path removed.
    Deleted,
    /// Path renamed.
    Renamed,
    /// Path copied.
    Copied,
    /// Untracked path.
    Untracked,
}
/// Index/worktree area for a status row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusArea {
    /// In the index.
    Staged,
    /// In the working tree.
    Unstaged,
    /// Not tracked by Git.
    Untracked,
}
/// Kind of unresolved index conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// Deleted in both sides.
    BothDeleted,
    /// Added by current side.
    AddedByUs,
    /// Deleted by other side.
    DeletedByThem,
    /// Added by other side.
    AddedByThem,
    /// Deleted by current side.
    DeletedByUs,
    /// Added by both sides.
    BothAdded,
    /// Modified by both sides.
    BothModified,
}
/// Resolution grouping state used when sorting entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    /// Conflict remains unresolved.
    Unresolved,
    /// Conflict was resolved locally.
    ResolvedLocally,
}
/// One visible status row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusEntry {
    /// Current path.
    pub path: String,
    /// Kind of change.
    pub status: FileStatus,
    /// Index or working-tree area.
    pub area: StatusArea,
    /// Previous path for rename and copy records.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    /// Conflict kind, if the path is unmerged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict_kind: Option<ConflictKind>,
    /// Conflict resolution grouping state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict_resolution: Option<ConflictResolution>,
}
/// Branch metadata reported by porcelain headers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchMetadata {
    /// Current HEAD object id.
    pub head: Option<String>,
    /// Current local branch ref.
    pub branch: Option<String>,
    /// Configured upstream ref.
    pub upstream_name: Option<String>,
    /// Commits ahead of upstream.
    pub ahead: Option<usize>,
    /// Commits behind upstream.
    pub behind: Option<usize>,
}
/// Parsed status snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    /// Visible status entries.
    pub entries: Vec<GitStatusEntry>,
    /// Git output ordering, including deferred unmerged rows.
    #[serde(skip)]
    pub records: Vec<StatusRecord>,
    /// Branch data from porcelain headers.
    pub branch: BranchMetadata,
    /// Number of changed rows observed.
    pub status_length: usize,
    /// Whether the configured entry limit was exceeded.
    pub did_hit_limit: bool,
}

/// Read Git status with Orca's newline-delimited porcelain v2 stream arguments.
pub fn read_status(git: &Git, limit: usize) -> Result<GitStatus, crate::runner::GitError> {
    let bytes = git.run_bytes([
        "-c",
        "core.quotePath=false",
        "status",
        "--porcelain=v2",
        "--branch",
    ])?;
    // Parse the complete snapshot so staged and unmerged rows beyond the display cap remain available.
    let mut parser = StatusParser::new(0);
    let _ = parser.push(&bytes);
    parser.finish();
    let did_hit_limit = limit != 0 && parser.status_length > limit;
    if did_hit_limit {
        let mut visible = Vec::new();
        for entry in parser.entries {
            if visible.len() < limit
                || entry.area == StatusArea::Staged
                || entry.conflict_kind.is_some()
            {
                visible.push(entry);
            }
        }
        parser.entries = visible;
    }
    Ok(GitStatus {
        entries: parser.entries,
        records: parser.records,
        branch: parser.branch,
        status_length: parser.status_length,
        did_hit_limit,
    })
}

/// Parse one Git porcelain status character. Unknown or empty values map to modified, matching Orca.
pub fn parse_status_char(value: &str) -> FileStatus {
    match value {
        "A" => FileStatus::Added,
        "D" => FileStatus::Deleted,
        "R" => FileStatus::Renamed,
        "C" => FileStatus::Copied,
        _ => FileStatus::Modified,
    }
}

/// Normalize a user-provided status limit, using Orca's default for invalid values.
pub fn resolve_status_limit(value: Option<f64>) -> usize {
    match value {
        Some(value)
            if value.is_finite()
                && value.fract() == 0.0
                && value >= 0.0
                && value <= usize::MAX as f64 =>
        {
            value as usize
        }
        _ => 1_000,
    }
}

/// Apply the display cap while retaining a previous overflow indication.
pub fn cap_status_entries<T: Clone>(
    entries: &[T],
    limit: usize,
    previous_did_hit_limit: bool,
    previous_status_length: usize,
) -> (Vec<T>, Option<usize>) {
    let exceeded = limit > 0 && entries.len() > limit;
    if !exceeded && !previous_did_hit_limit {
        return (entries.to_vec(), None);
    }
    let visible = if exceeded { &entries[..limit] } else { entries };
    (
        visible.to_vec(),
        Some(previous_status_length.max(entries.len())),
    )
}

/// Status label used by source control rows.
pub fn status_label(status: FileStatus) -> char {
    match status {
        FileStatus::Modified => 'M',
        FileStatus::Added => 'A',
        FileStatus::Deleted => 'D',
        FileStatus::Renamed => 'R',
        FileStatus::Untracked => 'U',
        FileStatus::Copied => 'C',
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_repo::TestRepo;

    #[test]
    fn git_001_reads_portable_unicode_path_from_real_repo() {
        let repo = TestRepo::with_commit();
        assert!(repo.dir.path().exists());
        assert_eq!(repo.read("README.md"), "hello\n");
        let rel = std::path::Path::new("é dir").join("ü.txt");
        std::fs::create_dir_all(repo.path.join("é dir")).expect("mkdir");
        std::fs::write(repo.path.join(&rel), "contents\n").expect("write");
        repo.runner()
            .run(["add", "--", rel.to_str().expect("utf8 path")])
            .expect("stage");
        let status = read_status(&repo.runner(), 100).expect("status");
        assert!(status.entries.iter().any(|e| e.path == "é dir/ü.txt"));
    }

    #[test]
    fn git_004_status_labels_match_orca() {
        let statuses = [
            FileStatus::Modified,
            FileStatus::Added,
            FileStatus::Deleted,
            FileStatus::Renamed,
            FileStatus::Untracked,
            FileStatus::Copied,
        ];
        assert_eq!(statuses.map(status_label), ['M', 'A', 'D', 'R', 'U', 'C']);
    }

    #[cfg(unix)]
    #[test]
    fn git_001_reads_tab_and_newline_paths_from_real_repo() {
        let repo = TestRepo::with_commit();
        let tab = "tab\tname.txt";
        let newline = "line\nname.txt";
        std::fs::write(repo.path.join(tab), "tab\n").expect("write tab");
        std::fs::write(repo.path.join(newline), "newline\n").expect("write newline");
        repo.runner()
            .run(["add", "--", tab, newline])
            .expect("stage paths");
        let status = read_status(&repo.runner(), 100).expect("status");
        assert!(status.entries.iter().any(|e| e.path == tab));
        assert!(status.entries.iter().any(|e| e.path == newline));
    }

    #[test]
    fn git_002_real_status_caps_1002_untracked_files() {
        let repo = TestRepo::empty();
        for i in 0..1002 {
            std::fs::write(repo.path.join(format!("file-{i:04}.txt")), "x\n").expect("write");
        }
        let result = read_status(&repo.runner(), 1000).expect("status");
        assert!(result.did_hit_limit);
        assert_eq!(result.status_length, 1002);
        assert_eq!(result.entries.len(), 1000);
    }

    #[test]
    fn git_002_status_keeps_staged_entries_and_unmerged_records_past_cap() {
        let repo = TestRepo::with_commit();
        for i in 0..1002 {
            std::fs::write(repo.path.join(format!("u-{i:04}")), "x\n").expect("write");
        }
        repo.runner().run(["add", "--", "u-0000"]).expect("stage");
        let git = repo.runner();
        let mut hashes = Vec::new();
        for bytes in [b"a\n".as_slice(), b"b\n", b"c\n"] {
            hashes.push(
                String::from_utf8_lossy(
                    &git.run_with_stdin(["hash-object", "-w", "--stdin"], bytes)
                        .expect("hash"),
                )
                .trim()
                .to_owned(),
            );
        }
        let mut records = String::new();
        for (i, oid) in hashes.iter().enumerate() {
            records.push_str(&format!("100644 {oid} {}\tconflict\n", i + 1));
        }
        git.run_with_stdin(["update-index", "--index-info"], records.as_bytes())
            .expect("install stages");
        let result = read_status(&git, 1).expect("status");
        assert!(
            result
                .entries
                .iter()
                .any(|e| e.path == "u-0000" && e.area == StatusArea::Staged)
        );
        assert!(
            result
                .records
                .iter()
                .any(|r| matches!(r,StatusRecord::Unmerged(s) if s.contains("conflict")))
        );
    }
}
