//! Source-control status ordering.

use super::{ConflictResolution, GitStatusEntry};

/// Sort unresolved conflicts first, locally resolved conflicts second, then other paths naturally.
pub fn sort_status_entries(entries: &mut [GitStatusEntry]) {
    entries.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| natural_cmp(&a.path, &b.path))
    });
}
fn rank(entry: &GitStatusEntry) -> u8 {
    match entry.conflict_resolution {
        Some(ConflictResolution::Unresolved) => 0,
        Some(ConflictResolution::ResolvedLocally) => 1,
        None => 2,
    }
}
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (aa, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < aa.len() && j < bb.len() {
        if aa[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < aa.len() && aa[i].is_ascii_digit() {
                i += 1
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1
            }
            let (x, y) = (
                std::str::from_utf8(&aa[si..i]).unwrap_or(""),
                std::str::from_utf8(&bb[sj..j]).unwrap_or(""),
            );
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
    match (i == aa.len(), j == bb.len()) {
        (true, true) => tie_break(a, b),
        (true, false) => std::cmp::Ordering::Less,
        _ => std::cmp::Ordering::Greater,
    }
}
/// Orca's `compareFileNames` on names the numeric, case-blind pass calls equal: the
/// collator puts lowercase before uppercase at the first case difference, then code
/// units decide (`file02` before `file2`).
fn tie_break(a: &str, b: &str) -> std::cmp::Ordering {
    for (x, y) in a.bytes().zip(b.bytes()) {
        if x != y && x.eq_ignore_ascii_case(&y) {
            return if x.is_ascii_lowercase() {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            };
        }
    }
    a.encode_utf16().cmp(b.encode_utf16())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::{ConflictKind, FileStatus, StatusArea};
    fn row(path: &str, resolution: Option<ConflictResolution>) -> GitStatusEntry {
        GitStatusEntry {
            path: path.into(),
            status: FileStatus::Modified,
            area: StatusArea::Unstaged,
            old_path: None,
            index_oid: None,
            conflict_kind: resolution.map(|_| ConflictKind::BothModified),
            conflict_resolution: resolution,
        }
    }
    #[test]
    fn git_004_sorts_conflict_groups_then_natural_paths() {
        let mut rows = vec![
            row("f10", None),
            row("f9", None),
            row("y", Some(ConflictResolution::ResolvedLocally)),
            row("z", Some(ConflictResolution::Unresolved)),
        ];
        sort_status_entries(&mut rows);
        assert_eq!(
            rows.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(),
            ["z", "y", "f9", "f10"]
        );
    }
}
