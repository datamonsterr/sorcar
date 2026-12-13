//! Incremental newline-delimited porcelain parsing.

use super::paths::decode_git_c_quoted_path;
use super::{
    BranchMetadata, ConflictKind, ConflictResolution, FileStatus, GitStatusEntry, StatusArea,
};

/// A changed row or a conflict record deferred for index-stage resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusRecord {
    /// A parsed status entry.
    Entry(GitStatusEntry),
    /// Raw porcelain unmerged row.
    Unmerged(String),
}

/// Incremental parser for `git status --porcelain=v2 --branch` output.
#[derive(Debug, Default)]
pub struct StatusParser {
    carry: Vec<u8>,
    /// Visible parsed rows.
    pub entries: Vec<GitStatusEntry>,
    /// Changed records in Git output order.
    pub records: Vec<StatusRecord>,
    /// Parsed branch metadata.
    pub branch: BranchMetadata,
    /// Changed rows observed.
    pub status_length: usize,
    limit: usize,
}

impl StatusParser {
    /// Construct a parser; zero disables the entry limit.
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    /// Push a stream chunk, returning true after the parser observes more than `limit` rows.
    pub fn push(&mut self, chunk: &[u8]) -> bool {
        self.update(chunk, self.limit)
    }

    /// Parse a stream chunk using the supplied per-read limit and return whether reading can stop.
    pub fn update(&mut self, chunk: &[u8], limit: usize) -> bool {
        self.carry.extend_from_slice(chunk);
        while let Some(nl) = self.carry.iter().position(|b| *b == b'\n') {
            let mut row = self.carry.drain(..=nl).collect::<Vec<_>>();
            row.pop();
            if row.last() == Some(&b'\r') {
                row.pop();
            }
            self.parse_line(&row);
            if limit != 0 && self.status_length > limit {
                self.carry.clear();
                return true;
            }
        }
        false
    }

    /// Parse a final line without a newline terminator.
    pub fn finish(&mut self) {
        if !self.carry.is_empty() {
            let row = std::mem::take(&mut self.carry);
            self.parse_line(&row);
        }
    }

    /// Whether the parser observed more rows than its configured limit.
    pub fn did_hit_limit(&self) -> bool {
        self.limit != 0 && self.status_length > self.limit
    }

    fn parse_line(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let line = String::from_utf8_lossy(bytes);
        if let Some(v) = line.strip_prefix("# branch.oid ") {
            self.branch.head = Some(v.to_owned());
            return;
        }
        if let Some(v) = line.strip_prefix("# branch.head ") {
            if v != "(detached)" {
                self.branch.branch = Some(format!("refs/heads/{v}"));
            }
            return;
        }
        if let Some(v) = line.strip_prefix("# branch.upstream ") {
            self.branch.upstream_name = Some(v.to_owned());
            return;
        }
        if let Some(v) = line.strip_prefix("# branch.ab +") {
            if let Some((a, b)) = v.split_once(" -") {
                self.branch.ahead = a.parse().ok();
                self.branch.behind = b.parse().ok();
            }
            return;
        }
        if let Some(path) = line.strip_prefix("? ") {
            let path = decode_git_c_quoted_path(path);
            self.push_entry(
                path,
                FileStatus::Untracked,
                StatusArea::Untracked,
                None,
                None,
                None,
            );
            return;
        }
        if line.starts_with("1 ") || line.starts_with("2 ") {
            self.parse_changed(&line);
            return;
        }
        if line.starts_with("u ") {
            self.status_length += 1;
            self.records.push(StatusRecord::Unmerged(line.into_owned()));
        }
    }

    fn parse_changed(&mut self, line: &str) {
        let (fixed, orig) = line
            .split_once('\t')
            .map_or((line, None), |(a, b)| (a, Some(b)));
        let mut fields = fixed.splitn(10, ' ');
        let kind = fields.next().unwrap_or("");
        let xy = fields.next().unwrap_or("..");
        let _sub = fields.next();
        let _mh = fields.next();
        let _mi = fields.next();
        let _mw = fields.next();
        let _hh = fields.next();
        let index_oid = fields.next().map(str::to_owned);
        let score_or_path = fields.next().unwrap_or("");
        let path = if kind == "2" {
            let path_tail = fields.next().unwrap_or("");
            decode_git_c_quoted_path(path_tail)
        } else {
            let mut rest = String::new();
            rest.push_str(score_or_path);
            for f in fields {
                rest.push(' ');
                rest.push_str(f);
            }
            decode_git_c_quoted_path(&rest)
        };
        let old = orig.map(decode_git_c_quoted_path);
        for (i, area) in [(0, StatusArea::Staged), (1, StatusArea::Unstaged)] {
            let c = xy.as_bytes().get(i).copied().unwrap_or(b'.');
            if c != b'.' {
                let status = match c {
                    b'A' => FileStatus::Added,
                    b'D' => FileStatus::Deleted,
                    b'R' => FileStatus::Renamed,
                    b'C' => FileStatus::Copied,
                    _ => FileStatus::Modified,
                };
                self.push_entry(
                    path.clone(),
                    status,
                    area,
                    old.clone(),
                    index_oid.clone(),
                    None,
                );
            }
        }
    }

    fn push_entry(
        &mut self,
        path: String,
        status: FileStatus,
        area: StatusArea,
        old: Option<String>,
        index_oid: Option<String>,
        conflict: Option<ConflictKind>,
    ) {
        self.status_length += 1;
        if self.limit == 0
            || self.status_length <= self.limit
            || area == StatusArea::Staged
            || conflict.is_some()
        {
            let entry = GitStatusEntry {
                path,
                status,
                area,
                old_path: old,
                index_oid,
                conflict_kind: conflict,
                conflict_resolution: conflict.map(|_| ConflictResolution::Unresolved),
            };
            self.entries.push(entry.clone());
            self.records.push(StatusRecord::Entry(entry));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn git_001_incremental_newline_split() {
        let mut p = StatusParser::new(0);
        assert!(!p.push(b"? partial"));
        assert!(!p.push(b"-name.txt\n"));
        p.finish();
        assert_eq!(p.entries[0].path, "partial-name.txt");
    }
    #[test]
    fn git_001_parses_rename_and_dual_status() {
        let mut p = StatusParser::new(0);
        p.push(b"2 R. N... 100644 100644 100644 aaaa bbbb R100 new.ts\told.ts\n1 MM N... 100644 100644 100644 aaaa bbbb dir/file name.ts\n");
        assert_eq!(p.entries[0].old_path.as_deref(), Some("old.ts"));
        assert_eq!(p.entries.len(), 3);
    }
    #[test]
    fn git_001_conflict_order_is_retained() {
        let mut p = StatusParser::new(0);
        p.push(b"? before.ts\nu UU N... 100644 100644 100644 100644 aa bb cc conflict.ts\n? after.ts\n");
        assert!(matches!(&p.records[0],StatusRecord::Entry(e) if e.path=="before.ts"));
        assert!(matches!(&p.records[1],StatusRecord::Unmerged(s) if s.ends_with("conflict.ts")));
        assert!(matches!(&p.records[2],StatusRecord::Entry(e) if e.path=="after.ts"));
    }
    #[test]
    fn git_002_push_reports_limit_exceeded() {
        let mut p = StatusParser::new(1);
        assert!(p.update(b"? a\n? b\n", 1));
        assert_eq!(p.status_length, 2);
    }
}
