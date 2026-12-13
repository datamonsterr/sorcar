//! QUAL-031 manifest checks: exact toolchain channel, edition 2024, pinned `so-*` git rev,
//! sccache config, and `[profile.dev.package."*"] debug = false`.

use std::collections::BTreeSet;

use super::MemberManifest;

/// Checks `rust-toolchain.toml`, root `Cargo.toml`, `.cargo/config.toml`, and member `edition`
/// overrides for QUAL-031 compliance.
pub(crate) fn check(
    rust_toolchain: &str,
    root_cargo_toml: &str,
    cargo_config: &str,
    members: &[MemberManifest<'_>],
) -> Vec<String> {
    let mut errors = Vec::new();
    check_toolchain(rust_toolchain, &mut errors);
    check_root_cargo(root_cargo_toml, &mut errors);
    check_cargo_config(cargo_config, &mut errors);
    check_member_editions(members, &mut errors);
    errors
}

fn check_toolchain(rust_toolchain: &str, errors: &mut Vec<String>) {
    let doc: toml::Table = match toml::from_str(rust_toolchain) {
        Ok(t) => t,
        Err(e) => {
            errors.push(format!("rust-toolchain.toml: invalid TOML: {e}"));
            return;
        }
    };
    let channel = doc
        .get("toolchain")
        .and_then(toml::Value::as_table)
        .and_then(|t| t.get("channel"))
        .and_then(toml::Value::as_str);
    match channel {
        Some(c) if is_exact_semver(c) => {}
        Some(c) => errors.push(format!(
            "rust-toolchain.toml: channel `{c}` must be an exact X.Y.Z version"
        )),
        None => errors.push("rust-toolchain.toml: missing [toolchain] channel".into()),
    }
}

fn is_exact_semver(s: &str) -> bool {
    let mut parts = s.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return false;
    };
    let Some(patch) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    [major, minor, patch]
        .iter()
        .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn check_root_cargo(root_cargo_toml: &str, errors: &mut Vec<String>) {
    let doc: toml::Table = match toml::from_str(root_cargo_toml) {
        Ok(t) => t,
        Err(e) => {
            errors.push(format!("Cargo.toml: invalid TOML: {e}"));
            return;
        }
    };
    let edition = doc
        .get("workspace")
        .and_then(toml::Value::as_table)
        .and_then(|w| w.get("package"))
        .and_then(toml::Value::as_table)
        .and_then(|p| p.get("edition"))
        .and_then(toml::Value::as_str);
    if edition != Some("2024") {
        errors.push("Cargo.toml: [workspace.package] edition must be \"2024\"".into());
    }

    check_so_deps(&doc, errors);
    check_dev_package_debug(&doc, errors);
}

fn check_so_deps(doc: &toml::Table, errors: &mut Vec<String>) {
    let Some(deps) = doc
        .get("workspace")
        .and_then(toml::Value::as_table)
        .and_then(|w| w.get("dependencies"))
        .and_then(toml::Value::as_table)
    else {
        return;
    };
    let mut revs = BTreeSet::new();
    for (name, val) in deps {
        if !name.starts_with("so-") {
            continue;
        }
        let Some(table) = val.as_table() else {
            continue;
        };
        if !table.contains_key("git") {
            continue;
        }
        match table.get("rev").and_then(toml::Value::as_str) {
            Some(rev) if is_sha40(rev) => {
                revs.insert(rev.to_string());
            }
            Some(rev) => errors.push(format!(
                "Cargo.toml: [workspace.dependencies].{name} rev `{rev}` must be 40 hex chars"
            )),
            None => errors.push(format!(
                "Cargo.toml: [workspace.dependencies].{name} git dependency must pin `rev`"
            )),
        }
    }
    if revs.len() > 1 {
        let joined: Vec<&str> = revs.iter().map(String::as_str).collect();
        errors.push(format!(
            "Cargo.toml: so-* git dependencies must share one rev, found: {}",
            joined.join(", ")
        ));
    }
}

fn is_sha40(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn check_dev_package_debug(doc: &toml::Table, errors: &mut Vec<String>) {
    let debug = doc
        .get("profile")
        .and_then(toml::Value::as_table)
        .and_then(|p| p.get("dev"))
        .and_then(toml::Value::as_table)
        .and_then(|d| d.get("package"))
        .and_then(toml::Value::as_table)
        .and_then(|pkg| pkg.get("*"))
        .and_then(toml::Value::as_table)
        .and_then(|star| star.get("debug"))
        .and_then(toml::Value::as_bool);
    if debug != Some(false) {
        errors.push("Cargo.toml: [profile.dev.package.\"*\"] must set `debug = false`".into());
    }
}

fn check_cargo_config(cargo_config: &str, errors: &mut Vec<String>) {
    let doc: toml::Table = match toml::from_str(cargo_config) {
        Ok(t) => t,
        Err(e) => {
            errors.push(format!(".cargo/config.toml: invalid TOML: {e}"));
            return;
        }
    };
    let wrapper = doc
        .get("build")
        .and_then(toml::Value::as_table)
        .and_then(|b| b.get("rustc-wrapper"))
        .and_then(toml::Value::as_str);
    if wrapper != Some("sccache") {
        errors.push(".cargo/config.toml: [build] must set `rustc-wrapper = \"sccache\"`".into());
    }
    let has_basedirs = doc
        .get("env")
        .and_then(toml::Value::as_table)
        .is_some_and(|e| e.contains_key("SCCACHE_BASEDIRS"));
    if !has_basedirs {
        errors.push(".cargo/config.toml: [env] must set `SCCACHE_BASEDIRS`".into());
    }
}

fn check_member_editions(members: &[MemberManifest<'_>], errors: &mut Vec<String>) {
    for m in members {
        let Ok(doc) = toml::from_str::<toml::Table>(m.text) else {
            continue;
        };
        let Some(edition) = doc
            .get("package")
            .and_then(toml::Value::as_table)
            .and_then(|p| p.get("edition"))
        else {
            continue;
        };
        let is_workspace = edition
            .as_table()
            .and_then(|t| t.get("workspace"))
            .and_then(toml::Value::as_bool)
            == Some(true);
        if !is_workspace {
            errors.push(format!(
                "{}: must not set its own `edition`; use `edition.workspace = true`",
                m.path
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD_TOOLCHAIN: &str = "[toolchain]\nchannel = \"1.100.0\"\n";

    const GOOD_ROOT: &str = r#"
[workspace.package]
edition = "2024"

[workspace.dependencies]
so-core = { git = "https://github.com/datamonsterr/so", rev = "33fd2dbbdc93297b42f90f68d6266349d95c30fd" }
so-supervisor = { git = "https://github.com/datamonsterr/so", rev = "33fd2dbbdc93297b42f90f68d6266349d95c30fd" }

[profile.dev.package."*"]
debug = false
"#;

    const GOOD_CONFIG: &str = r#"
[build]
rustc-wrapper = "sccache"

[env]
SCCACHE_BASEDIRS = { value = "", relative = true }
"#;

    const GOOD_MEMBER: &str = "[package]\nname = \"a\"\nedition.workspace = true\n";

    #[test]
    fn qual_031_toolchain_must_be_exact() {
        let members = [MemberManifest {
            path: "crates/a/Cargo.toml",
            text: GOOD_MEMBER,
        }];
        assert!(check(GOOD_TOOLCHAIN, GOOD_ROOT, GOOD_CONFIG, &members).is_empty());

        for bad in [
            "[toolchain]\nchannel = \"stable\"\n",
            "[toolchain]\nchannel = \"1.100\"\n",
        ] {
            let errs = check(bad, GOOD_ROOT, GOOD_CONFIG, &members);
            assert_eq!(errs.len(), 1, "{errs:?}");
            assert!(errs[0].contains("X.Y.Z"), "{errs:?}");
        }
    }

    #[test]
    fn qual_031_edition_must_be_2024() {
        let members = [MemberManifest {
            path: "crates/a/Cargo.toml",
            text: GOOD_MEMBER,
        }];
        assert!(check(GOOD_TOOLCHAIN, GOOD_ROOT, GOOD_CONFIG, &members).is_empty());

        let bad_root = GOOD_ROOT.replace("edition = \"2024\"", "edition = \"2021\"");
        let errs = check(GOOD_TOOLCHAIN, &bad_root, GOOD_CONFIG, &members);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("2024"), "{errs:?}");

        let bad_member = "[package]\nname = \"a\"\nedition = \"2024\"\n";
        let errs = check(
            GOOD_TOOLCHAIN,
            GOOD_ROOT,
            GOOD_CONFIG,
            &[MemberManifest {
                path: "crates/a/Cargo.toml",
                text: bad_member,
            }],
        );
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("edition.workspace = true"), "{errs:?}");
    }

    #[test]
    fn qual_031_so_deps_pinned_to_one_rev() {
        let members = [MemberManifest {
            path: "crates/a/Cargo.toml",
            text: GOOD_MEMBER,
        }];
        assert!(check(GOOD_TOOLCHAIN, GOOD_ROOT, GOOD_CONFIG, &members).is_empty());

        let unpinned = GOOD_ROOT.replace(
            ", rev = \"33fd2dbbdc93297b42f90f68d6266349d95c30fd\" }",
            " }",
        );
        let errs = check(GOOD_TOOLCHAIN, &unpinned, GOOD_CONFIG, &members);
        assert_eq!(errs.len(), 2, "{errs:?}");

        let mismatched = GOOD_ROOT.replacen(
            "33fd2dbbdc93297b42f90f68d6266349d95c30fd",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            1,
        );
        let errs = check(GOOD_TOOLCHAIN, &mismatched, GOOD_CONFIG, &members);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("share one rev"), "{errs:?}");
    }

    #[test]
    fn qual_031_sccache_and_dep_debug_info() {
        let members = [MemberManifest {
            path: "crates/a/Cargo.toml",
            text: GOOD_MEMBER,
        }];
        assert!(check(GOOD_TOOLCHAIN, GOOD_ROOT, GOOD_CONFIG, &members).is_empty());

        let no_sccache = GOOD_CONFIG.replace("rustc-wrapper = \"sccache\"", "");
        let errs = check(GOOD_TOOLCHAIN, GOOD_ROOT, &no_sccache, &members);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("sccache"), "{errs:?}");

        let no_basedirs =
            GOOD_CONFIG.replace("SCCACHE_BASEDIRS = { value = \"\", relative = true }", "");
        let errs = check(GOOD_TOOLCHAIN, GOOD_ROOT, &no_basedirs, &members);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("SCCACHE_BASEDIRS"), "{errs:?}");

        let debug_true = GOOD_ROOT.replace("debug = false", "debug = true");
        let errs = check(GOOD_TOOLCHAIN, &debug_true, GOOD_CONFIG, &members);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("debug = false"), "{errs:?}");
    }
}
