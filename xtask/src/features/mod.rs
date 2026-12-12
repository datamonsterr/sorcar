//! `cargo xtask features`: the feature catalogue in `features/*.toml` and its test ratchet.
//!
//! A feature with `status = "done"` needs a test whose name starts with its lowercase ID
//! (`WS-001` -> `ws_001_`). A test named like a feature ID that is not in the catalogue is an
//! orphan. Ignored tests are not allowed anywhere. Planned features are only counted.

mod check;
mod report;
mod schema;

use std::path::Path;

use check::{evaluate, parse_test_list};
use schema::{Feature, parse_all};

use crate::util;

/// Runs the check against the real workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let features = load_dir(&root.join("features"))?;
    let tests = list_tests(root, false)?;
    let ignored = list_tests(root, true)?;
    let outcome = evaluate(&features, &tests, &ignored);
    println!("{}", report::render(&features, &outcome));
    outcome.verdict()
}

/// Parses and validates every `*.toml` file in `dir`, in file-name order.
pub(crate) fn load_dir(dir: &Path) -> Result<Vec<Feature>, String> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();
    let mut sources = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| format!("features/{}", n.to_string_lossy()),
        );
        sources.push((name, text));
    }
    parse_all(&sources)
}

/// Lists workspace test names (all targets, no doctests). `ignored` lists only ignored tests.
fn list_tests(root: &Path, ignored: bool) -> Result<Vec<String>, String> {
    let mut args = vec![
        "test",
        "--workspace",
        "--all-targets",
        "--locked",
        "--quiet",
        "--",
    ];
    args.extend(["--list", "--format", "terse"]);
    if ignored {
        args.push("--ignored");
    }
    Ok(parse_test_list(&util::cargo_output(root, &args)?))
}

#[cfg(test)]
mod tests {
    use super::schema::Status;
    use super::*;

    #[test]
    fn the_real_catalogue_parses_under_the_strict_schema() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../features");
        let features = load_dir(&dir).unwrap();
        let boot = features.iter().find(|f| f.id == "BOOT-001").unwrap();
        assert_eq!(boot.status, Status::Done);
        assert!(features.len() > 1);
    }
}
