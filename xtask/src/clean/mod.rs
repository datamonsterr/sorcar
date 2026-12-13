//! `cargo xtask clean-builds`: removes build output of gone or idle worktrees and caps shared
//! target caches. Never touches a directory a process, cargo lock, Orca worker or SO run uses.
//! See docs/adr/0003-build-cache-and-cleanup.md.

mod discover;
pub(crate) mod select;
pub(crate) mod usage;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use select::{Action, Candidate, Kind, Policy};
use usage::{Agents, ProcessPaths};

/// Default idle time before a worktree's `target/` is removed.
pub(crate) const DEFAULT_IDLE_HOURS: u64 = 6;
/// Default size cap for the shared target caches.
pub(crate) const DEFAULT_CAP_GB: u64 = 40;
/// Env: idle hours override.
pub(crate) const ENV_IDLE_HOURS: &str = "SORCAR_CLEAN_IDLE_HOURS";
/// Env: shared cache cap in GB.
pub(crate) const ENV_CAP_GB: &str = "SORCAR_BUILD_CACHE_CAP_GB";
/// Env: extra shared target cache directories (OS path-list syntax).
pub(crate) const ENV_SHARED_DIRS: &str = "SORCAR_SHARED_TARGET_DIRS";

const GB: u64 = 1_000_000_000;

/// Parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    /// Report only.
    pub dry_run: bool,
    /// Idle threshold.
    pub idle_hours: u64,
    /// Shared cache cap in GB.
    pub cap_gb: u64,
    /// Repository whose worktrees are scanned.
    pub repo: PathBuf,
    /// Shared target cache directories.
    pub shared_dirs: Vec<PathBuf>,
}

/// Parses `clean-builds` arguments; env vars give the defaults, flags override them.
pub(crate) fn parse_args(
    args: &[String],
    repo: &Path,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Options, String> {
    let num = |name: &str, v: Option<String>, default: u64| -> Result<u64, String> {
        v.map_or(Ok(default), |s| {
            s.trim()
                .parse()
                .map_err(|_| format!("{name} must be a whole number, got `{s}`"))
        })
    };
    let mut opts = Options {
        dry_run: false,
        idle_hours: num(ENV_IDLE_HOURS, env(ENV_IDLE_HOURS), DEFAULT_IDLE_HOURS)?,
        cap_gb: num(ENV_CAP_GB, env(ENV_CAP_GB), DEFAULT_CAP_GB)?,
        repo: repo.to_path_buf(),
        shared_dirs: discover::default_shared_dirs(env),
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match arg.as_str() {
            "--dry-run" | "-n" => opts.dry_run = true,
            "--idle-hours" => opts.idle_hours = num("--idle-hours", Some(value(arg)?), 0)?,
            "--cap-gb" => opts.cap_gb = num("--cap-gb", Some(value(arg)?), 0)?,
            "--repo" => opts.repo = PathBuf::from(value(arg)?),
            other => {
                return Err(format!(
                    "unknown argument `{other}`\nusage: cargo xtask clean-builds \
                     [--dry-run] [--idle-hours N] [--cap-gb N] [--repo PATH]"
                ));
            }
        }
    }
    Ok(opts)
}

/// Runs the cleanup.
pub(crate) fn run(repo: &Path, args: &[String]) -> Result<(), String> {
    let opts = parse_args(args, repo, &|k| std::env::var(k).ok())?;
    let _guard = match discover::single_instance_lock()? {
        Some(guard) => guard,
        None => {
            println!("clean-builds: another cleanup is running; skipped");
            return Ok(());
        }
    };
    let candidates = discover::candidates(&opts.repo, &opts.shared_dirs)?;
    let policy = Policy {
        min_idle: Duration::from_secs(opts.idle_hours * 3600),
        shared_cap: opts.cap_gb.saturating_mul(GB),
    };
    let processes = ProcessPaths::scan();
    let agents = Agents::query();
    let busy = |c: &Candidate| in_use(c, &processes, &agents);
    let actions = select::select(&candidates, &busy, SystemTime::now(), policy);

    let mut freed = 0u64;
    for (c, action) in candidates.iter().zip(&actions) {
        let Action::Remove(why) = action else {
            println!(
                "kept    {:>8} {} ({action:?})",
                human(c.bytes),
                c.path.display()
            );
            continue;
        };
        if opts.dry_run {
            println!(
                "would remove {:>8} {} ({why:?})",
                human(c.bytes),
                c.path.display()
            );
            freed += c.bytes;
            continue;
        }
        // Re-check right before deleting: a build may have started since the scan.
        if in_use(c, &ProcessPaths::scan(), &agents) {
            println!(
                "kept    {:>8} {} (became busy)",
                human(c.bytes),
                c.path.display()
            );
            continue;
        }
        match std::fs::remove_dir_all(&c.path) {
            Ok(()) => {
                println!(
                    "removed {:>8} {} ({why:?})",
                    human(c.bytes),
                    c.path.display()
                );
                freed += c.bytes;
            }
            Err(e) => eprintln!("clean-builds: cannot remove {}: {e}", c.path.display()),
        }
    }
    let verb = if opts.dry_run { "would free" } else { "freed" };
    println!("clean-builds: {verb} {} ({freed} bytes)", human(freed));
    Ok(())
}

/// A candidate is in use when a process touches it or its worktree, cargo holds its lock,
/// or an Orca worker or SO run owns its worktree.
fn in_use(c: &Candidate, processes: &ProcessPaths, agents: &Agents) -> bool {
    let owner_busy = match c.kind {
        Kind::Worktree { .. } => processes.uses(&c.owner) || agents.busy(&c.owner),
        Kind::Shared => false,
    };
    owner_busy || processes.uses(&c.path) || usage::cargo_lock_busy(&c.path)
}

fn human(bytes: u64) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "display only: a rounded size is fine"
    )]
    let gb = bytes as f64 / GB as f64;
    format!("{gb:.1}G")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        }
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn defaults_are_six_hours_and_forty_gb() {
        let o = parse_args(&[], Path::new("/r"), &env_of(&[])).unwrap();
        assert_eq!((o.idle_hours, o.cap_gb, o.dry_run), (6, 40, false));
        assert_eq!(o.repo, PathBuf::from("/r"));
    }

    #[test]
    fn env_sets_defaults_and_flags_override() {
        let env = env_of(&[(ENV_IDLE_HOURS, "2"), (ENV_CAP_GB, "10")]);
        let o = parse_args(&[], Path::new("/r"), &env).unwrap();
        assert_eq!((o.idle_hours, o.cap_gb), (2, 10));
        let o = parse_args(
            &args(&[
                "--dry-run",
                "--idle-hours",
                "1",
                "--cap-gb",
                "5",
                "--repo",
                "/x",
            ]),
            Path::new("/r"),
            &env,
        )
        .unwrap();
        assert_eq!((o.idle_hours, o.cap_gb, o.dry_run), (1, 5, true));
        assert_eq!(o.repo, PathBuf::from("/x"));
    }

    #[test]
    fn bad_arguments_are_rejected() {
        let env = env_of(&[]);
        assert!(parse_args(&args(&["--bogus"]), Path::new("/r"), &env).is_err());
        assert!(parse_args(&args(&["--idle-hours"]), Path::new("/r"), &env).is_err());
        assert!(parse_args(&args(&["--cap-gb", "x"]), Path::new("/r"), &env).is_err());
        let bad_env = env_of(&[(ENV_CAP_GB, "lots")]);
        assert!(parse_args(&[], Path::new("/r"), &bad_env).is_err());
    }

    #[test]
    fn shared_entries_ignore_owner_activity_but_worktrees_do_not() {
        let c = Candidate {
            path: PathBuf::from("/nonexistent-sorcar/wt/target"),
            owner: PathBuf::from("/nonexistent-sorcar/wt"),
            kind: Kind::Worktree { gone: false },
            bytes: 1,
            modified: SystemTime::UNIX_EPOCH,
        };
        let procs = ProcessPaths::from_paths(vec![PathBuf::from("/nonexistent-sorcar/wt/src")]);
        assert!(in_use(&c, &procs, &Agents::default()));
        let shared = Candidate {
            kind: Kind::Shared,
            ..c.clone()
        };
        assert!(!in_use(&shared, &procs, &Agents::default()));
        let idle = ProcessPaths::from_paths(vec![]);
        assert!(!in_use(&c, &idle, &Agents::default()));
    }
}
