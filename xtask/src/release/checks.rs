//! The individual release-config rules; each returns the problems it finds.

use std::collections::BTreeSet;
use std::path::Path;

use super::yaml::{block_scalar, jobs, list_items};
use super::{BUNDLE_FORMATS, DRY_RUN_PATHS, TAG_PACKAGE, TARGETS};
use crate::commit_lint::TYPES;

/// The root Cargo.toml declares `[profile.dist]` inheriting `release`: `dist build` passes
/// `--profile dist`, and cargo fails with "profile `dist` is not defined" without it (release.yml
/// run 49015875145: every build-local-artifacts job failed). `dist init` writes it; a hand-made
/// dist-workspace.toml does not.
pub(crate) fn dist_profile_problems(cargo_toml: &str) -> Vec<String> {
    let table: toml::Table = match toml::from_str(cargo_toml) {
        Ok(t) => t,
        Err(e) => return vec![format!("Cargo.toml: {e}")],
    };
    let profile = table
        .get("profile")
        .and_then(toml::Value::as_table)
        .and_then(|p| p.get("dist"))
        .and_then(toml::Value::as_table);
    match profile {
        None => vec![
            "Cargo.toml: [profile.dist] is missing; dist builds with --profile dist \
             (add inherits = \"release\", lto = \"thin\" as `dist init` does)"
                .to_string(),
        ],
        Some(p) if p.get("inherits").and_then(toml::Value::as_str) != Some("release") => {
            vec!["Cargo.toml: [profile.dist] must set inherits = \"release\"".to_string()]
        }
        Some(_) => Vec::new(),
    }
}

/// dist-workspace.toml: targets, installers, checksums, the hand-off to release-plz's draft, the
/// bundle and gate jobs, and the same dist version as install-dist.sh.
pub(crate) fn dist_problems(dist_toml: &str, install_script: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let table: toml::Table = match toml::from_str(dist_toml) {
        Ok(t) => t,
        Err(e) => return vec![format!("dist-workspace.toml: {e}")],
    };
    let Some(dist) = table.get("dist").and_then(toml::Value::as_table) else {
        return vec!["dist-workspace.toml: no [dist] table".to_string()];
    };
    let strings = |key: &str| -> BTreeSet<String> {
        dist.get(key)
            .and_then(toml::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let targets = strings("targets");
    for target in TARGETS {
        if !targets.contains(target) {
            problems.push(format!("dist-workspace.toml: target {target} is missing"));
        }
    }
    let installers = strings("installers");
    for installer in ["shell", "powershell"] {
        if !installers.contains(installer) {
            problems.push(format!(
                "dist-workspace.toml: installer {installer} is missing"
            ));
        }
    }
    let expect = |key: &str, value: toml::Value| {
        (dist.get(key) != Some(&value))
            .then(|| format!("dist-workspace.toml: {key} must be {value}"))
    };
    problems.extend(expect("checksum", "sha256".into()));
    problems.extend(expect("hosting", "github".into()));
    problems.extend(expect("create-release", false.into()));
    if !strings("local-artifacts-jobs").contains("./release-bundles") {
        problems.push(
            "dist-workspace.toml: local-artifacts-jobs must include ./release-bundles".into(),
        );
    }
    if !strings("global-artifacts-jobs").contains("./release-check") {
        problems
            .push("dist-workspace.toml: global-artifacts-jobs must include ./release-check".into());
    }
    let version = dist.get("cargo-dist-version").and_then(toml::Value::as_str);
    let script_version = install_script
        .lines()
        .find_map(|l| l.strip_prefix("DIST_VERSION="))
        .map(|v| v.trim_matches('"'));
    if version.is_none() || version != script_version {
        problems.push(format!(
            "dist version mismatch: dist-workspace.toml has {version:?}, \
             .github/scripts/install-dist.sh has {script_version:?}"
        ));
    }
    problems
}

/// A distributed package opts in with `[package.metadata.dist] dist = true` (all crates have
/// `publish = false`, which dist would otherwise skip) and declares its repository.
pub(crate) fn dist_package_problems(package: &str, manifest: &str) -> Vec<String> {
    let table: toml::Table = match toml::from_str(manifest) {
        Ok(t) => t,
        Err(e) => return vec![format!("crates/{package}/Cargo.toml: {e}")],
    };
    let pkg = table.get("package");
    let mut problems = Vec::new();
    let dist = pkg
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("dist"))
        .and_then(|d| d.get("dist"))
        .and_then(toml::Value::as_bool);
    if dist != Some(true) {
        problems.push(format!(
            "crates/{package}/Cargo.toml: [package.metadata.dist] dist = true is missing"
        ));
    }
    if pkg.and_then(|p| p.get("repository")).is_none() {
        problems.push(format!(
            "crates/{package}/Cargo.toml: repository is missing"
        ));
    }
    problems
}

/// release-plz.toml: git-only versions (nothing goes to crates.io), release only from the release
/// PR, one version group with every workspace member, and one package carrying the vX.Y.Z tag,
/// the draft release and the root CHANGELOG.md.
pub(crate) fn release_plz_problems(release_plz_toml: &str, members: &[String]) -> Vec<String> {
    let table: toml::Table = match toml::from_str(release_plz_toml) {
        Ok(t) => t,
        Err(e) => return vec![format!("release-plz.toml: {e}")],
    };
    let mut problems = Vec::new();
    let workspace = table.get("workspace");
    let ws = |key: &str| workspace.and_then(|w| w.get(key)).cloned();
    for (key, value) in [
        ("git_only", true),
        ("publish", false),
        ("release_always", false),
        ("git_tag_enable", false),
        ("git_release_enable", false),
        ("changelog_update", false),
    ] {
        if ws(key) != Some(value.into()) {
            problems.push(format!(
                "release-plz.toml: [workspace] {key} must be {value}"
            ));
        }
    }
    let packages: Vec<&toml::Table> = table
        .get("package")
        .and_then(toml::Value::as_array)
        .map(|a| a.iter().filter_map(toml::Value::as_table).collect())
        .unwrap_or_default();
    let get =
        |p: &toml::Table, key: &str| p.get(key).and_then(toml::Value::as_str).map(str::to_string);
    for member in members {
        let Some(package) = packages
            .iter()
            .find(|p| get(p, "name").as_deref() == Some(member))
        else {
            problems.push(format!(
                "release-plz.toml: no [[package]] for workspace member {member}"
            ));
            continue;
        };
        if get(package, "version_group").as_deref() != Some("sorcar") {
            problems.push(format!(
                "release-plz.toml: {member} must have version_group = \"sorcar\""
            ));
        }
        if get(package, "git_tag_name").as_deref() != Some("v{{ version }}") {
            problems.push(format!(
                "release-plz.toml: {member} must have git_tag_name = \"v{{{{ version }}}}\""
            ));
        }
    }
    let tagged: Vec<String> = packages
        .iter()
        .filter(|p| p.get("git_tag_enable") == Some(&true.into()))
        .filter_map(|p| get(p, "name"))
        .collect();
    if tagged != [TAG_PACKAGE] {
        problems.push(format!(
            "release-plz.toml: only {TAG_PACKAGE} may set git_tag_enable = true (found {tagged:?})"
        ));
    }
    if let Some(tag) = packages
        .iter()
        .find(|p| get(p, "name").as_deref() == Some(TAG_PACKAGE))
    {
        for (key, value) in [
            ("git_release_enable", toml::Value::from(true)),
            ("git_release_draft", true.into()),
            ("changelog_update", true.into()),
            ("changelog_path", "./CHANGELOG.md".into()),
        ] {
            if tag.get(key) != Some(&value) {
                problems.push(format!(
                    "release-plz.toml: {TAG_PACKAGE} must set {key} = {value}"
                ));
            }
        }
        let included: BTreeSet<&str> = tag
            .get("changelog_include")
            .and_then(toml::Value::as_array)
            .map(|a| a.iter().filter_map(toml::Value::as_str).collect())
            .unwrap_or_default();
        for member in members.iter().filter(|m| *m != TAG_PACKAGE) {
            if !included.contains(member.as_str()) {
                problems.push(format!(
                    "release-plz.toml: {TAG_PACKAGE} changelog_include is missing {member}"
                ));
            }
        }
    }
    problems
}

/// packaging/packager.toml: names, the sorcar-app main binary, and icons that exist.
pub(crate) fn packager_problems(packager_toml: &str, packaging_dir: &Path) -> Vec<String> {
    let table: toml::Table = match toml::from_str(packager_toml) {
        Ok(t) => t,
        Err(e) => return vec![format!("packaging/packager.toml: {e}")],
    };
    let mut problems = Vec::new();
    for key in ["name", "product-name", "identifier"] {
        if table
            .get(key)
            .and_then(toml::Value::as_str)
            .is_none_or(str::is_empty)
        {
            problems.push(format!("packaging/packager.toml: {key} is missing"));
        }
    }
    let main_binary = table
        .get("binaries")
        .and_then(toml::Value::as_array)
        .and_then(|b| b.iter().find(|b| b.get("main") == Some(&true.into())))
        .and_then(|b| b.get("path"))
        .and_then(toml::Value::as_str);
    if main_binary != Some("sorcar-app") {
        problems.push("packaging/packager.toml: the main binary must be sorcar-app".into());
    }
    let icons: Vec<&str> = table
        .get("icons")
        .and_then(toml::Value::as_array)
        .map(|a| a.iter().filter_map(toml::Value::as_str).collect())
        .unwrap_or_default();
    if icons.is_empty() {
        problems.push("packaging/packager.toml: icons are required (AppImage needs one)".into());
    }
    for icon in icons {
        if !packaging_dir.join(icon).is_file() {
            problems.push(format!(
                "packaging/packager.toml: icon {icon} does not exist"
            ));
        }
    }
    for key in ["version", "binaries-dir", "out-dir"] {
        if table.contains_key(key) {
            problems.push(format!(
                "packaging/packager.toml: {key} is set by `cargo xtask bundle-config`, not here"
            ));
        }
    }
    problems
}

/// pr-title.yml lists exactly the commit types `cargo xtask commit-lint` accepts.
pub(crate) fn pr_title_problems(workflow: &str) -> Vec<String> {
    let types = block_scalar(workflow, "types: |");
    let expected: Vec<String> = TYPES.iter().map(|t| t.to_string()).collect();
    if types != expected {
        vec![format!(
            "pr-title.yml: `types` {types:?} must equal commit_lint::TYPES {expected:?}"
        )]
    } else {
        Vec::new()
    }
}

/// release-dry-run.yml runs on PRs touching the release config and runs every dry run.
pub(crate) fn dry_run_problems(workflow: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if !workflow.contains("pull_request:") {
        problems.push("release-dry-run.yml: must run on pull_request".into());
    }
    let paths = list_items(workflow, "paths:");
    for path in DRY_RUN_PATHS {
        if !paths.iter().any(|p| p == path) {
            problems.push(format!("release-dry-run.yml: paths must include {path}"));
        }
    }
    for step in [
        "dist plan --tag",
        "release-plz update",
        "cargo xtask release-check --config",
        "cargo xtask bundle-config",
        "cargo packager",
        // A real build of one target, which `dist plan` cannot replace (QUAL-069).
        "dist build --tag",
        "--artifacts=local --target=x86_64-unknown-linux-gnu",
    ] {
        if !workflow.contains(step) {
            problems.push(format!("release-dry-run.yml: must run `{step}`"));
        }
    }
    problems
}

/// release-bundles.yml builds every bundle format and uploads `artifacts-*` for dist's host job.
pub(crate) fn bundle_workflow_problems(workflow: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for formats in BUNDLE_FORMATS {
        if !workflow.contains(&format!("formats: {formats}")) {
            problems.push(format!(
                "release-bundles.yml: no matrix entry with formats {formats}"
            ));
        }
    }
    for needle in [
        "workflow_call:",
        "cargo build --release --locked -p sorcar-app",
        "cargo xtask bundle-config",
        "name: artifacts-bundles-",
        ".sha256",
    ] {
        if !workflow.contains(needle) {
            problems.push(format!("release-bundles.yml: must contain `{needle}`"));
        }
    }
    problems
}

/// Every `uses:` is a local workflow or pinned to a 40-hex commit, and every job that runs on a
/// runner has `timeout-minutes` (jobs that call a reusable workflow cannot set one).
pub(crate) fn workflow_problems(name: &str, workflow: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for (index, line) in workflow.lines().enumerate() {
        let trimmed = line.trim_start().trim_start_matches("- ");
        let Some(target) = trimmed.strip_prefix("uses:") else {
            continue;
        };
        let target = target.trim().trim_matches('"');
        if target.starts_with("./") {
            continue;
        }
        let pinned = target
            .split_once('@')
            .map(|(_, rev)| rev.split_whitespace().next().unwrap_or(""))
            .is_some_and(|rev| rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()));
        if !pinned {
            problems.push(format!(
                "{name}:{}: `{target}` is not pinned to a commit SHA",
                index + 1
            ));
        }
    }
    for (job, body) in jobs(workflow) {
        if body.iter().any(|l| l.trim_start().starts_with("runs-on:"))
            && !body
                .iter()
                .any(|l| l.trim_start().starts_with("timeout-minutes:"))
        {
            problems.push(format!("{name}: job `{job}` has no timeout-minutes"));
        }
    }
    problems
}
