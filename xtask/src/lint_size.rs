//! `cargo xtask lint-size`: no `.rs` file under `crates/` may exceed [`MAX_LINES`] lines.

use std::path::{Path, PathBuf};

/// The line cap per Rust source file.
pub(crate) const MAX_LINES: usize = 600;

/// Runs the check against the real workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let offenders = oversized(&root.join("crates"), MAX_LINES)?;
    if offenders.is_empty() {
        println!("lint-size: every .rs file under crates/ is at most {MAX_LINES} lines");
        return Ok(());
    }
    let list: Vec<String> = offenders
        .iter()
        .map(|(path, n)| format!("{} has {n} lines (max {MAX_LINES})", rel(root, path)))
        .collect();
    Err(list.join("\n"))
}

/// Every `.rs` file under `dir` with more than `max` lines, sorted by path.
pub(crate) fn oversized(dir: &Path, max: usize) -> Result<Vec<(PathBuf, usize)>, String> {
    let mut files = Vec::new();
    collect_rs(dir, &mut files)?;
    files.sort();
    let mut out = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let lines = text.lines().count();
        if lines > max {
            out.push((path, lines));
        }
    }
    Ok(out)
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if file_type.is_dir() {
            if entry.file_name() != "target" {
                collect_rs(&path, out)?;
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_lines(path: &Path, n: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "//\n".repeat(n)).unwrap();
    }

    #[test]
    fn flags_only_files_over_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        write_lines(&dir.path().join("a/src/ok.rs"), 600);
        write_lines(&dir.path().join("a/src/deep/big.rs"), 601);
        write_lines(&dir.path().join("a/notes.txt"), 900);
        write_lines(&dir.path().join("a/target/gen.rs"), 900);
        let found = oversized(dir.path(), 600).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].0.ends_with("a/src/deep/big.rs"));
        assert_eq!(found[0].1, 601);
    }

    #[test]
    fn empty_tree_passes() {
        let dir = tempfile::tempdir().unwrap();
        assert!(oversized(dir.path(), 600).unwrap().is_empty());
    }
}
