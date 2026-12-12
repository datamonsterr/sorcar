//! `cargo xtask dup-types`: forbid duplicated `pub struct` / `pub enum` names across crates
//! (QUAL-002), gated by a shrink-only allowlist in `xtask/allow/dup-types.txt`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::allowlist::{Allowlist, Violation};
use crate::scan;

const ALLOWLIST_NAME: &str = "dup-types";

/// Runs the `dup-types` check against the workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let list = Allowlist::load(root, ALLOWLIST_NAME)?;
    let violations = scan_workspace(root)?;
    list.check(ALLOWLIST_NAME, &violations)?;
    println!(
        "{ALLOWLIST_NAME}: no unallowlisted duplicate public types ({} allowlisted)",
        list.keys.len()
    );
    Ok(())
}

/// Scans `crates/*/src/**/*.rs` and returns one [`Violation`] per type name declared `pub` in two
/// or more distinct crates.
pub(crate) fn scan_workspace(root: &Path) -> Result<Vec<Violation>, String> {
    let mut by_name: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (krate, src_dir) in scan::crate_src_dirs(root)? {
        for path in scan::rust_files(&src_dir)? {
            if scan::has_dir_component(&path, "tests") || scan::is_test_file_name(&path) {
                continue;
            }
            let text = scan::read_to_string(&path)?;
            let rel = scan::rel_path(root, &path);
            for (line_no, name) in extract_pub_types(&text) {
                by_name
                    .entry(name)
                    .or_default()
                    .push((krate.clone(), format!("{rel}:{line_no}")));
            }
        }
    }
    let mut violations = Vec::new();
    for (name, locs) in by_name {
        let crates: BTreeSet<&str> = locs.iter().map(|(c, _)| c.as_str()).collect();
        if crates.len() >= 2 {
            let locations: Vec<&str> = locs.iter().map(|(_, loc)| loc.as_str()).collect();
            let detail = format!("{name} declared pub in {}", locations.join(", "));
            violations.push(Violation::new(name, detail));
        }
    }
    Ok(violations)
}

fn extract_pub_types(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        if let Some(name) = parse_pub_type_line(line) {
            out.push((idx + 1, name));
        }
    }
    out
}

fn parse_pub_type_line(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("//") {
        return None;
    }
    let after_pub = trimmed.strip_prefix("pub")?;
    if !after_pub.starts_with(char::is_whitespace) {
        return None;
    }
    let after_pub = after_pub.trim_start();
    let after_kw = after_pub
        .strip_prefix("struct")
        .or_else(|| after_pub.strip_prefix("enum"))?;
    if !after_kw.starts_with(char::is_whitespace) {
        return None;
    }
    let ident_start = after_kw.trim_start();
    let ident: String = ident_start
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.is_empty() {
        return None;
    }
    Some(ident)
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
    fn qual_002_reports_both_locations() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/a/src/err.rs",
            "pub enum ErrorCode {\n    A,\n}\n",
        );
        write_file(
            dir.path(),
            "crates/b/src/proto.rs",
            "\n  pub struct ErrorCode {\n    code: u32,\n}\n",
        );
        let violations = scan_workspace(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].key, "ErrorCode");
        assert!(violations[0].detail.contains("crates/a/src/err.rs:1"));
        assert!(violations[0].detail.contains("crates/b/src/proto.rs:2"));
    }

    #[test]
    fn qual_002_same_crate_is_not_a_duplicate() {
        let dir = tempfile::tempdir().unwrap();
        write_file(dir.path(), "crates/a/src/one.rs", "pub struct Shared;\n");
        write_file(dir.path(), "crates/a/src/two.rs", "pub struct Shared;\n");
        assert!(scan_workspace(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn qual_002_pub_crate_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/a/src/lib.rs",
            "pub(crate) struct Internal;\n",
        );
        write_file(
            dir.path(),
            "crates/b/src/lib.rs",
            "pub(super) enum Internal {}\n",
        );
        write_file(dir.path(), "crates/c/src/lib.rs", "pub struct Internal;\n");
        assert!(scan_workspace(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn qual_002_stale_entry_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_file(dir.path(), "crates/a/src/lib.rs", "pub struct Unique;\n");
        write_file(
            dir.path(),
            "xtask/allow/dup-types.txt",
            "# shrink only\nOldType # a, b\n",
        );
        let err = run(dir.path()).unwrap_err();
        assert!(err.contains("stale entry `OldType`"), "{err}");
    }

    #[test]
    fn qual_002_allowlisted_duplicate_passes() {
        let dir = tempfile::tempdir().unwrap();
        write_file(dir.path(), "crates/a/src/lib.rs", "pub struct ErrorCode;\n");
        write_file(dir.path(), "crates/b/src/lib.rs", "pub enum ErrorCode {}\n");
        write_file(
            dir.path(),
            "xtask/allow/dup-types.txt",
            "# shrink only\nErrorCode # a, b\n",
        );
        run(dir.path()).unwrap();
    }
}
