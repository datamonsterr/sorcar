//! Finding cleanup candidates: worktree `target/` dirs (from `git worktree list`), leftovers of
//! removed worktrees, and target dirs inside shared cache directories.

use std::collections::BTreeSet;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::ENV_SHARED_DIRS;
use super::select::{Candidate, Kind};

/// The tag cargo writes at the root of every target directory.
const CACHEDIR_TAG: &str = "CACHEDIR.TAG";

/// The per-user cache home: `$XDG_CACHE_HOME`, `~/.cache`, or `%LOCALAPPDATA%`.
pub(super) fn cache_home(env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    env("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| env("HOME").map(|h| Path::new(&h).join(".cache")))
        .or_else(|| env("LOCALAPPDATA").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir)
}

/// Shared target caches: every dir in `SORCAR_SHARED_TARGET_DIRS`, plus
/// `<cache home>/cargo-target/wt` (where per-worktree setup hooks put isolated targets).
pub(super) fn default_shared_dirs(env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = env(ENV_SHARED_DIRS)
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    dirs.push(cache_home(env).join("cargo-target").join("wt"));
    dirs.retain(|d| !d.as_os_str().is_empty());
    dirs.dedup();
    dirs
}

/// Takes the machine-wide cleanup lock; `None` when another cleanup holds it.
pub(super) fn single_instance_lock() -> Result<Option<File>, String> {
    let dir = cache_home(&|k| std::env::var(k).ok());
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let path = dir.join("sorcar-clean-builds.lock");
    let file = File::create(&path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(format!("cannot lock {}: {e}", path.display())),
    }
}

/// Worktree paths from `git worktree list --porcelain` output.
pub(super) fn parse_worktrees(porcelain: &str) -> Vec<PathBuf> {
    porcelain
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(PathBuf::from)
        .collect()
}

/// Every candidate for `repo`'s worktrees and the shared cache dirs, measured.
pub(super) fn candidates(repo: &Path, shared_dirs: &[PathBuf]) -> Result<Vec<Candidate>, String> {
    let out = crate::util::command("git")
        .args(["worktree", "list", "--porcelain"])
        .current_dir(repo)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "`git worktree list` failed in {}: {}",
            repo.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let worktrees = parse_worktrees(&String::from_utf8_lossy(&out.stdout));
    Ok(collect(&worktrees, shared_dirs))
}

/// Builds candidates from known worktrees and shared dirs (no git involved; tested directly).
pub(super) fn collect(worktrees: &[PathBuf], shared_dirs: &[PathBuf]) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |path: PathBuf, owner: PathBuf, kind: Kind, extra: Option<SystemTime>| {
        let path = path.canonicalize().unwrap_or(path);
        if !seen.insert(path.clone()) {
            return;
        }
        let (bytes, newest) = measure(&path);
        let modified = extra.map_or(newest, |t| t.max(newest));
        out.push(Candidate {
            path,
            owner: owner.canonicalize().unwrap_or(owner),
            kind,
            bytes,
            modified,
        });
    };
    let known: BTreeSet<&PathBuf> = worktrees.iter().collect();
    for wt in worktrees {
        let target = wt.join("target");
        if target.is_dir() {
            push(
                target,
                wt.clone(),
                Kind::Worktree { gone: false },
                git_activity(wt),
            );
        }
    }
    let parents: BTreeSet<&Path> = worktrees.iter().filter_map(|w| w.parent()).collect();
    for parent in parents {
        for child in subdirs(parent) {
            if !known.contains(&child) && is_leftover(&child) {
                push(
                    child.join("target"),
                    child,
                    Kind::Worktree { gone: true },
                    None,
                );
            }
        }
    }
    for dir in shared_dirs {
        for entry in tagged_dirs(dir) {
            push(entry.clone(), entry, Kind::Shared, None);
        }
    }
    out
}

/// A removed worktree's leftover: a directory holding nothing but a cargo `target/`.
fn is_leftover(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let names: Vec<_> = entries.flatten().map(|e| e.file_name()).collect();
    names.len() == 1 && names[0] == "target" && dir.join("target").join(CACHEDIR_TAG).is_file()
}

/// Target dirs (holding `CACHEDIR.TAG`) at `dir` itself or up to two levels below it.
pub(super) fn tagged_dirs(dir: &Path) -> Vec<PathBuf> {
    if dir.join(CACHEDIR_TAG).is_file() {
        return vec![dir.to_path_buf()];
    }
    let mut found = Vec::new();
    for child in subdirs(dir) {
        if child.join(CACHEDIR_TAG).is_file() {
            found.push(child);
        } else {
            found.extend(
                subdirs(&child)
                    .into_iter()
                    .filter(|g| g.join(CACHEDIR_TAG).is_file()),
            );
        }
    }
    found.sort();
    found
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    dirs.sort();
    dirs
}

/// Newest of the worktree's git index and HEAD: commits, checkouts and `git status` touch them.
fn git_activity(worktree: &Path) -> Option<SystemTime> {
    let dot_git = worktree.join(".git");
    let git_dir = match std::fs::read_to_string(&dot_git) {
        Ok(text) => {
            let rel = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
            worktree.join(rel)
        }
        Err(_) => dot_git,
    };
    ["index", "HEAD"]
        .iter()
        .filter_map(|f| std::fs::metadata(git_dir.join(f)).ok()?.modified().ok())
        .max()
}

/// Allocated bytes and newest mtime of everything under `path` (symlinks are not followed).
pub(super) fn measure(path: &Path) -> (u64, SystemTime) {
    let mut bytes = 0u64;
    let mut newest = SystemTime::UNIX_EPOCH;
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        bytes = bytes.saturating_add(allocated(&meta));
        if let Ok(m) = meta.modified() {
            newest = newest.max(m);
        }
        if meta.is_dir()
            && let Ok(entries) = std::fs::read_dir(&p)
        {
            stack.extend(entries.flatten().map(|e| e.path()));
        }
    }
    (bytes, newest)
}

#[cfg(unix)]
fn allocated(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
fn allocated(meta: &std::fs::Metadata) -> u64 {
    meta.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target_in(dir: &Path, payload: usize) -> PathBuf {
        let t = dir.join("target");
        std::fs::create_dir_all(t.join("debug")).unwrap();
        std::fs::write(
            t.join(CACHEDIR_TAG),
            "Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .unwrap();
        std::fs::write(t.join("debug").join("blob"), vec![0u8; payload]).unwrap();
        t
    }

    #[test]
    fn porcelain_lists_worktree_paths() {
        let text = "worktree /r/main\nHEAD abc\nbranch refs/heads/main\n\n\
                    worktree /r/wt-1\nHEAD def\ndetached\nprunable gitdir file points to non-existent location\n";
        assert_eq!(
            parse_worktrees(text),
            [PathBuf::from("/r/main"), PathBuf::from("/r/wt-1")]
        );
    }

    #[test]
    fn measure_counts_bytes_and_newest_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let t = target_in(dir.path(), 100_000);
        let (bytes, newest) = measure(&t);
        assert!(bytes >= 100_000, "{bytes}");
        assert!(newest > SystemTime::UNIX_EPOCH);
    }

    #[test]
    fn worktree_targets_leftovers_and_shared_entries_are_found() {
        let root = tempfile::tempdir().unwrap();
        let live = root.path().join("live");
        std::fs::create_dir_all(live.join("src")).unwrap();
        target_in(&live, 10);
        // Removed worktree: only target/ is left.
        let gone = root.path().join("gone");
        target_in(&gone, 10);
        // A sibling that has a target but also other files is not ours to judge.
        let other = root.path().join("other");
        std::fs::create_dir_all(other.join("src")).unwrap();
        target_in(&other, 10);
        // Shared cache: one tagged entry per worktree name, nested one level.
        let shared = root.path().join("cache");
        let entry = shared.join("wt").join("feature-a");
        std::fs::create_dir_all(&entry).unwrap();
        std::fs::write(entry.join(CACHEDIR_TAG), "x").unwrap();

        let got = collect(std::slice::from_ref(&live), std::slice::from_ref(&shared));
        let summary: Vec<(String, Kind)> = got
            .iter()
            .map(|c| {
                let name = c.owner.file_name().unwrap().to_string_lossy().into_owned();
                (name, c.kind)
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("live".to_string(), Kind::Worktree { gone: false }),
                ("gone".to_string(), Kind::Worktree { gone: true }),
                ("feature-a".to_string(), Kind::Shared),
            ]
        );
    }

    #[test]
    fn tagged_root_is_a_single_entry() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CACHEDIR_TAG), "x").unwrap();
        std::fs::create_dir_all(dir.path().join("debug")).unwrap();
        assert_eq!(tagged_dirs(dir.path()), [dir.path().to_path_buf()]);
    }

    #[test]
    fn shared_dirs_come_from_env_plus_the_worktree_cache() {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let list = format!("/a{sep}/b");
        let env = move |k: &str| match k {
            ENV_SHARED_DIRS => Some(list.clone()),
            "XDG_CACHE_HOME" => Some("/c".to_string()),
            _ => None,
        };
        assert_eq!(
            default_shared_dirs(&env),
            [
                PathBuf::from("/a"),
                PathBuf::from("/b"),
                Path::new("/c").join("cargo-target").join("wt"),
            ]
        );
    }
}
