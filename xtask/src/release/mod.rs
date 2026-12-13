//! Release configuration checks and helpers (docs/release.md).
//!
//! - `cargo xtask release-check --tag vX.Y.Z`: the tag is `v` + the workspace version and
//!   CHANGELOG.md has a `## [X.Y.Z]` section (release.yml gate, before publishing).
//! - `cargo xtask release-check --config`: dist, release-plz, cargo-packager and the release
//!   workflows agree with each other (release-dry-run.yml, and the unit tests below).
//! - `cargo xtask bundle-config --binaries-dir D --out-dir O`: writes `O/packager.json`, the
//!   cargo-packager config for the desktop bundles (packaging/packager.toml plus version and paths).

use std::path::{Path, PathBuf};

mod checks;
#[cfg(test)]
mod tests;
mod yaml;

pub(crate) use checks::*;

/// Targets dist must build `sorcar` and `sorcar-ptyd` for.
pub(crate) const TARGETS: [&str; 5] = [
    "aarch64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
];

/// Packages dist distributes, with the binary each one ships.
pub(crate) const DIST_PACKAGES: [(&str, &str); 2] =
    [("sorcar-cli", "sorcar"), ("sorcar-ptyd", "sorcar-ptyd")];

/// The package that carries the vX.Y.Z tag, the GitHub Release and CHANGELOG.md.
pub(crate) const TAG_PACKAGE: &str = "sorcar-cli";

/// Workflows of the release pipeline; every `uses:` is SHA-pinned and every job has a timeout.
pub(crate) const WORKFLOWS: [&str; 6] = [
    "release.yml",
    "release-bundles.yml",
    "release-check.yml",
    "release-plz.yml",
    "release-dry-run.yml",
    "pr-title.yml",
];

/// Files whose change must trigger release-dry-run.yml (each matched by one of its `paths`).
pub(crate) const DRY_RUN_PATHS: [&str; 10] = [
    "Cargo.toml",
    "dist-workspace.toml",
    "release-plz.toml",
    "packaging/**",
    "crates/sorcar-cli/Cargo.toml",
    "crates/sorcar-ptyd/Cargo.toml",
    "crates/sorcar-app/Cargo.toml",
    ".github/scripts/install-dist.sh",
    ".github/workflows/release*.yml",
    "xtask/src/release/**",
];

/// Bundle formats per runner OS in release-bundles.yml.
pub(crate) const BUNDLE_FORMATS: [&str; 3] = ["deb,appimage", "dmg", "wix"];

const USAGE: &str = "usage: cargo xtask release-check [--config] [--tag vX.Y.Z]";
const BUNDLE_USAGE: &str = "usage: cargo xtask bundle-config --binaries-dir DIR --out-dir DIR";

/// `cargo xtask release-check [--config] [--tag TAG]`.
pub(crate) fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let mut config = false;
    let mut tag = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--config" => config = true,
            "--tag" => tag = Some(rest.next().ok_or(USAGE)?.clone()),
            _ => return Err(USAGE.to_string()),
        }
    }
    if !config && tag.is_none() {
        return Err(USAGE.to_string());
    }
    let mut problems = Vec::new();
    if config {
        problems.extend(check_config(root));
    }
    if let Some(tag) = tag {
        let version = workspace_version(&read(root, "Cargo.toml")?)?;
        let changelog = std::fs::read_to_string(root.join("CHANGELOG.md")).unwrap_or_default();
        problems.extend(check_tag(&tag, &version, &changelog));
    }
    if problems.is_empty() {
        eprintln!("release-check: ok");
        Ok(())
    } else {
        Err(format!("release-check:\n  - {}", problems.join("\n  - ")))
    }
}

/// The tag must be `v` + the workspace version, and CHANGELOG.md must have its section.
pub(crate) fn check_tag(tag: &str, version: &str, changelog: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if tag != format!("v{version}") {
        problems.push(format!(
            "tag `{tag}` does not match the workspace version (expected v{version})"
        ));
    }
    let heading = format!("## [{version}]");
    if !changelog.lines().any(|line| line.starts_with(&heading)) {
        problems.push(format!("CHANGELOG.md has no `{heading}` section"));
    }
    problems
}

/// Every cross-file rule of the release config, read from the repository at `root`.
pub(crate) fn check_config(root: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let mut file = |rel: &str| match read(root, rel) {
        Ok(text) => Some(text),
        Err(e) => {
            problems.push(e);
            None
        }
    };
    let cargo = file("Cargo.toml");
    let dist = file("dist-workspace.toml");
    let install = file(".github/scripts/install-dist.sh");
    let plz = file("release-plz.toml");
    let packager = file("packaging/packager.toml");
    let pr_title = file(".github/workflows/pr-title.yml");
    let dry_run = file(".github/workflows/release-dry-run.yml");
    let bundles = file(".github/workflows/release-bundles.yml");
    let workflows: Vec<(String, Option<String>)> = WORKFLOWS
        .iter()
        .map(|w| (w.to_string(), file(&format!(".github/workflows/{w}"))))
        .collect();
    let manifests: Vec<(String, Option<String>)> = DIST_PACKAGES
        .iter()
        .map(|(p, _)| (p.to_string(), file(&format!("crates/{p}/Cargo.toml"))))
        .collect();

    if let (Some(dist), Some(install)) = (&dist, &install) {
        problems.extend(dist_problems(dist, install));
    }
    if let (Some(_), Some(cargo)) = (&dist, &cargo) {
        problems.extend(dist_profile_problems(cargo));
    }
    for (package, manifest) in &manifests {
        if let Some(manifest) = manifest {
            problems.extend(dist_package_problems(package, manifest));
        }
    }
    match workspace_members(root) {
        Ok(members) => {
            if let Some(plz) = &plz {
                problems.extend(release_plz_problems(plz, &members));
            }
        }
        Err(e) => problems.push(e),
    }
    if let Some(packager) = &packager {
        problems.extend(packager_problems(packager, &root.join("packaging")));
    }
    if let Some(pr_title) = &pr_title {
        problems.extend(pr_title_problems(pr_title));
    }
    if let Some(dry_run) = &dry_run {
        problems.extend(dry_run_problems(dry_run));
    }
    if let Some(bundles) = &bundles {
        problems.extend(bundle_workflow_problems(bundles));
    }
    for (name, text) in &workflows {
        if let Some(text) = text {
            problems.extend(workflow_problems(name, text));
        }
    }
    problems
}

/// `cargo xtask bundle-config --binaries-dir D --out-dir O`: writes `O/packager.json`.
pub(crate) fn bundle_config(root: &Path, args: &[String]) -> Result<(), String> {
    let (binaries_dir, out_dir) = match args {
        [a, bin, b, out] if a == "--binaries-dir" && b == "--out-dir" => (bin, out),
        [b, out, a, bin] if a == "--binaries-dir" && b == "--out-dir" => (bin, out),
        _ => return Err(BUNDLE_USAGE.to_string()),
    };
    let version = workspace_version(&read(root, "Cargo.toml")?)?;
    let packager = read(root, "packaging/packager.toml")?;
    let config = packager_json(
        &packager,
        &version,
        &root.join("packaging"),
        &absolute(root, binaries_dir),
        &absolute(root, out_dir),
    )?;
    let out = absolute(root, out_dir);
    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let path = out.join("packager.json");
    let text = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    eprintln!("wrote {}", path.display());
    Ok(())
}

/// packaging/packager.toml as JSON, with the version, absolute icon paths and the build dirs.
pub(crate) fn packager_json(
    packager_toml: &str,
    version: &str,
    packaging_dir: &Path,
    binaries_dir: &Path,
    out_dir: &Path,
) -> Result<serde_json::Value, String> {
    let mut table: toml::Table =
        toml::from_str(packager_toml).map_err(|e| format!("packaging/packager.toml: {e}"))?;
    if let Some(icons) = table.get_mut("icons").and_then(toml::Value::as_array_mut) {
        for icon in icons.iter_mut() {
            if let Some(rel) = icon.as_str() {
                *icon = packaging_dir.join(rel).display().to_string().into();
            }
        }
    }
    table.insert("version".into(), version.into());
    table.insert(
        "binaries-dir".into(),
        binaries_dir.display().to_string().into(),
    );
    table.insert("out-dir".into(), out_dir.display().to_string().into());
    serde_json::to_value(&table).map_err(|e| e.to_string())
}

/// `[workspace.package] version` of the root Cargo.toml.
pub(crate) fn workspace_version(cargo_toml: &str) -> Result<String, String> {
    let table: toml::Table = toml::from_str(cargo_toml).map_err(|e| format!("Cargo.toml: {e}"))?;
    table
        .get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("version"))
        .and_then(toml::Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "Cargo.toml: no [workspace.package] version".to_string())
}

/// Package names of the workspace members (`crates/*` and `xtask`).
fn workspace_members(root: &Path) -> Result<Vec<String>, String> {
    let mut manifests = vec![root.join("xtask/Cargo.toml")];
    let crates = root.join("crates");
    let entries =
        std::fs::read_dir(&crates).map_err(|e| format!("cannot read {}: {e}", crates.display()))?;
    for entry in entries.flatten() {
        let manifest = entry.path().join("Cargo.toml");
        if manifest.is_file() {
            manifests.push(manifest);
        }
    }
    let mut names = Vec::new();
    for manifest in manifests {
        let text = std::fs::read_to_string(&manifest)
            .map_err(|e| format!("cannot read {}: {e}", manifest.display()))?;
        let table: toml::Table =
            toml::from_str(&text).map_err(|e| format!("{}: {e}", manifest.display()))?;
        if let Some(name) = table
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(toml::Value::as_str)
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    Ok(names)
}

fn read(root: &Path, rel: &str) -> Result<String, String> {
    std::fs::read_to_string(root.join(rel)).map_err(|e| format!("cannot read {rel}: {e}"))
}

fn absolute(root: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}
