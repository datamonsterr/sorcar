//! Pure selection logic for `cargo xtask clean-builds`: which build directories to remove.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// What a candidate directory is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `<worktree>/target`. `gone` means the worktree itself no longer exists as a checkout.
    Worktree {
        /// The directory only holds leftover build output.
        gone: bool,
    },
    /// One target dir inside a shared cache directory (a `CACHEDIR.TAG` root).
    Shared,
}

/// A build directory that may be removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    /// The directory to remove.
    pub path: PathBuf,
    /// The worktree it belongs to (for shared entries: the entry itself).
    pub owner: PathBuf,
    /// What it is.
    pub kind: Kind,
    /// Allocated size in bytes.
    pub bytes: u64,
    /// Newest modification time of anything inside it.
    pub modified: SystemTime,
}

/// Thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Policy {
    /// A directory untouched for at least this long is idle.
    pub min_idle: Duration,
    /// Shared caches are pruned (oldest idle entry first) until they total at most this.
    pub shared_cap: u64,
}

/// Why a directory is removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Remove {
    /// Its worktree is gone.
    WorktreeGone,
    /// Not modified for `min_idle`.
    Idle,
    /// Shared caches are over the cap and this is the oldest idle entry.
    OverCap,
}

/// Why a directory is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    /// A process, cargo lock, Orca worker or SO run uses it. Never removed.
    InUse,
    /// Modified within `min_idle`.
    Recent,
    /// Shared caches are within the cap.
    UnderCap,
}

/// The verdict for one candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// Delete it.
    Remove(Remove),
    /// Leave it.
    Keep(Keep),
}

/// Decides every candidate. `in_use` is consulted first and always wins.
pub(crate) fn select(
    candidates: &[Candidate],
    in_use: &dyn Fn(&Candidate) -> bool,
    now: SystemTime,
    policy: Policy,
) -> Vec<Action> {
    let idle = |c: &Candidate| {
        now.duration_since(c.modified)
            .is_ok_and(|age| age >= policy.min_idle)
    };
    let mut actions: Vec<Action> = candidates
        .iter()
        .map(|c| {
            if in_use(c) {
                return Action::Keep(Keep::InUse);
            }
            match c.kind {
                Kind::Worktree { gone: true } => Action::Remove(Remove::WorktreeGone),
                Kind::Worktree { gone: false } if idle(c) => Action::Remove(Remove::Idle),
                Kind::Worktree { gone: false } => Action::Keep(Keep::Recent),
                Kind::Shared if idle(c) => Action::Keep(Keep::UnderCap),
                Kind::Shared => Action::Keep(Keep::Recent),
            }
        })
        .collect();

    let mut shared_total: u64 = candidates
        .iter()
        .filter(|c| c.kind == Kind::Shared)
        .map(|c| c.bytes)
        .sum();
    let mut prunable: Vec<usize> = (0..candidates.len())
        .filter(|&i| actions[i] == Action::Keep(Keep::UnderCap))
        .collect();
    prunable.sort_by_key(|&i| candidates[i].modified);
    for i in prunable {
        if shared_total <= policy.shared_cap {
            break;
        }
        actions[i] = Action::Remove(Remove::OverCap);
        shared_total = shared_total.saturating_sub(candidates[i].bytes);
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000)
    }

    fn cand(name: &str, kind: Kind, bytes: u64, age_hours: u64) -> Candidate {
        Candidate {
            path: PathBuf::from(name).join("target"),
            owner: PathBuf::from(name),
            kind,
            bytes,
            modified: now() - HOUR * u32::try_from(age_hours).unwrap(),
        }
    }

    fn policy(cap: u64) -> Policy {
        Policy {
            min_idle: HOUR * 6,
            shared_cap: cap,
        }
    }

    const WT: Kind = Kind::Worktree { gone: false };
    const GONE: Kind = Kind::Worktree { gone: true };

    #[test]
    fn idle_worktree_target_is_removed_and_recent_one_kept() {
        let c = [cand("old", WT, 10, 7), cand("new", WT, 10, 5)];
        let got = select(&c, &|_| false, now(), policy(0));
        assert_eq!(
            got,
            [Action::Remove(Remove::Idle), Action::Keep(Keep::Recent)]
        );
    }

    #[test]
    fn gone_worktree_is_removed_even_when_recent() {
        let c = [cand("gone", GONE, 10, 0)];
        let got = select(&c, &|_| false, now(), policy(0));
        assert_eq!(got, [Action::Remove(Remove::WorktreeGone)]);
    }

    #[test]
    fn in_use_is_never_removed() {
        let c = [
            cand("a", WT, 10, 100),
            cand("b", GONE, 10, 100),
            cand("c", Kind::Shared, 100, 100),
        ];
        let got = select(&c, &|_| true, now(), policy(0));
        assert!(got.iter().all(|a| *a == Action::Keep(Keep::InUse)));
    }

    #[test]
    fn shared_cache_is_pruned_oldest_first_down_to_the_cap() {
        let c = [
            cand("s1", Kind::Shared, 30, 10),
            cand("s2", Kind::Shared, 30, 50),
            cand("s3", Kind::Shared, 30, 20),
        ];
        // 90 bytes, cap 40: drop s2 (oldest) then s3, keep s1.
        let got = select(&c, &|_| false, now(), policy(40));
        assert_eq!(
            got,
            [
                Action::Keep(Keep::UnderCap),
                Action::Remove(Remove::OverCap),
                Action::Remove(Remove::OverCap),
            ]
        );
    }

    #[test]
    fn shared_cache_under_cap_is_kept() {
        let c = [cand("s1", Kind::Shared, 30, 100)];
        let got = select(&c, &|_| false, now(), policy(40));
        assert_eq!(got, [Action::Keep(Keep::UnderCap)]);
    }

    #[test]
    fn recent_or_busy_shared_entries_count_toward_the_cap_but_stay() {
        let c = [
            cand("busy", Kind::Shared, 50, 100),
            cand("fresh", Kind::Shared, 50, 1),
            cand("old", Kind::Shared, 10, 100),
        ];
        let got = select(&c, &|c| c.owner.ends_with("busy"), now(), policy(40));
        assert_eq!(
            got,
            [
                Action::Keep(Keep::InUse),
                Action::Keep(Keep::Recent),
                Action::Remove(Remove::OverCap),
            ]
        );
    }

    #[test]
    fn future_mtime_counts_as_recent() {
        let mut c = cand("skew", WT, 10, 0);
        c.modified = now() + HOUR;
        let got = select(&[c], &|_| false, now(), policy(0));
        assert_eq!(got, [Action::Keep(Keep::Recent)]);
    }
}
