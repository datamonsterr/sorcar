//! Index-stage conflict parsing helpers.

/// Conflict kind corresponding to a set of index stages.
pub fn conflict_kind_from_stages(stages: &[u8]) -> Option<super::ConflictKind> {
    match conflict_xy_from_stages(stages) {
        "DD" => Some(super::ConflictKind::BothDeleted),
        "AU" => Some(super::ConflictKind::AddedByUs),
        "UD" => Some(super::ConflictKind::DeletedByThem),
        "UA" => Some(super::ConflictKind::AddedByThem),
        "DU" => Some(super::ConflictKind::DeletedByUs),
        "AA" => Some(super::ConflictKind::BothAdded),
        "UU" => Some(super::ConflictKind::BothModified),
        _ => None,
    }
}
/// Porcelain XY conflict code corresponding to a set of index stages.
pub fn conflict_xy_from_stages(stages: &[u8]) -> &'static str {
    let mut mask = 0u8;
    for s in stages {
        if (1..=3).contains(s) {
            mask |= 1 << (s - 1)
        }
    }
    match mask {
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
/// Parsed `git ls-files -u -z` index-stage record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmergedStageRecord {
    /// Worktree-relative file path.
    pub path: String,
    /// Git file mode.
    pub mode: String,
    /// Index stage in the range 1 through 3.
    pub stage: u8,
}
/// Parse one mode/object/stage-tab-path record, rejecting stage zero or a missing tab.
pub fn parse_unmerged_stage_record(record: &[u8]) -> Option<UnmergedStageRecord> {
    let tab = record.iter().position(|b| *b == b'\t')?;
    let header = std::str::from_utf8(&record[..tab]).ok()?;
    let mut fields = header.split(' ');
    let mode = fields.next()?;
    let _oid = fields.next()?;
    let stage = fields.next()?.parse::<u8>().ok()?;
    if mode.is_empty() || !(1..=3).contains(&stage) {
        return None;
    }
    Some(UnmergedStageRecord {
        path: String::from_utf8_lossy(&record[tab + 1..]).into_owned(),
        mode: mode.to_owned(),
        stage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn git_003_all_stage_masks() {
        let sets = [
            vec![1],
            vec![2],
            vec![1, 2],
            vec![3],
            vec![1, 3],
            vec![2, 3],
            vec![1, 2, 3],
        ];
        assert_eq!(
            sets.iter()
                .map(|s| conflict_xy_from_stages(s))
                .collect::<Vec<_>>(),
            ["DD", "AU", "UD", "UA", "DU", "AA", "UU"]
        );
    }
    #[test]
    fn git_003_rejects_stage_zero_and_missing_tab() {
        assert_eq!(parse_unmerged_stage_record(b"100644 abc 0\tmerged"), None);
        assert_eq!(parse_unmerged_stage_record(b"no tab"), None);
    }
}
