//! QUAL-010 checks: strict workspace lints in `Cargo.toml` and `too-many-lines-threshold` in
//! `clippy.toml`.

/// Checks root `Cargo.toml` and `clippy.toml` for QUAL-010 lint requirements.
pub(crate) fn check(cargo_toml: &str, clippy_toml: &str) -> Vec<String> {
    let mut errors = Vec::new();
    check_workspace_lints(cargo_toml, &mut errors);
    check_clippy_toml(clippy_toml, &mut errors);
    errors
}

fn check_workspace_lints(cargo_toml: &str, errors: &mut Vec<String>) {
    let doc: toml::Table = match toml::from_str(cargo_toml) {
        Ok(t) => t,
        Err(e) => {
            errors.push(format!("Cargo.toml: invalid TOML: {e}"));
            return;
        }
    };
    let lints = doc
        .get("workspace")
        .and_then(toml::Value::as_table)
        .and_then(|w| w.get("lints"))
        .and_then(toml::Value::as_table);

    let rust = lints
        .and_then(|l| l.get("rust"))
        .and_then(toml::Value::as_table);
    if !is_deny(rust.and_then(|r| r.get("unreachable_pub"))) {
        errors.push(
            "Cargo.toml: [workspace.lints.rust] must set `unreachable_pub = \"deny\"`".into(),
        );
    }

    let clippy = lints
        .and_then(|l| l.get("clippy"))
        .and_then(toml::Value::as_table);
    for key in [
        "too_many_lines",
        "allow_attributes_without_reason",
        "allow_attributes",
    ] {
        if !is_deny(clippy.and_then(|c| c.get(key))) {
            errors.push(format!(
                "Cargo.toml: [workspace.lints.clippy] must set `{key}` to deny"
            ));
        }
    }
}

fn is_deny(value: Option<&toml::Value>) -> bool {
    match value {
        Some(toml::Value::String(s)) => s == "deny",
        Some(toml::Value::Table(t)) => t.get("level").and_then(toml::Value::as_str) == Some("deny"),
        _ => false,
    }
}

fn check_clippy_toml(clippy_toml: &str, errors: &mut Vec<String>) {
    let doc: toml::Table = match toml::from_str(clippy_toml) {
        Ok(t) => t,
        Err(e) => {
            errors.push(format!("clippy.toml: invalid TOML: {e}"));
            return;
        }
    };
    let threshold = doc
        .get("too-many-lines-threshold")
        .and_then(toml::Value::as_integer);
    if threshold != Some(100) {
        errors.push("clippy.toml: must set `too-many-lines-threshold = 100`".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD_CARGO: &str = r#"
[workspace.lints.rust]
unreachable_pub = "deny"

[workspace.lints.clippy]
too_many_lines = "deny"
allow_attributes_without_reason = { level = "deny", priority = 1 }
allow_attributes = "deny"
"#;

    const GOOD_CLIPPY: &str = "too-many-lines-threshold = 100\n";

    #[test]
    fn qual_010_manifest_requires_strict_lints() {
        assert!(check(GOOD_CARGO, GOOD_CLIPPY).is_empty());

        let missing_rust = GOOD_CARGO.replace("unreachable_pub = \"deny\"", "");
        let errs = check(&missing_rust, GOOD_CLIPPY);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("unreachable_pub"));

        let missing_clippy = GOOD_CARGO
            .replace("too_many_lines = \"deny\"", "")
            .replace("allow_attributes = \"deny\"", "");
        let errs = check(&missing_clippy, GOOD_CLIPPY);
        assert_eq!(errs.len(), 2, "{errs:?}");
        assert!(errs.iter().any(|e| e.contains("too_many_lines")));
        assert!(errs.iter().any(|e| e.contains("allow_attributes")));
    }

    #[test]
    fn qual_010_manifest_requires_too_many_lines_threshold() {
        assert!(check(GOOD_CARGO, GOOD_CLIPPY).is_empty());

        let wrong_threshold = "too-many-lines-threshold = 150\n";
        let errs = check(GOOD_CARGO, wrong_threshold);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("too-many-lines-threshold"));

        let missing_threshold = "";
        let errs = check(GOOD_CARGO, missing_threshold);
        assert_eq!(errs.len(), 1, "{errs:?}");
    }
}
