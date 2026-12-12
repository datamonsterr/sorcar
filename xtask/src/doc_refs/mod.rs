//! `cargo xtask doc-refs`: verify repo paths, feature IDs, and ADR numbers cited in
//! comments and docs (QUAL-013), gated by a shrink-only allowlist in `xtask/allow/doc-refs.txt`.

mod extract;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::allowlist::{Allowlist, Violation};
use crate::{scan, util};
use extract::{RefKind, extract_refs};

const ALLOWLIST_NAME: &str = "doc-refs";

/// Runs the `doc-refs` check against the repository.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let list = Allowlist::load(root, ALLOWLIST_NAME)?;
    let files = git_tracked_files(root)?;
    let violations = scan_files(root, &files)?;
    list.check(ALLOWLIST_NAME, &violations)?;
    println!(
        "{ALLOWLIST_NAME}: no unallowlisted broken references ({} allowlisted)",
        list.keys.len()
    );
    Ok(())
}

/// Lists tracked `*.rs`, `*.md`, and `*.toml` files via `git ls-files`, excluding `refs/`.
fn git_tracked_files(root: &Path) -> Result<Vec<String>, String> {
    let output = util::command("git")
        .args(["ls-files"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run git ls-files: {e}"))?;
    if !output.status.success() {
        return Err(format!("`git ls-files` failed ({})", output.status));
    }
    let stdout = String::from_utf8(output.stdout)
        .map_err(|e| format!("non-UTF-8 output from git ls-files: {e}"))?;
    let mut files: Vec<String> = stdout
        .lines()
        .map(str::trim)
        .filter(|p| !p.is_empty() && !p.starts_with("refs/"))
        .filter(|p| p.ends_with(".rs") || p.ends_with(".md") || p.ends_with(".toml"))
        .map(str::to_string)
        .collect();
    files.sort();
    Ok(files)
}

/// Scans `files` (relative to `root`) and returns one [`Violation`] per unresolved reference.
pub(crate) fn scan_files(root: &Path, files: &[String]) -> Result<Vec<Violation>, String> {
    let (feature_ids, feature_areas) = load_feature_ids(root)?;
    let adr_numbers = load_adr_numbers(root)?;
    let mut line_counts: HashMap<PathBuf, usize> = HashMap::new();
    let mut violations = Vec::new();

    for rel in files {
        let abs = root.join(rel);
        let text = scan::read_to_string(&abs)?;
        for item in extract_refs(rel, &text, &feature_areas) {
            if let Some(why) = check_ref(
                root,
                rel,
                &item.kind,
                &feature_ids,
                &adr_numbers,
                &mut line_counts,
            )? {
                let key = format!("{rel} -> {}", item.raw);
                let detail = format!(
                    "{rel}:{}: unresolved reference {} ({why})",
                    item.line, item.raw
                );
                violations.push(Violation::new(key, detail));
            }
        }
    }
    Ok(violations)
}

fn check_ref(
    root: &Path,
    citing_file: &str,
    kind: &RefKind,
    feature_ids: &BTreeSet<String>,
    adr_numbers: &BTreeSet<String>,
    line_counts: &mut HashMap<PathBuf, usize>,
) -> Result<Option<String>, String> {
    match kind {
        RefKind::FeatureId(id) => {
            if feature_ids.contains(id) {
                Ok(None)
            } else {
                Ok(Some("unknown feature ID".to_string()))
            }
        }
        RefKind::Adr(num) => {
            if adr_numbers.contains(num) {
                Ok(None)
            } else {
                Ok(Some(format!("no docs/adr/{num}-*.md")))
            }
        }
        RefKind::Path { path, lines } => {
            let Some(resolved) = resolve_path(root, citing_file, path) else {
                return Ok(Some("path not found".to_string()));
            };
            if lines.is_empty() {
                return Ok(None);
            }
            if !resolved.is_file() {
                return Ok(Some("line cited on non-file path".to_string()));
            }
            let total = cached_line_count(&resolved, line_counts)?;
            if let Some(&bad) = lines.iter().find(|&&n| n == 0 || n > total) {
                return Ok(Some(format!("line {bad} > {total} lines")));
            }
            Ok(None)
        }
    }
}

fn resolve_path(root: &Path, citing_file: &str, target: &str) -> Option<PathBuf> {
    let direct = root.join(target);
    if direct.exists() {
        return Some(direct);
    }
    if let Some(citing_dir) = root.join(citing_file).parent() {
        let rel = citing_dir.join(target);
        if rel.exists() {
            return Some(rel);
        }
    }
    if let Some(crate_root) = citing_crate_root(citing_file) {
        let rel = root.join(crate_root).join(target);
        if rel.exists() {
            return Some(rel);
        }
    }
    if target.starts_with("sorcar-") {
        let rel = root.join("crates").join(target);
        if rel.exists() {
            return Some(rel);
        }
    }
    None
}

fn citing_crate_root(citing_file: &str) -> Option<String> {
    let rest = citing_file.strip_prefix("crates/")?;
    let (krate, _) = rest.split_once('/')?;
    Some(format!("crates/{krate}"))
}

fn cached_line_count(path: &Path, cache: &mut HashMap<PathBuf, usize>) -> Result<usize, String> {
    if let Some(&count) = cache.get(path) {
        return Ok(count);
    }
    let text = scan::read_to_string(path)?;
    let count = text.lines().count();
    cache.insert(path.to_path_buf(), count);
    Ok(count)
}

fn load_feature_ids(root: &Path) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let mut ids = BTreeSet::new();
    let mut areas = BTreeSet::new();
    let dir = root.join("features");
    if !dir.is_dir() {
        return Ok((ids, areas));
    }
    let entries =
        std::fs::read_dir(&dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "toml") {
            let text = scan::read_to_string(&path)?;
            let value: toml::Value =
                toml::from_str(&text).map_err(|e| format!("invalid {}: {e}", path.display()))?;
            if let Some(features) = value.get("feature").and_then(toml::Value::as_array) {
                for item in features {
                    if let Some(id) = item.get("id").and_then(toml::Value::as_str) {
                        if let Some((area, _)) = id.split_once('-') {
                            areas.insert(area.to_string());
                        }
                        ids.insert(id.to_string());
                    }
                }
            }
        }
    }
    Ok((ids, areas))
}

fn load_adr_numbers(root: &Path) -> Result<BTreeSet<String>, String> {
    let mut nums = BTreeSet::new();
    let dir = root.join("docs/adr");
    if !dir.is_dir() {
        return Ok(nums);
    }
    let entries =
        std::fs::read_dir(&dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".md")
            && let Some((prefix, _)) = name.split_once('-')
            && prefix.len() == 4
            && prefix.bytes().all(|b| b.is_ascii_digit())
        {
            nums.insert(prefix.to_string());
        }
    }
    Ok(nums)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn qual_013_missing_repo_path_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/a/src/lib.rs",
            "// see docs/MISSING.md\nfn f() {}\n",
        );
        let err = scan_files(dir.path(), &["crates/a/src/lib.rs".into()]).unwrap();
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].key, "crates/a/src/lib.rs -> docs/MISSING.md");
    }

    #[test]
    fn qual_013_existing_path_and_crate_relative_path_pass() {
        let dir = tempfile::tempdir().unwrap();
        write_file(dir.path(), "docs/DESIGN.md", "# Design\n");
        write_file(dir.path(), "crates/a/README.md", "# Crate A\n");
        write_file(
            dir.path(),
            "crates/a/src/lib.rs",
            "// see docs/DESIGN.md and README.md\nfn f() {}\n",
        );
        let v = scan_files(dir.path(), &["crates/a/src/lib.rs".into()]).unwrap();
        assert!(v.is_empty(), "{v:?}");
    }

    #[test]
    fn qual_013_line_beyond_end_of_file_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_file(dir.path(), "docs/SHORT.md", "one\ntwo\n");
        write_file(
            dir.path(),
            "crates/a/src/lib.rs",
            "// see docs/SHORT.md:2 and docs/SHORT.md:99\n",
        );
        let v = scan_files(dir.path(), &["crates/a/src/lib.rs".into()]).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].key, "crates/a/src/lib.rs -> docs/SHORT.md:99");
    }

    #[test]
    fn qual_013_unknown_feature_id_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "features/chat.toml",
            "[[feature]]\nid = \"CHAT-001\"\n",
        );
        write_file(
            dir.path(),
            "crates/a/src/lib.rs",
            "// implements (CHAT-999) and RUSTSEC-2026-0543\n",
        );
        let v = scan_files(dir.path(), &["crates/a/src/lib.rs".into()]).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].key, "crates/a/src/lib.rs -> CHAT-999");
    }

    #[test]
    fn qual_013_known_feature_id_passes() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "features/chat.toml",
            "[[feature]]\nid = \"CHAT-001\"\n",
        );
        write_file(
            dir.path(),
            "crates/a/src/lib.rs",
            "// implements (CHAT-001)\n",
        );
        let v = scan_files(dir.path(), &["crates/a/src/lib.rs".into()]).unwrap();
        assert!(v.is_empty(), "{v:?}");
    }

    #[test]
    fn qual_013_unknown_adr_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_file(dir.path(), "docs/adr/0001-init.md", "# ADR 1\n");
        write_file(
            dir.path(),
            "crates/a/src/lib.rs",
            "// see ADR-0001 and ADR-9999 item 2\n",
        );
        let v = scan_files(dir.path(), &["crates/a/src/lib.rs".into()]).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].key, "crates/a/src/lib.rs -> ADR-9999");
    }

    #[test]
    fn qual_013_stale_allowlist_entry_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_file(dir.path(), "crates/a/src/lib.rs", "// clean\n");
        write_file(
            dir.path(),
            "xtask/allow/doc-refs.txt",
            "# shrink-only\ncrates/a/src/lib.rs -> docs/OLD.md\n",
        );
        let list = Allowlist::load(dir.path(), ALLOWLIST_NAME).unwrap();
        let v = scan_files(dir.path(), &["crates/a/src/lib.rs".into()]).unwrap();
        let err = list.check(ALLOWLIST_NAME, &v).unwrap_err();
        assert!(err.contains("stale entry"), "{err}");
    }

    #[test]
    fn qual_013_orca_and_so_references_are_external() {
        let dir = tempfile::tempdir().unwrap();
        write_file(dir.path(), "docs/REAL.md", "# Real\n");
        write_file(
            dir.path(),
            "features/chat.toml",
            concat!(
                "source = \"orca: docs/site/content/docs/native-chat.mdx; ",
                "so: SPEC.md; audit: docs/REAL.md\"\n",
                "other = \"crates/so-supervisor/tests/runs.rs and crates/so/tests/a.rs\"\n",
            ),
        );
        write_file(
            dir.path(),
            "crates/a/src/lib.rs",
            "// SO ADR-0020 and SO's ADR-0021 are external; ADR-9999 is local\n",
        );
        let v = scan_files(
            dir.path(),
            &["features/chat.toml".into(), "crates/a/src/lib.rs".into()],
        )
        .unwrap();
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].key, "crates/a/src/lib.rs -> ADR-9999");

        write_file(
            dir.path(),
            "features/bad.toml",
            "source = \"orca: SPEC.md; sorcar: docs/MISSING.md\"\n",
        );
        let v2 = scan_files(dir.path(), &["features/bad.toml".into()]).unwrap();
        assert_eq!(v2.len(), 1, "{v2:?}");
        assert_eq!(v2[0].key, "features/bad.toml -> docs/MISSING.md");
    }
}
