//! File tree, file operations and quick-open policy.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};
use thiserror::Error;

/// An entry in a workspace tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    /// Workspace-relative path using `/` separators.
    pub path: String,
    /// File or directory basename.
    pub name: String,
    /// Whether this entry is a directory.
    pub is_directory: bool,
    /// Whether this entry is a symbolic link.
    pub is_symlink: bool,
    /// Whether Git ignores this entry.
    pub ignored: bool,
}

/// Sort names using case-insensitive natural numeric order.
pub fn compare_file_names(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek(), bi.peek()) {
            (None, None) => return a.cmp(b),
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let an: String = ai.by_ref().take_while(|c| c.is_ascii_digit()).collect();
                let bn: String = bi.by_ref().take_while(|c| c.is_ascii_digit()).collect();
                let az = an.trim_start_matches('0');
                let bz = bn.trim_start_matches('0');
                let ord = az.len().cmp(&bz.len()).then_with(|| az.cmp(bz));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                let ord = an.len().cmp(&bn.len());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// Sort directory entries before files, then by natural name order.
pub fn sort_tree_entries(entries: &mut [TreeEntry]) {
    entries.sort_by(|a, b| {
        b.is_directory
            .cmp(&a.is_directory)
            .then_with(|| compare_file_names(&a.name, &b.name))
    });
}

/// Split a name filter into lowercase non-whitespace tokens.
pub fn split_file_name_filter_tokens(query: &str) -> Vec<String> {
    query
        .split(char::is_whitespace)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Test that every filter token occurs in a path, ignoring case.
pub fn matches_file_name_filter(path: &str, tokens: &[String]) -> bool {
    let lower = path.to_lowercase();
    tokens.iter().all(|token| lower.contains(token))
}

/// A path mutation error.
#[derive(Debug, Error)]
pub enum FileModelError {
    /// An I/O operation failed.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// A regular expression was invalid.
    #[error(transparent)]
    Regex(#[from] regex::Error),
}

/// Rename result for a layout to apply to an open tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathChange {
    /// Previous path.
    pub from: PathBuf,
    /// New path.
    pub to: PathBuf,
}

/// Rename a file and return the path change for open-tab tracking.
pub fn rename_file(
    from: impl AsRef<Path>,
    to: impl AsRef<Path>,
) -> Result<PathChange, FileModelError> {
    let from = from.as_ref().to_path_buf();
    let to = to.as_ref().to_path_buf();
    fs::rename(&from, &to)?;
    Ok(PathChange { from, to })
}

/// Create a file and missing parent directories; existing files are left intact.
pub fn create_file(path: impl AsRef<Path>) -> Result<PathBuf, FileModelError> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if !path.exists() {
        fs::File::create(path)?;
    }
    Ok(path.to_path_buf())
}

/// Backend that moves a path to the operating system trash.
pub trait TrashBackend {
    /// Move the path to trash.
    fn trash(&self, path: &Path) -> io::Result<()>;
}
/// System trash implementation.
pub struct OsTrash;
impl TrashBackend for OsTrash {
    fn trash(&self, path: &Path) -> io::Result<()> {
        trash::delete(path).map_err(io::Error::other)
    }
}
/// Move a path to trash through the supplied backend.
pub fn delete_to_trash(
    path: impl AsRef<Path>,
    backend: &dyn TrashBackend,
) -> Result<(), FileModelError> {
    backend.trash(path.as_ref())?;
    Ok(())
}

/// A changed file path discovered by a tree watcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeChange {
    /// Workspace-relative slash path.
    pub path: String,
}
/// Snapshot differences returned by a tree watcher poll.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeDiff {
    /// Newly seen paths.
    pub added: Vec<String>,
    /// Missing paths.
    pub removed: Vec<String>,
    /// Paths whose size or modification time changed.
    pub modified: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}
/// Poll-based recursive filesystem watcher.
pub struct TreeWatcher {
    root: PathBuf,
    interval: Duration,
    last_poll: Option<SystemTime>,
    snapshot: BTreeMap<String, Stamp>,
}
impl TreeWatcher {
    /// Create a watcher and record its initial snapshot.
    pub fn new(root: impl Into<PathBuf>, interval: Duration) -> Result<Self, FileModelError> {
        let root = root.into();
        let snapshot = scan_stamps(&root)?;
        Ok(Self {
            root,
            interval,
            last_poll: None,
            snapshot,
        })
    }
    /// Rescan after the polling interval and return added, removed, and modified file paths.
    pub fn poll(&mut self) -> Result<TreeDiff, FileModelError> {
        let now = SystemTime::now();
        if self
            .last_poll
            .is_some_and(|t| now.duration_since(t).unwrap_or_default() < self.interval)
        {
            return Ok(TreeDiff::default());
        }
        self.last_poll = Some(now);
        let next = scan_stamps(&self.root)?;
        let mut diff = TreeDiff::default();
        for (p, s) in &next {
            match self.snapshot.get(p) {
                None => diff.added.push(p.clone()),
                Some(old) if old != s => diff.modified.push(p.clone()),
                _ => {}
            }
        }
        for p in self.snapshot.keys() {
            if !next.contains_key(p) {
                diff.removed.push(p.clone());
            }
        }
        self.snapshot = next;
        Ok(diff)
    }
}
pub(super) fn scan_stamps(root: &Path) -> Result<BTreeMap<String, Stamp>, io::Error> {
    let mut result = BTreeMap::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for item in fs::read_dir(dir)? {
            let item = item?;
            let name = item.file_name();
            if name == ".git" {
                continue;
            }
            let path = item.path();
            let md = fs::symlink_metadata(&path)?;
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if md.is_dir() {
                todo.push(path);
            } else {
                result.insert(
                    rel,
                    Stamp {
                        len: md.len(),
                        modified: md.modified().ok(),
                    },
                );
            }
        }
    }
    Ok(result)
}

/// Search options matching the useful subset of ripgrep text-search behavior.
#[derive(Debug, Clone, Default)]
pub struct SearchOptions {
    /// Match letter case.
    pub case_sensitive: bool,
    /// Match whole words.
    pub whole_word: bool,
    /// Treat query as regular expression.
    pub use_regex: bool,
    /// Comma-separated include globs.
    pub include_pattern: String,
    /// Comma-separated exclude globs.
    pub exclude_pattern: String,
}

/// Mark ignored files in a directory listing using `git check-ignore --stdin`.
pub fn mark_git_ignored(root: impl AsRef<Path>, paths: &[String]) -> io::Result<BTreeSet<String>> {
    let mut child = Command::new("git")
        .current_dir(root)
        .args(["check-ignore", "--stdin", "-z"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        use std::io::Write;
        for path in paths {
            input.write_all(path.as_bytes())?;
            input.write_all(b"\0")?;
        }
    }
    let out = child.wait_with_output()?;
    let ignored = String::from_utf8_lossy(&out.stdout);
    Ok(ignored
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}

/// Normalize a quick-open query to slash-separated lowercase text and drop leading `./`.
pub fn normalize_quick_open_query(query: &str) -> String {
    let q = query.trim().replace('\\', "/").to_lowercase();
    q.split_whitespace()
        .map(|s| s.trim_start_matches("./"))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
/// Rank quick-open paths with a greedy subsequence score; exact filename hits rank first.
pub fn rank_quick_open_paths(query: &str, paths: &[String], limit: usize) -> Vec<String> {
    let q = normalize_quick_open_query(query);
    if q.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(i64, usize, String)> = paths
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let path = p.replace('\\', "/").to_lowercase();
            let mut pos = 0;
            let mut score = 0i64;
            for c in q.chars() {
                let rel = path[pos..].find(c)?;
                score += rel as i64;
                pos += rel + 1;
            }
            if path.rsplit('/').next().unwrap_or(&path).contains(&q) {
                score -= 100;
            }
            Some((score, i, p.clone()))
        })
        .collect();
    scored.sort_by_key(|x| (x.0, x.1));
    scored.into_iter().take(limit).map(|x| x.2).collect()
}
/// Whether a quick-open path is excluded by generated directories.
pub fn should_include_quick_open_path(path: &str) -> bool {
    let excluded = [".git", ".jj", ".next", ".nuxt", ".cache", "node_modules"];
    !path
        .replace('\\', "/")
        .split('/')
        .any(|part| excluded.contains(&part))
}
/// Exclude a path by a root-relative prefix with a segment boundary.
pub fn is_excluded_by_prefix(path: &str, prefixes: &[String]) -> bool {
    let path = path.replace('\\', "/");
    prefixes.iter().any(|p| {
        let p = p.replace('\\', "/").trim_end_matches('/').to_owned();
        path == p
            || path
                .strip_prefix(&p)
                .is_some_and(|tail| tail.starts_with('/'))
    })
}

/// Build ripgrep CLI arguments using Orca's glob expansion rules.
pub fn build_rg_args(query: &str, target: &str, opts: &SearchOptions) -> Vec<String> {
    let mut a = vec![
        "--no-config".into(),
        "--json".into(),
        "--hidden".into(),
        "--max-filesize".into(),
        "5M".into(),
    ];
    if !opts.case_sensitive {
        a.push("--ignore-case".into());
    }
    if opts.whole_word {
        a.push("--word-regexp".into());
    }
    if opts.use_regex {
        a.push("--engine".into());
        a.push("default".into());
    } else {
        a.push("--fixed-strings".into());
    }
    for p in split_globs(&opts.include_pattern) {
        for g in expand_glob(&p) {
            a.push("--glob".into());
            a.push(g);
        }
    }
    for p in split_globs(&opts.exclude_pattern) {
        a.push("--glob".into());
        a.push(format!(
            "!{}",
            p.trim_start_matches("./").to_string().pipe_root()
        ));
    }
    a.extend([
        "--glob".into(),
        "!{.git,.jj}".into(),
        "--".into(),
        query.into(),
        target.into(),
    ]);
    a
}
trait RootGlob {
    fn pipe_root(self) -> String;
}
impl RootGlob for String {
    fn pipe_root(self) -> String {
        if self == "out" {
            self
        } else {
            format!("/{self}")
        }
    }
}
fn split_globs(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
pub(super) fn expand_glob(p: &str) -> Vec<String> {
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return vec![];
    }
    let pat = if t.contains('/') || t.starts_with('!') || t.starts_with('/') {
        t.to_owned()
    } else {
        format!("**/{t}")
    };
    if t.len() != p.len() {
        vec![format!("{pat}/**")]
    } else {
        vec![pat.clone(), format!("{pat}/**")]
    }
}
