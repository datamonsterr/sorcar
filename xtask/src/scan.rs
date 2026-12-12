//! Shared filesystem walking and path helpers for source-scanning gate steps.

use std::path::{Component, Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};

/// Collects every `.rs` file under `dir`, skipping `target/` directories, sorted by path.
pub(crate) fn rust_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    source_files(dir, &["rs"])
}

/// Collects files with any of `extensions` under `dir`, skipping `target/`, sorted by path.
pub(crate) fn source_files(dir: &Path, extensions: &[&str]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    collect_files(dir, extensions, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_files(dir: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if file_type.is_dir() {
            if entry.file_name() != "target" {
                collect_files(&path, extensions, out)?;
            }
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| extensions.contains(&ext))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Returns `(crate_name, src_dir)` for every workspace crate under `root/crates` that has a `src/`
/// directory, sorted by crate name.
pub(crate) fn crate_src_dirs(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let crates_dir = root.join("crates");
    let entries = std::fs::read_dir(&crates_dir)
        .map_err(|e| format!("cannot read {}: {e}", crates_dir.display()))?;
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", crates_dir.display()))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if !file_type.is_dir() || entry.file_name() == "target" {
            continue;
        }
        let src = path.join("src");
        if src.is_dir() {
            let name = entry.file_name().to_string_lossy().into_owned();
            out.push((name, src));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// True when `path`'s file name is `tests.rs`, `tests_*.rs`, or `*_tests.rs`.
pub(crate) fn is_test_file_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name == "tests.rs"
        || (name.starts_with("tests_") && name.ends_with(".rs"))
        || name.ends_with("_tests.rs")
}

/// True when any normal path component of `path` equals `name`.
pub(crate) fn has_dir_component(path: &Path, name: &str) -> bool {
    path.components()
        .any(|c| matches!(c, Component::Normal(part) if part == name))
}

/// Formats `path` relative to `root` using forward slashes.
pub(crate) fn rel_path(root: &Path, path: &Path) -> String {
    let stripped = path.strip_prefix(root).unwrap_or(path);
    stripped.to_string_lossy().replace('\\', "/")
}

/// Reads `path` as UTF-8, contextualising any I/O error with the path.
pub(crate) fn read_to_string(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// Tokenizes Rust source so comments and literals cannot be mistaken for code.
pub(crate) fn rust_tokens(text: &str, rel: &str) -> Result<TokenStream, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let source = if text
        .strip_prefix("#!")
        .is_some_and(|rest| !rest.trim_start().starts_with('['))
    {
        text.find('\n').map_or("", |newline| &text[newline..])
    } else {
        text
    };
    source
        .parse()
        .map_err(|e| format!("cannot tokenize {rel}: {e}"))
}

/// True when the Rust token is the given punctuation character.
pub(crate) fn is_punct(token: &TokenTree, ch: char) -> bool {
    matches!(token, TokenTree::Punct(punct) if punct.as_char() == ch)
}
