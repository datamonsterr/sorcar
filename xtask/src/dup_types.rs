//! `cargo xtask dup-types`: forbid duplicated `pub struct` / `pub enum` names across crates
//! (QUAL-002), gated by a shrink-only allowlist in `xtask/allow/dup-types.txt`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::allowlist::{Allowlist, Violation};
use crate::scan;

const ALLOWLIST_NAME: &str = "dup-types";
const IPC_TYPES: [&str; 2] = ["Endpoint", "Listener"];
type Declarations = BTreeMap<String, Vec<(String, String)>>;

/// Runs the `dup-types` check against the workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let list = Allowlist::load(root, ALLOWLIST_NAME)?;
    let declarations = scan_workspace(root)?;
    check_ipc_types(&declarations)?;
    let violations = duplicate_types(declarations);
    list.check(ALLOWLIST_NAME, &violations)?;
    println!(
        "{ALLOWLIST_NAME}: no unallowlisted duplicate public types ({} allowlisted)",
        list.keys.len()
    );
    Ok(())
}

/// Collects public type declarations from `crates/*/src/**/*.rs`.
fn scan_workspace(root: &Path) -> Result<Declarations, String> {
    let mut by_name = Declarations::new();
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
    Ok(by_name)
}

fn check_ipc_types(declarations: &Declarations) -> Result<(), String> {
    let mut errors = Vec::new();
    for name in IPC_TYPES {
        let locs = declarations.get(name).map_or(&[][..], Vec::as_slice);
        match locs {
            [(krate, _)] if krate == "sorcar-rpc" => {}
            _ => {
                let locations: Vec<_> = locs.iter().map(|(_, loc)| loc.as_str()).collect();
                let found = if locations.is_empty() {
                    "no declarations".to_owned()
                } else {
                    locations.join(", ")
                };
                errors.push(format!(
                    "{ALLOWLIST_NAME}: {name} must be defined exactly once in sorcar-rpc; found {found}"
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn duplicate_types(by_name: Declarations) -> Vec<Violation> {
    let mut violations = Vec::new();
    for (name, locs) in by_name {
        let crates: BTreeSet<&str> = locs.iter().map(|(c, _)| c.as_str()).collect();
        if crates.len() >= 2 {
            let locations: Vec<&str> = locs.iter().map(|(_, loc)| loc.as_str()).collect();
            let detail = format!("{name} declared pub in {}", locations.join(", "));
            violations.push(Violation::new(name, detail));
        }
    }
    violations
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

    fn write_ipc_types(root: &Path) {
        write_file(
            root,
            "crates/sorcar-rpc/src/transport.rs",
            "pub struct Listener;\npub struct Endpoint<P>(P);\n",
        );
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
        let violations = duplicate_types(scan_workspace(dir.path()).unwrap());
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
        assert!(duplicate_types(scan_workspace(dir.path()).unwrap()).is_empty());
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
        assert!(duplicate_types(scan_workspace(dir.path()).unwrap()).is_empty());
    }

    #[test]
    fn qual_002_stale_entry_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_ipc_types(dir.path());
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
        write_ipc_types(dir.path());
        write_file(dir.path(), "crates/a/src/lib.rs", "pub struct ErrorCode;\n");
        write_file(dir.path(), "crates/b/src/lib.rs", "pub enum ErrorCode {}\n");
        write_file(
            dir.path(),
            "xtask/allow/dup-types.txt",
            "# shrink only\nErrorCode # a, b\n",
        );
        run(dir.path()).unwrap();
    }

    #[test]
    fn qual_003_ipc_duplicates_fail_even_if_allowlisted() {
        let dir = tempfile::tempdir().unwrap();
        write_ipc_types(dir.path());
        write_file(
            dir.path(),
            "crates/sorcar-terminal/src/protocol.rs",
            "pub enum Listener {}\npub struct Endpoint;\n",
        );
        write_file(
            dir.path(),
            "xtask/allow/dup-types.txt",
            "Endpoint\nListener\n",
        );

        let err = run(dir.path()).unwrap_err();
        assert!(err.contains("Endpoint must be defined exactly once in sorcar-rpc"));
        assert!(err.contains("Listener must be defined exactly once in sorcar-rpc"));
        assert!(err.contains("crates/sorcar-terminal/src/protocol.rs:1"));
        assert!(err.contains("crates/sorcar-rpc/src/transport.rs:2"));
    }

    #[test]
    fn qual_003_ipc_types_must_exist_in_sorcar_rpc() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/other/src/lib.rs",
            "pub struct Endpoint;\n",
        );

        let err = check_ipc_types(&scan_workspace(dir.path()).unwrap()).unwrap_err();
        assert!(err.contains("found crates/other/src/lib.rs:1"));
        assert!(err.contains("found no declarations"));
    }
}
