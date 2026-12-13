//! `cargo xtask layering`: enforce crate layering (gpui restricted to the desktop crates, normal `so-supervisor` dependencies restricted to `sorcar-so`,
//! `so-harness`/`so-testkit` restricted to dev or optional deps, and
//! `sorcar-orchestration` engine/dag free of `so_core`/`so_supervisor` paths).

use std::path::Path;

use serde::Deserialize;

use crate::{scan, util};

/// Workspace crates allowed to depend on gpui directly.
pub(crate) const GPUI_ALLOWED: [&str; 3] = ["sorcar-ui-kit", "sorcar-ui", "sorcar-app"];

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
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    optional: bool,
}

/// Runs the check against the real workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let json = util::cargo_output(root, &["metadata", "--format-version", "1", "--no-deps"])?;
    let mut found = violations(&json)?;
    found.extend(source_violations(root)?);
    let tree = util::cargo_output(
        root,
        &[
            "tree",
            "--package",
            "sorcar-ui-model",
            "--target",
            "all",
            "--all-features",
            "--edges",
            "normal,build,dev",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ],
    )?;
    found.extend(model_graph_violations(&tree));
    if found.is_empty() {
        println!(
            "layering: only {} depend on gpui; only sorcar-so has normal so-supervisor deps; \
             sorcar-ui-model is headless; no normal so-harness/so-testkit deps; \
             engine/dag free of so_core/so_supervisor",
            GPUI_ALLOWED.join(" and ")
        );
        Ok(())
    } else {
        Err(found.join("\n"))
    }
}

/// True for gpui and its family of crates (`gpui_platform`, `gpui-macros`, ...).
fn is_gpui(name: &str) -> bool {
    name == "gpui" || name.starts_with("gpui_") || name.starts_with("gpui-")
}

fn model_graph_violations(tree: &str) -> Vec<String> {
    tree.lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| is_gpui(name))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|name| format!("sorcar-ui-model has {name} in its build graph"))
        .collect()
}

/// Parses `cargo metadata --no-deps` JSON and lists direct gpui dependencies (any kind) of
/// workspace crates outside [`GPUI_ALLOWED`], normal `so-supervisor` dependencies outside
/// `sorcar-so` (QUAL-001), and normal non-optional `so-harness`/`so-testkit` dependencies (QUAL-031).
pub(crate) fn violations(metadata_json: &str) -> Result<Vec<String>, String> {
    let metadata: Metadata =
        serde_json::from_str(metadata_json).map_err(|e| format!("bad cargo metadata: {e}"))?;
    let mut out = Vec::new();
    for package in &metadata.packages {
        if package.name == "sorcar-ui-kit" {
            for dep in package
                .dependencies
                .iter()
                .filter(|dep| !is_gpui(&dep.name))
            {
                out.push(format!(
                    "sorcar-ui-kit depends on {}; its dependencies must be GPUI crates",
                    dep.name
                ));
            }
        }
        if !GPUI_ALLOWED.contains(&package.name.as_str()) {
            for dep in package.dependencies.iter().filter(|d| is_gpui(&d.name)) {
                out.push(format!(
                    "{} depends on {}; only {} may depend on gpui",
                    package.name,
                    dep.name,
                    GPUI_ALLOWED.join(" and ")
                ));
            }
        }
        if package.name != "sorcar-so"
            && package
                .dependencies
                .iter()
                .any(|d| d.name == "so-supervisor" && d.kind.is_none())
        {
            out.push(format!(
                "{} depends on so-supervisor as a normal dependency; only sorcar-so may do so",
                package.name
            ));
        }
        for dep in package.dependencies.iter().filter(|d| {
            matches!(d.name.as_str(), "so-harness" | "so-testkit")
                && d.kind.is_none()
                && !d.optional
        }) {
            out.push(format!(
                "{} depends on {} as a normal non-optional dependency \
                 (must be dev-dependency or optional)",
                package.name, dep.name
            ));
        }
    }
    Ok(out)
}

/// Checks `crates/sorcar-orchestration/src/{engine/,dag.rs,dag/}` for non-comment references to
/// `so_core` or `so_supervisor` (QUAL-031).
pub(crate) fn source_violations(root: &Path) -> Result<Vec<String>, String> {
    let orch_src = root.join("crates/sorcar-orchestration/src");
    let mut files = Vec::new();
    let engine_dir = orch_src.join("engine");
    if engine_dir.is_dir() {
        files.extend(scan::rust_files(&engine_dir)?);
    }
    let dag_file = orch_src.join("dag.rs");
    if dag_file.is_file() {
        files.push(dag_file);
    }
    let dag_dir = orch_src.join("dag");
    if dag_dir.is_dir() {
        files.extend(scan::rust_files(&dag_dir)?);
    }
    files.sort();

    let mut out = Vec::new();
    for path in files {
        let text = scan::read_to_string(&path)?;
        let rel = scan::rel_path(root, &path);
        for (line_no, ident) in find_forbidden_so_paths(&text) {
            out.push(format!(
                "{rel}:{line_no}: forbidden `{ident}` reference in orchestration engine/dag"
            ));
        }
    }
    Ok(out)
}

fn find_forbidden_so_paths(text: &str) -> Vec<(usize, &'static str)> {
    let mut out = Vec::new();
    let mut in_block_comment = false;
    for (idx, line) in text.lines().enumerate() {
        let code = strip_comments(line, &mut in_block_comment);
        for ident in ["so_core", "so_supervisor"] {
            if code.contains(ident) {
                out.push((idx + 1, ident));
            }
        }
    }
    out
}

fn strip_comments(line: &str, in_block_comment: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while !rest.is_empty() {
        if *in_block_comment {
            if let Some((_, after)) = rest.split_once("*/") {
                *in_block_comment = false;
                rest = after;
            } else {
                break;
            }
        } else {
            let line_comment = rest.find("//");
            let block_comment = rest.find("/*");
            match (line_comment, block_comment) {
                (Some(lc), Some(bc)) if lc < bc => {
                    out.push_str(&rest[..lc]);
                    break;
                }
                (Some(lc), None) => {
                    out.push_str(&rest[..lc]);
                    break;
                }
                (_, Some(bc)) => {
                    out.push_str(&rest[..bc]);
                    *in_block_comment = true;
                    rest = &rest[bc + 2..];
                }
                (None, None) => {
                    out.push_str(rest);
                    break;
                }
            }
        }
    }
    out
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
    fn qual_012_model_has_no_direct_or_transitive_gpui() {
        let json = metadata(&[
            ("sorcar-ui-model", &["gpui"]),
            ("sorcar-ui-kit", &["gpui", "sorcar-core"]),
        ]);
        let found = violations(&json).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("sorcar-ui-model depends on gpui"));
        assert!(found[1].contains("sorcar-ui-kit depends on sorcar-core"));
        assert!(model_graph_violations("sorcar-ui-model v0.1.0\nserde v1.0.0").is_empty());
        assert_eq!(
            model_graph_violations("sorcar-ui-model v0.1.0\nthird-party v0.1.0\ngpui v0.3.0"),
            ["sorcar-ui-model has gpui in its build graph"],
        );
    }

    #[test]
    fn gpui_family_names() {
        assert!(is_gpui("gpui"));
        assert!(is_gpui("gpui_platform"));
        assert!(is_gpui("gpui-macros"));
        assert!(!is_gpui("gpuix"));
    }

    #[test]
    fn qual_001_so_supervisor_normal_dep_outside_sorcar_so_fails() {
        let json = serde_json::json!({
            "packages": [
                {
                    "name": "sorcar-agents",
                    "dependencies": [{ "name": "so-supervisor", "kind": null, "optional": true }]
                },
                {
                    "name": "sorcar-so",
                    "dependencies": [{ "name": "so-supervisor", "kind": null }]
                }
            ]
        })
        .to_string();
        let found = violations(&json).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("sorcar-agents") && found[0].contains("so-supervisor"));
    }

    #[test]
    fn qual_001_so_supervisor_dev_dep_passes() {
        let json = serde_json::json!({
            "packages": [{
                "name": "sorcar-app",
                "dependencies": [
                    { "name": "so-supervisor", "kind": "dev" },
                    { "name": "so-supervisor", "kind": "build" }
                ]
            }]
        })
        .to_string();
        assert!(violations(&json).unwrap().is_empty());
    }

    #[test]
    fn qual_031_so_harness_as_normal_dep_fails() {
        let json = serde_json::json!({
            "packages": [{
                "name": "sorcar-core",
                "dependencies": [
                    { "name": "so-harness", "kind": null, "optional": false },
                    { "name": "so-testkit", "kind": null, "optional": false }
                ]
            }]
        })
        .to_string();
        let found = violations(&json).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("so-harness"));
        assert!(found[1].contains("so-testkit"));
    }

    #[test]
    fn qual_031_so_testkit_dev_dep_passes() {
        let json = serde_json::json!({
            "packages": [{
                "name": "sorcar-orchestration",
                "dependencies": [
                    { "name": "so-testkit", "kind": "dev", "optional": false },
                    { "name": "so-harness", "kind": null, "optional": true }
                ]
            }]
        })
        .to_string();
        assert!(violations(&json).unwrap().is_empty());
    }

    fn write_file(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn qual_031_engine_importing_so_core_fails() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/sorcar-orchestration/src/engine/mod.rs",
            "use so_core::RunId;\n",
        );
        write_file(
            dir.path(),
            "crates/sorcar-orchestration/src/dag.rs",
            "fn f() { let _ = so_supervisor::Client::new(); }\n",
        );
        let found = source_violations(dir.path()).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("dag.rs:1") && found[0].contains("so_supervisor"));
        assert!(found[1].contains("engine/mod.rs:1") && found[1].contains("so_core"));
    }

    #[test]
    fn qual_031_engine_without_so_paths_passes() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/sorcar-orchestration/src/engine/mod.rs",
            "// Never import so_core or so_supervisor here.\n/* so_core */\npub fn run() {}\n",
        );
        write_file(
            dir.path(),
            "crates/sorcar-orchestration/src/dag/plan.rs",
            "pub struct Plan;\n",
        );
        assert!(source_violations(dir.path()).unwrap().is_empty());
    }
}
