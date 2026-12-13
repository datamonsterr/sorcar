//! `cargo xtask allow-attrs`: forbid redundant `#[allow(...)]` / `#[expect(...)]` for
//! `clippy::unwrap_used`, `clippy::expect_used`, and `clippy::panic` on test code already covered
//! by `clippy.toml` (QUAL-032 acceptance 2), gated by `xtask/allow/allow-attrs.txt`.

use std::path::{Component, Path};

use crate::allowlist::{Allowlist, Violation};
use crate::scan;

const ALLOWLIST_NAME: &str = "allow-attrs";
const REDUNDANT_LINTS: [&str; 3] = [
    "clippy::unwrap_used",
    "clippy::expect_used",
    "clippy::panic",
];
const REASON: &str = "clippy.toml already allows this in tests";

/// Runs the `allow-attrs` check against the workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let list = Allowlist::load(root, ALLOWLIST_NAME)?;
    let violations = scan_workspace(root)?;
    list.check(ALLOWLIST_NAME, &violations)?;
    println!(
        "{ALLOWLIST_NAME}: no unallowlisted redundant test allow/expect attributes ({} allowlisted)",
        list.keys.len()
    );
    Ok(())
}

/// Scans `crates/**/*.rs` (excluding `crates/*/tests/`) and `xtask/src/**/*.rs` for redundant
/// unwrap/expect/panic allow or expect attributes on test code.
pub(crate) fn scan_workspace(root: &Path) -> Result<Vec<Violation>, String> {
    let mut files = Vec::new();
    let crates_dir = root.join("crates");
    if crates_dir.is_dir() {
        for path in scan::rust_files(&crates_dir)? {
            if !is_integration_test(&crates_dir, &path) {
                files.push(path);
            }
        }
    }
    let xtask_src = root.join("xtask/src");
    if xtask_src.is_dir() {
        files.extend(scan::rust_files(&xtask_src)?);
    }

    let mut violations = Vec::new();
    for path in files {
        let rel = scan::rel_path(root, &path);
        let text = scan::read_to_string(&path)?;
        scan_file(&path, &rel, &text, &mut violations);
    }
    Ok(violations)
}

fn is_integration_test(crates_dir: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(crates_dir) else {
        return false;
    };
    let mut comps = rel.components();
    let _krate = comps.next();
    matches!(comps.next(), Some(Component::Normal(dir)) if dir == "tests")
}

struct Attr {
    start_line: usize,
    end_line: usize,
    is_inner: bool,
    body: String,
}

fn scan_file(path: &Path, rel: &str, text: &str, out: &mut Vec<Violation>) {
    let lines: Vec<&str> = text.lines().collect();
    let in_src_test_file = scan::has_dir_component(path, "src") && scan::is_test_file_name(path);
    for attr in collect_lint_attrs(&lines) {
        if !REDUNDANT_LINTS.iter().any(|lint| attr.body.contains(lint)) {
            continue;
        }
        let flagged = if attr.is_inner {
            in_src_test_file
        } else {
            near_cfg_test_mod(&lines, &attr) || directly_above_test_fn(&lines, attr.end_line)
        };
        if flagged {
            let line_no = attr.start_line + 1;
            out.push(Violation::new(rel, format!("{rel}:{line_no}: {REASON}")));
        }
    }
}

fn collect_lint_attrs(lines: &[&str]) -> Vec<Attr> {
    let mut attrs = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        let is_inner = trimmed.starts_with("#![allow(") || trimmed.starts_with("#![expect(");
        let is_outer = trimmed.starts_with("#[allow(") || trimmed.starts_with("#[expect(");
        if !is_inner && !is_outer {
            i += 1;
            continue;
        }
        let start = i;
        let mut body = String::from(trimmed);
        while !trimmed_closes_attr(lines[i]) && i + 1 < lines.len() {
            i += 1;
            body.push(' ');
            body.push_str(lines[i].trim());
        }
        attrs.push(Attr {
            start_line: start,
            end_line: i,
            is_inner,
            body,
        });
        i += 1;
    }
    attrs
}

fn trimmed_closes_attr(line: &str) -> bool {
    let code = line.split("//").next().unwrap_or(line).trim_end();
    code.ends_with(']')
}

fn near_cfg_test_mod(lines: &[&str], attr: &Attr) -> bool {
    let min_c = attr.start_line.saturating_sub(2);
    let max_c = (attr.end_line + 2).min(lines.len().saturating_sub(1));
    (min_c..=max_c).any(|c| is_cfg_test_mod(lines, c))
}

fn is_cfg_test_mod(lines: &[&str], idx: usize) -> bool {
    if lines[idx].trim() != "#[cfg(test)]" {
        return false;
    }
    for line in &lines[idx + 1..] {
        let t = line.trim_start();
        if t.is_empty() || t.starts_with("//") || t.starts_with("#[") {
            continue;
        }
        return t.starts_with("mod ")
            || t.starts_with("pub mod ")
            || t.starts_with("pub(crate) mod ");
    }
    false
}

fn directly_above_test_fn(lines: &[&str], attr_end: usize) -> bool {
    for line in &lines[attr_end + 1..] {
        let t = line.trim();
        if t.is_empty() || t.starts_with("//") {
            continue;
        }
        if t == "#[test]" || t.starts_with("#[tokio::test") || t.starts_with("#[gpui::test") {
            return true;
        }
        if t.starts_with("#[") {
            continue;
        }
        return false;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn attr(kind: &str, lint: &str) -> String {
        format!("#[{kind}({lint})]")
    }

    fn inner_attr(kind: &str, lint: &str) -> String {
        format!("#![{kind}({lint})]")
    }

    #[test]
    fn qual_032_allow_unwrap_on_cfg_test_module_fails() {
        let dir = tempfile::tempdir().unwrap();
        let content = format!(
            "{}\n#[cfg(test)]\nmod tests {{}}\n",
            attr("allow", "clippy::unwrap_used")
        );
        write_file(dir.path(), "crates/a/src/lib.rs", &content);
        let found = scan_workspace(dir.path()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, "crates/a/src/lib.rs");
        assert!(found[0].detail.contains("crates/a/src/lib.rs:1:"));
        assert!(found[0].detail.contains(REASON));
    }

    #[test]
    fn qual_032_allow_on_test_fn_fails() {
        let dir = tempfile::tempdir().unwrap();
        let content = format!(
            "{}\n#[tokio::test]\nasync fn t() {{}}\n",
            attr("expect", "clippy::expect_used")
        );
        write_file(dir.path(), "crates/a/src/lib.rs", &content);
        let found = scan_workspace(dir.path()).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].detail.contains("crates/a/src/lib.rs:1:"));

        let dir2 = tempfile::tempdir().unwrap();
        let inner = format!(
            "{}\nfn helper() {{}}\n",
            inner_attr("allow", "clippy::panic")
        );
        write_file(dir2.path(), "crates/a/src/foo_tests.rs", &inner);
        let found2 = scan_workspace(dir2.path()).unwrap();
        assert_eq!(found2.len(), 1);
    }

    #[test]
    fn qual_032_allow_on_non_test_code_passes() {
        let dir = tempfile::tempdir().unwrap();
        let non_test = format!(
            "{}\nfn prod() {{}}\n",
            attr("expect", "clippy::unwrap_used")
        );
        write_file(dir.path(), "crates/a/src/lib.rs", &non_test);
        let integ_test = format!(
            "{}\nfn helper() {{}}\n",
            attr("allow", "clippy::unwrap_used")
        );
        write_file(dir.path(), "crates/a/tests/integration.rs", &integ_test);
        assert!(scan_workspace(dir.path()).unwrap().is_empty());
    }
}
