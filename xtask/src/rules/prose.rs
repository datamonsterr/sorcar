//! Prose rule scan and `<!-- not a rule -->` coverage checks for `cargo xtask rules` (QUAL-030).

use std::path::Path;

use crate::scan;

const NOT_A_RULE_MARKER: &str = "<!-- not a rule -->";
const MAX_LINE_PREVIEW_CHARS: usize = 100;

/// Returns the repo-relative paths of all prose files subject to `rules` checking:
/// `README.md`, `CONTEXT.md`, `docs/adr/*.md`, and `crates/*/DESIGN.md`.
pub(super) fn prose_files(root: &Path) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    for fixed in ["README.md", "CONTEXT.md"] {
        if root.join(fixed).is_file() {
            files.push(fixed.to_string());
        }
    }
    collect_adr_files(root, &mut files)?;
    collect_crate_design_files(root, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_adr_files(root: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let dir = root.join("docs/adr");
    if !dir.is_dir() {
        return Ok(());
    }
    let entries =
        std::fs::read_dir(&dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = entry.path();
        if path.is_file() && path.extension().is_some_and(|e| e == "md") {
            out.push(scan::rel_path(root, &path));
        }
    }
    Ok(())
}

fn collect_crate_design_files(root: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let crates_dir = root.join("crates");
    if !crates_dir.is_dir() {
        return Ok(());
    }
    let entries = std::fs::read_dir(&crates_dir)
        .map_err(|e| format!("cannot read {}: {e}", crates_dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", crates_dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            let design = path.join("DESIGN.md");
            if design.is_file() {
                out.push(scan::rel_path(root, &design));
            }
        }
    }
    Ok(())
}

/// True when `line` matches (case-insensitive) a whole word `must`, `never`, `only`, or `always`,
/// or the word `no` followed later on the same line by the word `may`.
pub(super) fn is_rule_like(line: &str) -> bool {
    let words: Vec<String> = line
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if words
        .iter()
        .any(|w| matches!(w.as_str(), "must" | "never" | "only" | "always"))
    {
        return true;
    }
    if let Some(pos) = words.iter().position(|w| w == "no") {
        return words[pos + 1..].iter().any(|w| w == "may");
    }
    false
}

/// Scans one prose file's `text` and returns an error string for every uncovered rule-like line.
pub(super) fn scan_prose_file(rel: &str, text: &str, quotes: &[&str]) -> Vec<String> {
    let mut errors = Vec::new();
    let mut in_code_block = false;
    let mut paragraph_not_a_rule = false;

    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_block = !in_code_block;
            paragraph_not_a_rule = false;
            continue;
        }
        if in_code_block {
            continue;
        }
        if trimmed.is_empty() {
            paragraph_not_a_rule = false;
            continue;
        }
        if trimmed == NOT_A_RULE_MARKER {
            paragraph_not_a_rule = true;
            continue;
        }
        if !is_rule_like(line) {
            continue;
        }
        let covered = paragraph_not_a_rule
            || line.contains(NOT_A_RULE_MARKER)
            || quotes.iter().any(|q| line.contains(q));
        if !covered {
            let preview: String = trimmed.chars().take(MAX_LINE_PREVIEW_CHARS).collect();
            errors.push(format!(
                "{rel}:{}: rule-like prose without a docs/rules.toml entry or \
                 <!-- not a rule --> marker: {preview}",
                idx + 1
            ));
        }
    }
    errors
}
