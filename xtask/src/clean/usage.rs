//! In-use detection for `cargo xtask clean-builds`: processes, cargo locks, Orca workers, SO runs.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

/// Lock files cargo holds while it builds in a target (or build) directory.
pub(crate) const CARGO_LOCKS: [&str; 3] =
    [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"];

/// Paths that running processes use: their cwd, open files and mapped files.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProcessPaths {
    /// `None` when processes cannot be inspected: then everything counts as in use.
    paths: Option<Vec<PathBuf>>,
}

impl ProcessPaths {
    /// A fixed set of paths (tests).
    #[cfg(test)]
    pub(crate) fn from_paths(paths: Vec<PathBuf>) -> Self {
        Self { paths: Some(paths) }
    }

    /// Unknown process state: every directory counts as in use.
    pub(crate) fn unknown() -> Self {
        Self { paths: None }
    }

    /// Scans the running processes. Only Linux (`/proc`) is supported; elsewhere the state is unknown.
    pub(crate) fn scan() -> Self {
        if cfg!(target_os = "linux") {
            Self::from_proc(Path::new("/proc"))
        } else {
            Self::unknown()
        }
    }

    /// Reads `<proc>/<pid>/{cwd,fd/*,maps}`. Processes that vanish or deny access are skipped.
    pub(crate) fn from_proc(proc_root: &Path) -> Self {
        let Ok(entries) = std::fs::read_dir(proc_root) else {
            return Self::unknown();
        };
        let mut paths = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let pid = entry.path();
            if let Ok(cwd) = std::fs::read_link(pid.join("cwd")) {
                paths.push(cwd);
            }
            if let Ok(fds) = std::fs::read_dir(pid.join("fd")) {
                for fd in fds.flatten() {
                    if let Ok(target) = std::fs::read_link(fd.path()) {
                        paths.push(strip_deleted(target));
                    }
                }
            }
            if let Ok(maps) = std::fs::read_to_string(pid.join("maps")) {
                paths.extend(parse_maps(&maps));
            }
        }
        paths.sort();
        paths.dedup();
        Self { paths: Some(paths) }
    }

    /// True when any process uses `dir` or anything below it.
    pub(crate) fn uses(&self, dir: &Path) -> bool {
        match &self.paths {
            None => true,
            Some(paths) => paths.iter().any(|p| p.starts_with(dir)),
        }
    }
}

fn strip_deleted(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(s) => PathBuf::from(s),
        None => path,
    }
}

/// The file paths in a `/proc/<pid>/maps` listing (the sixth column, when absolute).
pub(crate) fn parse_maps(maps: &str) -> Vec<PathBuf> {
    maps.lines()
        .filter_map(|line| {
            let path = line.splitn(6, ' ').nth(5)?.trim_start();
            path.starts_with('/')
                .then(|| strip_deleted(PathBuf::from(path)))
        })
        .collect()
}

/// True when a cargo process holds a build lock in `target` (its root, profile or triple dirs).
pub(crate) fn cargo_lock_busy(target: &Path) -> bool {
    let children = subdirs(target);
    let grandchildren: Vec<PathBuf> = children.iter().flat_map(|d| subdirs(d)).collect();
    std::iter::once(target.to_path_buf())
        .chain(children)
        .chain(grandchildren)
        .flat_map(|d| CARGO_LOCKS.map(|l| d.join(l)))
        .any(|lock| lock_held(&lock))
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default()
}

fn lock_held(lock: &Path) -> bool {
    let Ok(file) = File::open(lock) else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => false,
        Err(TryLockError::WouldBlock) => true,
        Err(TryLockError::Error(_)) => false,
    }
}

/// Worktree paths of live Orca workers, from `orca orchestration worker-list --environment local`.
pub(crate) fn parse_orca_live(listing: &str) -> Vec<PathBuf> {
    listing
        .lines()
        .filter(|line| line.split_whitespace().any(|f| f == "liveness=live"))
        .filter_map(|line| {
            let ws = line
                .split_whitespace()
                .find_map(|f| f.strip_prefix("workspace="))?;
            let path = ws.rsplit("::").next()?;
            Some(PathBuf::from(path))
        })
        .collect()
}

/// SO run states that no longer build anything.
const SO_SETTLED: [&str; 12] = [
    "pending_review",
    "completed",
    "done",
    "succeeded",
    "failed",
    "cancelled",
    "canceled",
    "accepted",
    "rejected",
    "merged",
    "exited",
    "abandoned",
];

/// Worktree-name suffixes (`-<last 8 hex of the run id>`) of active SO runs, from `so runs list`.
pub(crate) fn parse_so_active(listing: &str) -> Vec<String> {
    listing
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let id = fields.next()?;
            let state = fields.next()?;
            let hex: String = id.chars().filter(char::is_ascii_hexdigit).collect();
            if id == "RUN" || hex.len() < 8 || SO_SETTLED.contains(&state) {
                return None;
            }
            Some(format!("-{}", &hex[hex.len() - 8..]))
        })
        .collect()
}

/// External agents that keep a worktree busy even when no process has it open right now.
#[derive(Debug, Clone, Default)]
pub(crate) struct Agents {
    /// Worktrees of live Orca workers.
    pub orca_live: Vec<PathBuf>,
    /// `-<suffix>` of active SO run worktrees.
    pub so_active: Vec<String>,
}

impl Agents {
    /// Asks the `orca` and `so` CLIs when they are installed; a missing CLI contributes nothing.
    pub(crate) fn query() -> Self {
        let run = |cmd: &str, args: &[&str]| {
            crate::util::command(cmd)
                .args(args)
                .stderr(std::process::Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default()
        };
        Self {
            orca_live: parse_orca_live(&run(
                "orca",
                &["orchestration", "worker-list", "--environment", "local"],
            )),
            so_active: parse_so_active(&run("so", &["runs", "list"])),
        }
    }

    /// True when `worktree` is a live worker's worktree, one of its `<name>-worktrees/*` runs,
    /// or the worktree of an active SO run.
    pub(crate) fn busy(&self, worktree: &Path) -> bool {
        let name = worktree
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parent = worktree.parent();
        let live = self.orca_live.iter().any(|live| {
            worktree == live
                || live.file_name().is_some_and(|n| {
                    let family = format!("{}-worktrees", n.to_string_lossy());
                    parent.is_some_and(|p| p == live.with_file_name(&family))
                })
        });
        live || self.so_active.iter().any(|s| name.ends_with(s.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_paths_match_dirs_by_prefix() {
        let p = ProcessPaths::from_paths(vec![PathBuf::from("/w/a/target/debug/deps/x.so")]);
        assert!(p.uses(Path::new("/w/a")));
        assert!(p.uses(Path::new("/w/a/target")));
        assert!(!p.uses(Path::new("/w/ab")));
        assert!(!p.uses(Path::new("/w/b")));
    }

    #[test]
    fn unknown_process_state_means_everything_is_in_use() {
        assert!(ProcessPaths::unknown().uses(Path::new("/anything")));
    }

    #[test]
    fn maps_lines_yield_absolute_paths() {
        let maps = "55d0-55d1 r--p 00000000 08:30 123   /w/a/target/debug/xtask\n\
                    7f00-7f01 rw-p 00000000 00:00 0 \n\
                    7f02-7f03 r--p 00000000 00:00 0   [vdso]\n\
                    7f04-7f05 r--p 00000000 08:30 9   /w/b/lib.so (deleted)\n";
        assert_eq!(
            parse_maps(maps),
            [
                PathBuf::from("/w/a/target/debug/xtask"),
                PathBuf::from("/w/b/lib.so")
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn proc_scan_sees_a_file_this_process_holds_open() {
        let dir = tempfile::tempdir().unwrap();
        let dir_path = dir.path().canonicalize().unwrap();
        let other = tempfile::tempdir().unwrap();
        let _held = File::create(dir_path.join("held")).unwrap();
        let scan = ProcessPaths::scan();
        assert!(scan.uses(&dir_path));
        assert!(!scan.uses(&other.path().canonicalize().unwrap()));
    }

    #[test]
    fn held_cargo_lock_marks_target_busy() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("debug");
        std::fs::create_dir_all(&profile).unwrap();
        let lock = File::create(profile.join(".cargo-lock")).unwrap();
        assert!(!cargo_lock_busy(dir.path()));
        lock.lock().unwrap();
        assert!(cargo_lock_busy(dir.path()));
        lock.unlock().unwrap();
        assert!(!cargo_lock_busy(dir.path()));
    }

    #[test]
    fn orca_listing_yields_live_worktrees_only() {
        let listing = "scope.source=all\n\
            dispatchId=a state=ready liveness=live agent=x workspace=uuid::/w/sorcar/chat host=local\n\
            dispatchId=b state=succeeded liveness=exited workspace=uuid::/w/sorcar/old host=local\n\
            dispatchId=c state=failed liveness=unverifiable workspace=uuid::/w/sorcar/odd host=local\n";
        assert_eq!(parse_orca_live(listing), [PathBuf::from("/w/sorcar/chat")]);
    }

    #[test]
    fn so_listing_yields_active_run_suffixes() {
        let listing = "RUN  STATE  HARNESS  ACCOUNT  DEPTH  NAME  CREATED\n\
            01a266a9-40fe-75ab-acf5-c89dae491b64  pending_review  codex  c  1  2026-12-11 19:51:38\n\
            01a268ed-efa3-7318-bba0-a57e4097190a  running  claude  c  1  tests  2026-12-12 06:25:53\n";
        assert_eq!(parse_so_active(listing), ["-4097190a"]);
    }

    #[test]
    fn live_worker_covers_its_worktree_and_its_run_family() {
        let agents = Agents {
            orca_live: vec![PathBuf::from("/w/sorcar/chat")],
            so_active: vec!["-4097190a".into()],
        };
        assert!(agents.busy(Path::new("/w/sorcar/chat")));
        assert!(agents.busy(Path::new("/w/sorcar/chat-worktrees/run-1234abcd")));
        assert!(agents.busy(Path::new("/w/sorcar/ui-worktrees/x-4097190a")));
        assert!(!agents.busy(Path::new("/w/sorcar/chatter")));
        assert!(!agents.busy(Path::new("/w/sorcar/ui-worktrees/y-00000000")));
    }
}
