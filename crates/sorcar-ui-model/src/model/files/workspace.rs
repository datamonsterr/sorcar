//! Workspace file listing helpers for the explorer and quick open.
use std::fs;
use std::path::Path;

use super::{
    TreeEntry, is_excluded_by_prefix, mark_git_ignored, should_include_quick_open_path,
    sort_tree_entries,
};

/// The canonical form of `path` as tabs store it. A path that no longer exists (the old side of
/// a rename) is resolved through its parent, so it still matches the canonical path a tab
/// recorded while the file existed (macOS `/var` is `/private/var`).
/// Normalizes an editor tab path, including a removed file in a symlinked directory.
pub fn normalize_path_string(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| {
        match (path.parent().map(fs::canonicalize), path.file_name()) {
            (Some(Ok(parent)), Some(name)) => parent.join(name),
            _ => path.to_path_buf(),
        }
    });
    let s = resolved.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned()
}

/// Compares two tab paths with either directory separator.
pub fn paths_match(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    a.replace('\\', "/") == b.replace('\\', "/")
}

/// Walks the workspace for the Explorer, marking ignored entries.
pub fn list_workspace_entries(root: &Path) -> Vec<TreeEntry> {
    let mut entries = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        for item in read.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            if name == ".git" {
                continue;
            }
            let path = item.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let is_dir = meta.is_dir();
            if is_dir {
                todo.push(path);
            }
            entries.push(TreeEntry {
                path: rel,
                name,
                is_directory: is_dir,
                is_symlink: meta.file_type().is_symlink(),
                ignored: false,
            });
        }
    }
    let rel_paths: Vec<String> = entries.iter().map(|e| e.path.clone()).collect();
    if let Ok(ignored) = mark_git_ignored(root, &rel_paths) {
        for entry in &mut entries {
            if ignored.contains(&entry.path) {
                entry.ignored = true;
            }
        }
    }
    sort_tree_entries(&mut entries);
    entries
}

/// Collects workspace-relative Quick Open matches, pruning excluded directories.
pub fn collect_files_recursive(
    root: &Path,
    dir: &Path,
    exclude_prefixes: &[String],
    out: &mut Vec<String>,
) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for item in read.flatten() {
        let path = item.path();
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if !should_include_quick_open_path(&rel_str)
            || is_excluded_by_prefix(&rel_str, exclude_prefixes)
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            collect_files_recursive(root, &path, exclude_prefixes, out);
        } else {
            out.push(rel_str);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_009_missing_path_normalizes_through_its_canonical_parent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let real = dir.path().join("real");
        fs::create_dir(&real).expect("mkdir");
        #[cfg(unix)]
        let via = {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&real, &link).expect("symlink");
            link
        };
        #[cfg(not(unix))]
        let via = real.clone();
        let file = real.join("a.txt");
        fs::write(&file, "x").expect("write");
        let tab_path = normalize_path_string(&via.join("a.txt"));
        fs::remove_file(&file).expect("remove");
        // Gone now, as after a rename: still the same string as when it existed.
        assert_eq!(normalize_path_string(&via.join("a.txt")), tab_path);
    }
}
