//! Porcelain v2 status parsing and reading (GIT-001..004).
#![allow(missing_docs)]

use crate::Git;
use serde::Serialize;

/// Status of a changed path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Untracked,
}
/// Index/worktree area holding a status row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusArea {
    Staged,
    Unstaged,
    Untracked,
}
/// Conflict category inferred from index stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    BothDeleted,
    AddedByUs,
    DeletedByThem,
    AddedByThem,
    DeletedByUs,
    BothAdded,
    BothModified,
}
/// One visible status row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusEntry {
    pub path: String,
    pub status: FileStatus,
    pub area: StatusArea,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict_kind: Option<ConflictKind>,
    /// Conflict state for sorting unresolved and locally resolved entries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict_resolution: Option<ConflictResolution>,
}
/// Conflict resolution grouping state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    Unresolved,
    ResolvedLocally,
}
/// Branch metadata from porcelain headers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchMetadata {
    pub head: Option<String>,
    pub branch: Option<String>,
    pub upstream_name: Option<String>,
    pub ahead: Option<usize>,
    pub behind: Option<usize>,
}
/// Parsed status result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub entries: Vec<GitStatusEntry>,
    /// Git output ordering, including deferred unmerged rows.
    #[serde(skip)]
    pub records: Vec<StatusRecord>,
    pub branch: BranchMetadata,
    pub status_length: usize,
    pub did_hit_limit: bool,
}
/// Incremental parser: arbitrary byte chunks, including splits inside records, are accepted.
#[derive(Debug, Default)]
pub struct StatusParser {
    carry: Vec<u8>,
    pending_header: Option<Vec<u8>>,
    pub entries: Vec<GitStatusEntry>,
    /// Git output ordering, including deferred unmerged rows.
    pub records: Vec<StatusRecord>,
    pub branch: BranchMetadata,
    pub status_length: usize,
    limit: usize,
}
/// One changed entry or deferred unmerged porcelain record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusRecord {
    Entry(GitStatusEntry),
    Unmerged(String),
}
impl StatusParser {
    /// Create parser with `limit` (zero means unlimited).
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }
    /// Add bytes from a subprocess stream.
    pub fn push(&mut self, chunk: &[u8]) {
        self.carry.extend_from_slice(chunk);
        while let Some(i) = self.carry.iter().position(|b| *b == 0 || *b == b'\n') {
            let record = self.carry.drain(..=i).collect::<Vec<_>>();
            let field = &record[..record.len() - 1];
            if record.last() == Some(&b'\n') {
                self.parse_line(field);
                continue;
            }
            if let Some(header) = self.pending_header.take() {
                let mut combined = header;
                combined.push(b'\t');
                combined.extend_from_slice(field);
                self.parse_line(&combined);
            } else if field.starts_with(b"2 ") || field.starts_with(b"u ") {
                self.pending_header = Some(field.to_vec());
            } else {
                self.parse_line(field);
            }
        }
    }
    /// Flush final unterminated record.
    pub fn finish(&mut self) {
        if !self.carry.is_empty() {
            let line = std::mem::take(&mut self.carry);
            if let Some(mut header) = self.pending_header.take() {
                header.push(b'\t');
                header.extend_from_slice(&line);
                self.parse_line(&header);
            } else {
                self.parse_line(&line);
            }
        }
    }
    fn parse_line(&mut self, line: &[u8]) {
        if line.is_empty() {
            return;
        }
        let s = String::from_utf8_lossy(line);
        if let Some(v) = s.strip_prefix("# branch.oid ") {
            self.branch.head = Some(v.to_string());
            return;
        }
        if let Some(v) = s.strip_prefix("# branch.head ") {
            if v != "(detached)" {
                self.branch.branch = Some(format!("refs/heads/{v}"));
            }
            return;
        }
        if let Some(v) = s.strip_prefix("# branch.upstream ") {
            self.branch.upstream_name = Some(v.into());
            return;
        }
        if let Some(v) = s.strip_prefix("# branch.ab +") {
            if let Some((a, b)) = v.split_once(" -") {
                self.branch.ahead = a.parse().ok();
                self.branch.behind = b.parse().ok();
            }
            return;
        }
        if let Some(path) = s.strip_prefix("? ") {
            self.push_entry(
                path,
                FileStatus::Untracked,
                StatusArea::Untracked,
                None,
                None,
            );
            return;
        }
        if s.starts_with("1 ") || s.starts_with("2 ") {
            self.parse_changed(&s);
            return;
        }
        if s.starts_with("u ") {
            self.status_length += 1;
            self.records.push(StatusRecord::Unmerged(s.into_owned()));
        }
    }
    fn parse_changed(&mut self, s: &str) {
        let (fixed, path_field) = s.split_once('\t').map_or((s, None), |(a, b)| (a, Some(b)));
        let fields = fixed.splitn(9, ' ').collect::<Vec<_>>();
        if fields.len() < 9 {
            return;
        }
        let xy = fields[1].as_bytes();
        let path = if fields[0] == "2" {
            fields.get(9).copied().unwrap_or("")
        } else {
            fields[8]
        };
        let old = if fields[0] == "2" { path_field } else { None };
        for (pos, area) in [(0, StatusArea::Staged), (1, StatusArea::Unstaged)] {
            let c = *xy.get(pos).unwrap_or(&b'.');
            if c != b'.' {
                let status = match c {
                    b'A' => FileStatus::Added,
                    b'D' => FileStatus::Deleted,
                    b'R' => FileStatus::Renamed,
                    b'C' => FileStatus::Copied,
                    _ => FileStatus::Modified,
                };
                self.push_entry(path, status, area, old, None);
            }
        }
    }
    fn push_entry(
        &mut self,
        path: &str,
        status: FileStatus,
        area: StatusArea,
        old: Option<&str>,
        conflict: Option<ConflictKind>,
    ) {
        self.status_length += 1;
        let visible = self.limit == 0 || self.status_length <= self.limit;
        if visible || area == StatusArea::Staged || conflict.is_some() {
            self.entries.push(GitStatusEntry {
                path: path.into(),
                status,
                area,
                old_path: old.map(str::to_owned),
                conflict_kind: conflict,
                conflict_resolution: conflict.map(|_| ConflictResolution::Unresolved),
            });
            if let Some(entry) = self.entries.last() {
                self.records.push(StatusRecord::Entry(entry.clone()));
            }
        }
    }
    /// Whether more rows than the configured cap were observed.
    pub fn did_hit_limit(&self) -> bool {
        self.limit > 0 && self.status_length > self.limit
    }
}
/// Map Git's index stage numbers to porcelain conflict kind.
pub fn conflict_kind_from_stages(stages: &[u8]) -> Option<ConflictKind> {
    let mut m = 0;
    for s in stages {
        if (1..=3).contains(s) {
            m |= 1 << (s - 1)
        }
    }
    match m {
        1 => Some(ConflictKind::BothDeleted),
        2 => Some(ConflictKind::AddedByUs),
        3 => Some(ConflictKind::DeletedByThem),
        4 => Some(ConflictKind::AddedByThem),
        5 => Some(ConflictKind::DeletedByUs),
        6 => Some(ConflictKind::BothAdded),
        7 => Some(ConflictKind::BothModified),
        _ => None,
    }
}
/// Porcelain v2 XY key corresponding to a set of conflict index stages.
pub fn conflict_xy_from_stages(stages: &[u8]) -> &'static str {
    let mut m = 0u8;
    for s in stages {
        if (1..=3).contains(s) {
            m |= 1 << (s - 1)
        }
    }
    match m {
        1 => "DD",
        2 => "AU",
        3 => "UD",
        4 => "UA",
        5 => "DU",
        6 => "AA",
        7 => "UU",
        _ => "",
    }
}
/// One parsed `git ls-files -u -z` stage record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmergedStageRecord {
    pub path: String,
    pub mode: String,
    pub stage: u8,
}
/// Parse a single mode/object/stage-tab-path index record, rejecting stage zero and missing tabs.
pub fn parse_unmerged_stage_record(bytes: &[u8]) -> Option<UnmergedStageRecord> {
    let tab = bytes.iter().position(|b| *b == b'\t')?;
    let head = std::str::from_utf8(&bytes[..tab]).ok()?;
    let mut f = head.split(' ');
    let mode = f.next()?;
    let _oid = f.next()?;
    let stage = f.next()?.parse::<u8>().ok()?;
    if mode.is_empty() || !(1..=3).contains(&stage) {
        return None;
    }
    Some(UnmergedStageRecord {
        path: String::from_utf8_lossy(&bytes[tab + 1..]).into_owned(),
        mode: mode.into(),
        stage,
    })
}
/// Read status with Git's porcelain v2 interface.
pub fn read_status(git: &Git, limit: usize) -> Result<GitStatus, crate::runner::GitError> {
    let bytes = git.run_bytes([
        "status",
        "--porcelain=v2",
        "-z",
        "--branch",
        "--untracked-files=all",
    ])?;
    let mut p = StatusParser::new(limit);
    p.push(&bytes);
    p.finish();
    let did_hit_limit = p.did_hit_limit();
    Ok(GitStatus {
        entries: p.entries,
        records: p.records,
        branch: p.branch,
        status_length: p.status_length,
        did_hit_limit,
    })
}
/// Compact display label, matching Orca.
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
/// Sort conflict rows first, then paths using numeric-aware ordering.
pub fn sort_status_entries(entries: &mut [GitStatusEntry]) {
    entries.sort_by(|a, b| {
        let rank = |e: &GitStatusEntry| match e.conflict_resolution {
            Some(ConflictResolution::Unresolved) => 0,
            Some(ConflictResolution::ResolvedLocally) => 1,
            None => 2,
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| natural_cmp(&a.path, &b.path))
    });
}
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut i, mut j) = (0, 0);
    let (aa, bb) = (a.as_bytes(), b.as_bytes());
    while i < aa.len() && j < bb.len() {
        if aa[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < aa.len() && aa[i].is_ascii_digit() {
                i += 1
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1
            }
            let (x, y) = (&a[si..i], &b[sj..j]);
            let ord = x
                .trim_start_matches('0')
                .len()
                .cmp(&y.trim_start_matches('0').len())
                .then_with(|| x.trim_start_matches('0').cmp(y.trim_start_matches('0')));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else {
            let ord = aa[i].to_ascii_lowercase().cmp(&bb[j].to_ascii_lowercase());
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1
        }
    }
    aa.len().cmp(&bb.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn git_001_incremental_rename_and_split_untracked() {
        let mut p = StatusParser::new(0);
        p.push(b"2 R. N... 100644 100644 100644 aaaa bbbb R100 new.ts\told.ts\n? partial");
        p.push(b"-name.txt\n");
        p.finish();
        assert_eq!(p.entries[0].old_path.as_deref(), Some("old.ts"));
        assert_eq!(p.entries[1].path, "partial-name.txt");
    }
    #[test]
    fn git_001_emits_both_areas_and_ignores_record_order() {
        let mut p = StatusParser::new(0);
        p.push(b"1 MM N... 100644 100644 100644 aaaa bbbb dir/file name.ts\n");
        assert_eq!(p.entries.len(), 2);
    }
    #[test]
    fn git_001_preserves_conflicts_in_input_order() {
        let mut p = StatusParser::new(0);
        p.push(b"? before.ts\nu UU N... 100644 100644 100644 100644 aa bb cc conflict.ts\n? after.ts\n");
        assert!(matches!(&p.records[0],StatusRecord::Entry(e) if e.path=="before.ts"));
        assert!(
            matches!(&p.records[1],StatusRecord::Unmerged(line) if line.ends_with("conflict.ts"))
        );
        assert!(matches!(&p.records[2],StatusRecord::Entry(e) if e.path=="after.ts"));
    }
    #[test]
    fn git_003_maps_index_stage_sets() {
        assert_eq!(
            [
                vec![1],
                vec![2],
                vec![1, 2],
                vec![3],
                vec![1, 3],
                vec![2, 3],
                vec![1, 2, 3]
            ]
            .iter()
            .map(|s| conflict_xy_from_stages(s))
            .collect::<Vec<_>>(),
            ["DD", "AU", "UD", "UA", "DU", "AA", "UU"]
        );
    }
    #[test]
    fn git_003_parses_stage_records_and_rejects_invalid_stage_and_missing_tab() {
        assert_eq!(
            parse_unmerged_stage_record(b"100644 abc 3\tdir/both modified"),
            Some(UnmergedStageRecord {
                path: "dir/both modified".into(),
                mode: "100644".into(),
                stage: 3
            })
        );
        assert_eq!(parse_unmerged_stage_record(b"100644 abc 0\tmerged"), None);
        assert_eq!(parse_unmerged_stage_record(b"no tab"), None);
    }
    #[test]
    fn git_004_labels_and_sort() {
        assert_eq!(status_label(FileStatus::Copied), 'C');
        assert_eq!(
            [
                FileStatus::Modified,
                FileStatus::Added,
                FileStatus::Deleted,
                FileStatus::Renamed,
                FileStatus::Untracked,
                FileStatus::Copied
            ]
            .map(status_label),
            ['M', 'A', 'D', 'R', 'U', 'C']
        );
        let mut e = vec![
            GitStatusEntry {
                path: "f9".into(),
                status: FileStatus::Modified,
                area: StatusArea::Unstaged,
                old_path: None,
                conflict_kind: None,
                conflict_resolution: None,
            },
            GitStatusEntry {
                path: "f10".into(),
                status: FileStatus::Modified,
                area: StatusArea::Unstaged,
                old_path: None,
                conflict_kind: None,
                conflict_resolution: None,
            },
            GitStatusEntry {
                path: "z".into(),
                status: FileStatus::Modified,
                area: StatusArea::Unstaged,
                old_path: None,
                conflict_kind: Some(ConflictKind::BothModified),
                conflict_resolution: Some(ConflictResolution::Unresolved),
            },
            GitStatusEntry {
                path: "y".into(),
                status: FileStatus::Modified,
                area: StatusArea::Unstaged,
                old_path: None,
                conflict_kind: Some(ConflictKind::BothModified),
                conflict_resolution: Some(ConflictResolution::ResolvedLocally),
            },
        ];
        sort_status_entries(&mut e);
        assert_eq!(e[0].path, "z");
        assert_eq!(e[1].path, "y");
        assert_eq!(e[2].path, "f9");
        assert_eq!(e[3].path, "f10");
    }
    #[test]
    fn git_002_keeps_staged_rows_past_cap() {
        let mut p = StatusParser::new(1);
        p.push(b"? a\n? b\n1 M. N... 100644 100644 100644 aa bb staged\n");
        assert!(p.did_hit_limit());
        assert!(p.entries.iter().any(|e| e.path == "staged"));
    }
    #[test]
    fn git_002_reads_1002_files_and_reports_limit() {
        let repo = crate::test_repo::TestRepo::empty();
        for i in 0..1002 {
            std::fs::write(repo.path.join(format!("file-{i:04}.txt")), "x\n").expect("write");
        }
        let status = read_status(&repo.runner(), 1000).expect("status");
        assert!(status.did_hit_limit);
        assert_eq!(status.status_length, 1002);
        assert_eq!(status.entries.len(), 1000);
    }
    #[test]
    fn git_002_keeps_all_staged_rows_and_conflicts_beyond_limit() {
        let repo = crate::test_repo::TestRepo::with_commit();
        for i in 0..1001 {
            std::fs::write(repo.path.join(format!("u-{i:04}")), "x\n").expect("write");
        }
        repo.git(&["add", "u-0000"]);
        // Install a valid unmerged index row using three blob objects and stage records.
        let git = repo.runner();
        let mut hashes = Vec::new();
        for contents in [b"one\n".as_slice(), b"two\n", b"three\n"] {
            hashes.push(
                String::from_utf8_lossy(
                    &git.run_with_stdin(["hash-object", "-w", "--stdin"], contents)
                        .expect("hash"),
                )
                .trim()
                .to_owned(),
            );
        }
        let mut info = String::new();
        for (i, h) in hashes.iter().enumerate() {
            info.push_str(&format!("100644 {h} {}\tconflict\n", i + 1));
        }
        git.run_with_stdin(["update-index", "--index-info"], info.as_bytes())
            .expect("unmerged index");
        let status = read_status(&git, 1).expect("status");
        assert!(
            status
                .entries
                .iter()
                .any(|e| e.path == "u-0000" && e.area == StatusArea::Staged)
        );
        assert!(
            status
                .records
                .iter()
                .any(|r| matches!(r, StatusRecord::Unmerged(_)))
        );
    }
}
