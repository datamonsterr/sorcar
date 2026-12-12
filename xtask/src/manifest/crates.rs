//! QUAL-011 checks: uniform crate manifests (`edition.workspace = true`, `[lints] workspace = true`,
//! workspace dependencies, and `test-support` feature naming).

use std::collections::BTreeSet;

use super::MemberManifest;
use crate::allowlist::Violation;

/// Checks all member manifests against root `Cargo.toml` for QUAL-011 violations.
pub(crate) fn check(root_cargo_toml: &str, members: &[MemberManifest<'_>]) -> Vec<Violation> {
    let mut violations = Vec::new();
    let root_doc: toml::Table = match toml::from_str(root_cargo_toml) {
        Ok(t) => t,
        Err(e) => {
            violations.push(Violation::new(
                "Cargo.toml parse",
                format!("Cargo.toml: invalid TOML: {e}"),
            ));
            return violations;
        }
    };

    let workspace_deps = workspace_dep_names(&root_doc);
    let parsed_members = parse_members(members, &mut violations);
    let member_names: BTreeSet<String> = parsed_members
        .iter()
        .filter_map(|(_, doc)| {
            doc.get("package")
                .and_then(toml::Value::as_table)
                .and_then(|p| p.get("name"))
                .and_then(toml::Value::as_str)
                .map(str::to_string)
        })
        .collect();

    let mut seen_keys = BTreeSet::new();
    for (path, doc) in &parsed_members {
        check_member(
            path,
            doc,
            &member_names,
            &workspace_deps,
            &mut seen_keys,
            &mut violations,
        );
    }
    violations
}

fn workspace_dep_names(root_doc: &toml::Table) -> BTreeSet<String> {
    root_doc
        .get("workspace")
        .and_then(toml::Value::as_table)
        .and_then(|w| w.get("dependencies"))
        .and_then(toml::Value::as_table)
        .map(|deps| deps.keys().cloned().collect())
        .unwrap_or_default()
}

fn parse_members<'a>(
    members: &[MemberManifest<'a>],
    violations: &mut Vec<Violation>,
) -> Vec<(&'a str, toml::Table)> {
    let mut out = Vec::new();
    for m in members {
        match toml::from_str::<toml::Table>(m.text) {
            Ok(doc) => out.push((m.path, doc)),
            Err(e) => violations.push(Violation::new(
                format!("{} parse", m.path),
                format!("{}: invalid TOML: {e}", m.path),
            )),
        }
    }
    out
}

fn push_unique(
    seen_keys: &mut BTreeSet<String>,
    violations: &mut Vec<Violation>,
    key: String,
    detail: String,
) {
    if seen_keys.insert(key.clone()) {
        violations.push(Violation::new(key, detail));
    }
}

fn check_member(
    path: &str,
    doc: &toml::Table,
    member_names: &BTreeSet<String>,
    workspace_deps: &BTreeSet<String>,
    seen_keys: &mut BTreeSet<String>,
    violations: &mut Vec<Violation>,
) {
    let edition_ok = doc
        .get("package")
        .and_then(toml::Value::as_table)
        .and_then(|p| p.get("edition"))
        .and_then(toml::Value::as_table)
        .and_then(|e| e.get("workspace"))
        .and_then(toml::Value::as_bool)
        == Some(true);
    if !edition_ok {
        push_unique(
            seen_keys,
            violations,
            format!("{path} edition"),
            format!("{path}: missing `edition.workspace = true`"),
        );
    }

    let lints_ok = doc
        .get("lints")
        .and_then(toml::Value::as_table)
        .and_then(|l| l.get("workspace"))
        .and_then(toml::Value::as_bool)
        == Some(true);
    if !lints_ok {
        push_unique(
            seen_keys,
            violations,
            format!("{path} lints"),
            format!("{path}: missing `[lints] workspace = true`"),
        );
    }

    check_features(path, doc, seen_keys, violations);
    check_all_dep_tables(
        path,
        doc,
        member_names,
        workspace_deps,
        seen_keys,
        violations,
    );
}

fn check_features(
    path: &str,
    doc: &toml::Table,
    seen_keys: &mut BTreeSet<String>,
    violations: &mut Vec<Violation>,
) {
    let Some(features) = doc.get("features").and_then(toml::Value::as_table) else {
        return;
    };
    for feat in features.keys() {
        if feat.starts_with("test") && feat != "test-support" {
            push_unique(
                seen_keys,
                violations,
                format!("{path} feature {feat}"),
                format!(
                    "{path}: feature `{feat}` starts with `test`; only `test-support` is allowed"
                ),
            );
        }
    }
}

fn check_all_dep_tables(
    path: &str,
    doc: &toml::Table,
    member_names: &BTreeSet<String>,
    workspace_deps: &BTreeSet<String>,
    seen_keys: &mut BTreeSet<String>,
    violations: &mut Vec<Violation>,
) {
    let sections = ["dependencies", "dev-dependencies", "build-dependencies"];
    for section in sections {
        if let Some(table) = doc.get(section).and_then(toml::Value::as_table) {
            check_dep_table(
                path,
                table,
                member_names,
                workspace_deps,
                seen_keys,
                violations,
            );
        }
    }
    if let Some(targets) = doc.get("target").and_then(toml::Value::as_table) {
        for target_val in targets.values() {
            let Some(target_table) = target_val.as_table() else {
                continue;
            };
            for section in sections {
                if let Some(table) = target_table.get(section).and_then(toml::Value::as_table) {
                    check_dep_table(
                        path,
                        table,
                        member_names,
                        workspace_deps,
                        seen_keys,
                        violations,
                    );
                }
            }
        }
    }
}

fn check_dep_table(
    path: &str,
    table: &toml::Table,
    member_names: &BTreeSet<String>,
    workspace_deps: &BTreeSet<String>,
    seen_keys: &mut BTreeSet<String>,
    violations: &mut Vec<Violation>,
) {
    for (dep_key, dep_val) in table {
        let pkg_name = dep_val
            .as_table()
            .and_then(|t| t.get("package"))
            .and_then(toml::Value::as_str)
            .unwrap_or(dep_key.as_str());
        if !member_names.contains(pkg_name) && !workspace_deps.contains(pkg_name) {
            continue;
        }
        let is_workspace = dep_val
            .as_table()
            .and_then(|t| t.get("workspace"))
            .and_then(toml::Value::as_bool)
            == Some(true);
        if is_workspace {
            continue;
        }
        let is_path = dep_val.as_table().is_some_and(|t| t.contains_key("path"));
        let (rule, reason) = if is_path {
            (
                "path-dep",
                "uses `path = ...` instead of `workspace = true`",
            )
        } else {
            ("not-workspace", "must use `workspace = true`")
        };
        push_unique(
            seen_keys,
            violations,
            format!("{path} {rule} {dep_key}"),
            format!("{path}: dependency `{dep_key}` {reason}"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::allowlist::Allowlist;

    const ROOT_CARGO: &str = r#"
[workspace.dependencies]
serde = "1"
sorcar-core = { path = "crates/sorcar-core" }
"#;

    const GOOD_MEMBER: &str = r#"
[package]
name = "sorcar-ui"
edition.workspace = true

[lints]
workspace = true

[features]
test-support = []

[dependencies]
sorcar-core.workspace = true
serde = { workspace = true, features = ["derive"] }
"#;

    const CORE_MEMBER: &str = r#"
[package]
name = "sorcar-core"
edition.workspace = true

[lints]
workspace = true
"#;

    #[test]
    fn qual_011_path_dep_on_workspace_crate_fails() {
        let good = [
            MemberManifest {
                path: "crates/sorcar-core/Cargo.toml",
                text: CORE_MEMBER,
            },
            MemberManifest {
                path: "crates/sorcar-ui/Cargo.toml",
                text: GOOD_MEMBER,
            },
        ];
        assert!(check(ROOT_CARGO, &good).is_empty());

        let bad_ui = GOOD_MEMBER.replace(
            "sorcar-core.workspace = true",
            "sorcar-core = { path = \"../sorcar-core\" }",
        );
        let bad = [
            good[0],
            MemberManifest {
                path: "crates/sorcar-ui/Cargo.toml",
                text: &bad_ui,
            },
        ];
        let v = check(ROOT_CARGO, &bad);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].key, "crates/sorcar-ui/Cargo.toml path-dep sorcar-core");
    }

    #[test]
    fn qual_011_workspace_dep_without_workspace_true_fails() {
        let good = [MemberManifest {
            path: "crates/sorcar-ui/Cargo.toml",
            text: GOOD_MEMBER,
        }];
        assert!(check(ROOT_CARGO, &good).is_empty());

        let bad_ui = GOOD_MEMBER.replace(
            "serde = { workspace = true, features = [\"derive\"] }",
            "serde = \"1\"",
        );
        let bad = [MemberManifest {
            path: "crates/sorcar-ui/Cargo.toml",
            text: &bad_ui,
        }];
        let v = check(ROOT_CARGO, &bad);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].key, "crates/sorcar-ui/Cargo.toml not-workspace serde");
    }

    #[test]
    fn qual_011_test_feature_must_be_test_support() {
        let good = [MemberManifest {
            path: "crates/sorcar-ui/Cargo.toml",
            text: GOOD_MEMBER,
        }];
        assert!(check(ROOT_CARGO, &good).is_empty());

        let bad_ui = GOOD_MEMBER.replace("test-support = []", "test-fake = []");
        let bad = [MemberManifest {
            path: "crates/sorcar-ui/Cargo.toml",
            text: &bad_ui,
        }];
        let v = check(ROOT_CARGO, &bad);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].key, "crates/sorcar-ui/Cargo.toml feature test-fake");
    }

    #[test]
    fn qual_011_crate_must_inherit_edition_and_lints() {
        let good = [MemberManifest {
            path: "crates/sorcar-core/Cargo.toml",
            text: CORE_MEMBER,
        }];
        assert!(check(ROOT_CARGO, &good).is_empty());

        let no_edition = CORE_MEMBER.replace("edition.workspace = true", "edition = \"2024\"");
        let v = check(
            ROOT_CARGO,
            &[MemberManifest {
                path: "crates/sorcar-core/Cargo.toml",
                text: &no_edition,
            }],
        );
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].key, "crates/sorcar-core/Cargo.toml edition");

        let no_lints = CORE_MEMBER.replace("[lints]\nworkspace = true", "");
        let v = check(
            ROOT_CARGO,
            &[MemberManifest {
                path: "crates/sorcar-core/Cargo.toml",
                text: &no_lints,
            }],
        );
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].key, "crates/sorcar-core/Cargo.toml lints");
    }

    #[test]
    fn qual_011_stale_allowlist_entry_fails() {
        let list = Allowlist::parse(
            "xtask/allow/manifest.txt",
            "crates/sorcar-ui/Cargo.toml feature test-fake\n",
        )
        .unwrap();
        let passing = check(
            ROOT_CARGO,
            &[MemberManifest {
                path: "crates/sorcar-ui/Cargo.toml",
                text: GOOD_MEMBER,
            }],
        );
        let err = list.check("manifest", &passing).unwrap_err();
        assert!(err.contains("stale entry"), "{err}");
    }
}
