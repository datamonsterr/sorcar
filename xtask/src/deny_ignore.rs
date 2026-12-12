//! Test-only check that `deny.toml` `[advisories] ignore` comments claiming a crate
//! reaches us "only through" another dependency match direct dependencies in workspace
//! `Cargo.toml` manifests (QUAL-013).

use std::collections::BTreeSet;
use std::path::Path;

/// Parses `[advisories] ignore` entries from `deny.toml` along with the `#` comment lines
/// immediately above each entry.
pub(crate) fn parse_ignore_entries(deny_toml: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut in_advisories = false;
    let mut in_ignore = false;
    let mut comment_lines: Vec<String> = Vec::new();

    for raw_line in deny_toml.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') && !in_ignore {
            in_advisories = line == "[advisories]";
            comment_lines.clear();
            continue;
        }
        if !in_advisories {
            continue;
        }
        if !in_ignore {
            if let Some(rest) = strip_ignore_start(line) {
                in_ignore = true;
                process_ignore_line(rest, &mut comment_lines, &mut entries, &mut in_ignore);
            }
            continue;
        }
        process_ignore_line(line, &mut comment_lines, &mut entries, &mut in_ignore);
    }

    entries
}

fn strip_ignore_start(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("ignore")?.trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    rest.strip_prefix('[')
}

fn process_ignore_line(
    line: &str,
    comment_lines: &mut Vec<String>,
    entries: &mut Vec<(String, String)>,
    in_ignore: &mut bool,
) {
    if let Some(comment) = line.strip_prefix('#') {
        comment_lines.push(comment.trim().to_string());
        return;
    }
    if line.is_empty() {
        return;
    }
    if let Some(id) = extract_quoted_string(line) {
        entries.push((id, comment_lines.join(" ")));
        comment_lines.clear();
    }
    if line.contains(']') {
        *in_ignore = false;
        comment_lines.clear();
    }
}

fn extract_quoted_string(line: &str) -> Option<String> {
    let quote = if line.contains('"') { '"' } else { '\'' };
    let (_, after) = line.split_once(quote)?;
    let (value, _) = after.split_once(quote)?;
    Some(value.to_string())
}

/// If `comment` claims a crate reaches us "only through" another dependency, returns that
/// crate's name (the first token in the comment).
fn claimed_only_through_crate(comment: &str) -> Option<String> {
    if !comment.to_ascii_lowercase().contains("only through") {
        return None;
    }
    comment
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | ',' | ':' | '(' | ')'))
        .find(|tok| !tok.is_empty())
        .map(str::to_string)
}

/// Collects direct dependency crate names from a `Cargo.toml` manifest.
fn direct_deps(manifest_toml: &str) -> Result<BTreeSet<String>, String> {
    let value: toml::Value =
        toml::from_str(manifest_toml).map_err(|e| format!("invalid Cargo.toml: {e}"))?;
    let mut deps = BTreeSet::new();
    let Some(table) = value.as_table() else {
        return Ok(deps);
    };
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        collect_dep_table(table.get(key), &mut deps);
    }
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for target_val in targets.values() {
            if let Some(target_table) = target_val.as_table() {
                for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
                    collect_dep_table(target_table.get(key), &mut deps);
                }
            }
        }
    }
    Ok(deps)
}

fn collect_dep_table(val: Option<&toml::Value>, deps: &mut BTreeSet<String>) {
    let Some(table) = val.and_then(toml::Value::as_table) else {
        return;
    };
    for (name, spec) in table {
        deps.insert(name.clone());
        if let Some(pkg) = spec
            .as_table()
            .and_then(|t| t.get("package"))
            .and_then(toml::Value::as_str)
        {
            deps.insert(pkg.to_string());
        }
    }
}

/// Checks that no `only through` claim in `deny.toml` `[advisories] ignore` is contradicted
/// by a direct dependency in `manifests` (`(path, toml_text)`).
pub(crate) fn check_deny_ignore(deny_toml: &str, manifests: &[(&str, &str)]) -> Result<(), String> {
    let entries = parse_ignore_entries(deny_toml);
    let parsed_manifests: Vec<(&str, BTreeSet<String>)> = manifests
        .iter()
        .map(|(path, text)| Ok((*path, direct_deps(text)?)))
        .collect::<Result<Vec<_>, String>>()?;

    let mut errors = Vec::new();
    for (advisory, comment) in entries {
        let Some(krate) = claimed_only_through_crate(&comment) else {
            continue;
        };
        for (path, deps) in &parsed_manifests {
            if deps.contains(&krate) {
                errors.push(format!(
                    "{path} depends directly on `{krate}`, contradicting deny.toml {advisory} \
                     comment: {comment}"
                ));
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn load_workspace_manifests(root: &Path) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let xtask_manifest = root.join("xtask/Cargo.toml");
    out.push((
        "xtask/Cargo.toml".to_string(),
        crate::scan::read_to_string(&xtask_manifest)?,
    ));

    let crates_dir = root.join("crates");
    let entries = std::fs::read_dir(&crates_dir)
        .map_err(|e| format!("cannot read {}: {e}", crates_dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", crates_dir.display()))?;
        let manifest = entry.path().join("Cargo.toml");
        if manifest.is_file() {
            let rel = crate::scan::rel_path(root, &manifest);
            out.push((rel, crate::scan::read_to_string(&manifest)?));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qual_013_only_through_claim_with_direct_dep_fails() {
        let deny = r#"
[advisories]
ignore = [
  # foo unmaintained; reaches us ONLY THROUGH bar; remove when bar updates.
  "RUSTSEC-2026-0001",
]
"#;
        let clean = "[package]\nname = \"a\"\n[dependencies]\nbar = \"1\"\n";
        assert!(check_deny_ignore(deny, &[("crates/a/Cargo.toml", clean)]).is_ok());

        let direct = "[package]\nname = \"a\"\n[dependencies]\nfoo = \"0.4\"\n";
        let err = check_deny_ignore(deny, &[("crates/a/Cargo.toml", direct)]).unwrap_err();
        assert!(err.contains("crates/a/Cargo.toml"), "{err}");
        assert!(err.contains("foo"), "{err}");
    }

    #[test]
    fn qual_013_deny_ignore_comments_match_direct_deps() {
        let root = crate::workspace_root();
        let deny = crate::scan::read_to_string(&root.join("deny.toml")).unwrap();
        let manifests = load_workspace_manifests(&root).unwrap();
        let refs: Vec<(&str, &str)> = manifests
            .iter()
            .map(|(p, c)| (p.as_str(), c.as_str()))
            .collect();
        check_deny_ignore(&deny, &refs).unwrap();
    }
}
