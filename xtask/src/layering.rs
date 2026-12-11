//! `cargo xtask layering`: only `sorcar-ui` and `sorcar-app` may depend directly on gpui.

use std::path::Path;

use serde::Deserialize;

use crate::util;

/// Workspace crates allowed to depend on gpui directly.
pub const GPUI_ALLOWED: [&str; 2] = ["sorcar-ui", "sorcar-app"];

#[derive(Debug, Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}

#[derive(Debug, Deserialize)]
struct Package {
    name: String,
    dependencies: Vec<Dependency>,
}

#[derive(Debug, Deserialize)]
struct Dependency {
    name: String,
}

/// Runs the check against the real workspace.
pub fn run(root: &Path) -> Result<(), String> {
    let json = util::cargo_output(
        root,
        &["metadata", "--format-version", "1", "--no-deps", "--locked"],
    )?;
    let violations = violations(&json)?;
    if violations.is_empty() {
        println!(
            "layering: only {} depend on gpui",
            GPUI_ALLOWED.join(" and ")
        );
        Ok(())
    } else {
        Err(violations.join("\n"))
    }
}

/// True for gpui and its family of crates (`gpui_platform`, `gpui-macros`, ...).
pub fn is_gpui(name: &str) -> bool {
    name == "gpui" || name.starts_with("gpui_") || name.starts_with("gpui-")
}

/// Parses `cargo metadata --no-deps` JSON and lists direct gpui dependencies (any kind) of
/// workspace crates outside [`GPUI_ALLOWED`].
pub fn violations(metadata_json: &str) -> Result<Vec<String>, String> {
    let metadata: Metadata =
        serde_json::from_str(metadata_json).map_err(|e| format!("bad cargo metadata: {e}"))?;
    let mut out = Vec::new();
    for package in &metadata.packages {
        if GPUI_ALLOWED.contains(&package.name.as_str()) {
            continue;
        }
        for dep in package.dependencies.iter().filter(|d| is_gpui(&d.name)) {
            out.push(format!(
                "{} depends on {}; only {} may depend on gpui",
                package.name,
                dep.name,
                GPUI_ALLOWED.join(" and ")
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(packages: &[(&str, &[&str])]) -> String {
        let packages: Vec<serde_json::Value> = packages
            .iter()
            .map(|(name, deps)| {
                let deps: Vec<_> = deps
                    .iter()
                    .map(|d| serde_json::json!({ "name": d }))
                    .collect();
                serde_json::json!({ "name": name, "dependencies": deps })
            })
            .collect();
        serde_json::json!({ "packages": packages }).to_string()
    }

    #[test]
    fn ui_and_app_may_use_gpui() {
        let json = metadata(&[
            ("sorcar-ui", &["gpui"]),
            ("sorcar-app", &["gpui", "gpui_platform"]),
            ("sorcar-core", &["serde"]),
        ]);
        assert!(violations(&json).unwrap().is_empty());
    }

    #[test]
    fn other_crates_may_not() {
        let json = metadata(&[
            ("sorcar-core", &["gpui"]),
            ("sorcar-git", &["gpui_platform"]),
        ]);
        let found = violations(&json).unwrap();
        assert_eq!(found.len(), 2);
        assert!(found[0].starts_with("sorcar-core depends on gpui"));
    }

    #[test]
    fn gpui_family_names() {
        assert!(is_gpui("gpui"));
        assert!(is_gpui("gpui_platform"));
        assert!(is_gpui("gpui-macros"));
        assert!(!is_gpui("gpuix"));
    }
}
