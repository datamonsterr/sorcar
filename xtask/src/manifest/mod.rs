//! `cargo xtask manifest`: workspace manifest, lint, and toolchain checks
//! (QUAL-010, QUAL-011, QUAL-031), with a shrink-only allowlist in `xtask/allow/manifest.txt`
//! for existing crate manifest violations.

mod crates;
mod lints;
mod toolchain;

use std::path::Path;

use crate::allowlist::Allowlist;
use crate::scan;

const ALLOWLIST_NAME: &str = "manifest";

/// A member crate's `Cargo.toml` path (relative to workspace root) and contents.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MemberManifest<'a> {
    /// Path relative to the workspace root, e.g. `crates/sorcar-ui/Cargo.toml`.
    pub path: &'a str,
    /// File contents.
    pub text: &'a str,
}

/// Runs the `manifest` check against the real workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let cargo_toml = scan::read_to_string(&root.join("Cargo.toml"))?;
    let clippy_toml = scan::read_to_string(&root.join("clippy.toml"))?;
    let rust_toolchain = scan::read_to_string(&root.join("rust-toolchain.toml"))?;
    let cargo_config = scan::read_to_string(&root.join(".cargo/config.toml"))?;

    let member_files = read_member_manifests(root)?;
    let member_refs: Vec<MemberManifest<'_>> = member_files
        .iter()
        .map(|(path, text)| MemberManifest { path, text })
        .collect();

    let mut errors = lints::check(&cargo_toml, &clippy_toml);
    errors.extend(toolchain::check(
        &rust_toolchain,
        &cargo_toml,
        &cargo_config,
        &member_refs,
    ));

    let list = Allowlist::load(root, ALLOWLIST_NAME)?;
    let crate_violations = crates::check(&cargo_toml, &member_refs);
    if let Err(err) = list.check(ALLOWLIST_NAME, &crate_violations) {
        errors.push(err);
    }

    if errors.is_empty() {
        println!(
            "{ALLOWLIST_NAME}: {} manifests checked ({} allowlisted)",
            member_refs.len(),
            list.keys.len()
        );
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn read_member_manifests(root: &Path) -> Result<Vec<(String, String)>, String> {
    let crates_dir = root.join("crates");
    let entries = std::fs::read_dir(&crates_dir)
        .map_err(|e| format!("cannot read {}: {e}", crates_dir.display()))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", crates_dir.display()))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if !file_type.is_dir() || entry.file_name() == "target" {
            continue;
        }
        let manifest = path.join("Cargo.toml");
        if manifest.is_file() {
            paths.push(manifest);
        }
    }
    paths.sort();
    let xtask_manifest = root.join("xtask/Cargo.toml");
    if xtask_manifest.is_file() {
        paths.push(xtask_manifest);
    }

    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        let rel = scan::rel_path(root, &path);
        let text = scan::read_to_string(&path)?;
        out.push((rel, text));
    }
    Ok(out)
}
