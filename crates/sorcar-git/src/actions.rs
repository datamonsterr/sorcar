//! Primary source-control action selection (GIT-009).
use serde::Serialize;

/// Available primary action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimaryAction {
    /// Stage working-tree changes.
    Stage,
    /// Commit staged changes.
    Commit,
    /// Push local commits.
    Push,
    /// Pull upstream commits.
    Pull,
    /// Sync diverged history.
    Sync,
}
/// Inputs needed for the core action decision.
#[derive(Debug, Clone, Copy)]
pub struct PrimaryActionInput {
    /// Number of staged entries.
    pub staged: usize,
    /// Whether working-tree changes exist.
    pub has_unstaged: bool,
    /// Commits ahead of upstream.
    pub ahead: usize,
    /// Commits behind upstream.
    pub behind: usize,
    /// Whether an upstream is available.
    pub has_upstream: bool,
}
/// Select the action matching Orca's core source-control priority.
pub fn primary_action(i: PrimaryActionInput) -> PrimaryAction {
    if i.staged > 0 {
        return PrimaryAction::Commit;
    }
    if i.has_unstaged {
        return PrimaryAction::Stage;
    }
    if !i.has_upstream {
        return PrimaryAction::Commit;
    }
    match (i.ahead, i.behind) {
        (a, b) if a > 0 && b > 0 => PrimaryAction::Sync,
        (0, b) if b > 0 => PrimaryAction::Pull,
        (a, 0) if a > 0 => PrimaryAction::Push,
        _ => PrimaryAction::Commit,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn git_009_decides_stage_commit_push_and_pull() {
        let base = PrimaryActionInput {
            staged: 0,
            has_unstaged: true,
            ahead: 0,
            behind: 0,
            has_upstream: true,
        };
        assert_eq!(primary_action(base), PrimaryAction::Stage);
        assert_eq!(
            primary_action(PrimaryActionInput { staged: 1, ..base }),
            PrimaryAction::Commit
        );
        assert_eq!(
            primary_action(PrimaryActionInput {
                has_unstaged: false,
                staged: 1,
                ..base
            }),
            PrimaryAction::Commit
        );
        assert_eq!(
            primary_action(PrimaryActionInput {
                has_unstaged: false,
                ahead: 2,
                ..base
            }),
            PrimaryAction::Push
        );
        assert_eq!(
            primary_action(PrimaryActionInput {
                has_unstaged: false,
                behind: 3,
                ..base
            }),
            PrimaryAction::Pull
        );
    }
    #[test]
    fn git_009_selects_sync_for_ahead_and_behind() {
        assert_eq!(
            primary_action(PrimaryActionInput {
                staged: 0,
                has_unstaged: false,
                ahead: 2,
                behind: 1,
                has_upstream: true
            }),
            PrimaryAction::Sync
        );
    }
}
