//! `cargo xtask build-env`: build output must not live in a temp directory.
//!
//! `/tmp` is a small tmpfs (RAM) on the dev machine, and temp dirs are wiped behind cargo's back.
//! Agents must keep the default `target/` (or a disk-backed cache), so the gate rejects a target
//! or build dir under `/tmp`, `/var/tmp` or the OS temp dir.

use std::path::{Path, PathBuf};

use crate::util;

/// Runs the check against cargo's resolved target and build directories.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let json = util::cargo_output(root, &["metadata", "--format-version", "1", "--no-deps"])?;
    let meta: serde_json::Value =
        serde_json::from_str(&json).map_err(|e| format!("bad cargo metadata: {e}"))?;
    let dirs: Vec<PathBuf> = ["target_directory", "build_directory"]
        .iter()
        .filter_map(|k| meta.get(k)?.as_str().map(PathBuf::from))
        .collect();
    let problems: Vec<String> = dirs
        .iter()
        .filter_map(|d| in_temp(d, &temp_roots()))
        .collect();
    if problems.is_empty() {
        println!("build-env: build output is outside temp directories");
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// Temp roots on this machine.
pub(crate) fn temp_roots() -> Vec<PathBuf> {
    let mut roots = vec![std::env::temp_dir()];
    if cfg!(unix) {
        roots.push(PathBuf::from("/tmp"));
        roots.push(PathBuf::from("/var/tmp"));
    }
    roots
        .into_iter()
        .map(|r| r.canonicalize().unwrap_or(r))
        .collect()
}

/// An error message when `dir` lies under one of `roots`.
pub(crate) fn in_temp(dir: &Path, roots: &[PathBuf]) -> Option<String> {
    let resolved = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    // Both sides canonical: on macOS /tmp is a link to /private/tmp.
    let root = roots.iter().find(|r| {
        let canonical = r.canonicalize().unwrap_or_else(|_| r.to_path_buf());
        resolved.starts_with(&canonical) || resolved.starts_with(r)
    })?;
    Some(format!(
        "build output {} is inside the temp directory {}: unset CARGO_TARGET_DIR / \
         CARGO_BUILD_BUILD_DIR (keep the default target/) - see docs/adr/0003-build-cache-and-cleanup.md",
        dir.display(),
        root.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_under_tmp_is_rejected() {
        let roots = [PathBuf::from("/tmp")];
        assert!(in_temp(Path::new("/tmp/sorcar-target"), &roots).is_some());
        assert!(in_temp(Path::new("/tmp"), &roots).is_some());
    }

    #[test]
    fn target_elsewhere_is_accepted() {
        let roots = [PathBuf::from("/tmp")];
        assert!(in_temp(Path::new("/home/u/sorcar/target"), &roots).is_none());
        assert!(in_temp(Path::new("/tmpfoo/target"), &roots).is_none());
    }

    #[test]
    fn this_checkout_passes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let target = root.join("target");
        assert!(in_temp(&target, &[PathBuf::from("/nonexistent-temp-root")]).is_none());
    }
}
