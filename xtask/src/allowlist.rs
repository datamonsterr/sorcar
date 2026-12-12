//! Shrink-only allowlists under `xtask/allow/`.
//!
//! A check that lands with existing violations lists them in `xtask/allow/<name>.txt`, one key
//! per line (`#` starts a comment, blank lines are ignored). The check then fails on a
//! violation whose key is not listed (new) and on a listed key that no violation matches any
//! more (stale), so the list can only shrink.

use std::collections::BTreeSet;
use std::path::Path;

/// One violation found by a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Violation {
    /// The stable key an allowlist entry matches, e.g. `ErrorCode` or `crates/sorcar-core/src/lib.rs`.
    /// Keys carry no line numbers, so unrelated edits do not make entries stale.
    pub key: String,
    /// What to print: locations and the reason.
    pub detail: String,
}

impl Violation {
    /// A violation with `key` and `detail`.
    pub(crate) fn new(key: impl Into<String>, detail: impl Into<String>) -> Violation {
        Violation {
            key: key.into(),
            detail: detail.into(),
        }
    }
}

/// The keys of an allowlist file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Allowlist {
    /// Where the list lives, relative to the workspace root (for messages).
    pub path: String,
    /// The entries, in file order without duplicates.
    pub keys: Vec<String>,
}

impl Allowlist {
    /// Reads `xtask/allow/<name>.txt`. A missing file is an empty list.
    pub(crate) fn load(root: &Path, name: &str) -> Result<Allowlist, String> {
        let rel = format!("xtask/allow/{name}.txt");
        let path = root.join(&rel);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("cannot read {rel}: {e}")),
        };
        Allowlist::parse(&rel, &text)
    }

    /// Parses allowlist text; `path` is used in messages. A duplicate key is an error.
    pub(crate) fn parse(path: &str, text: &str) -> Result<Allowlist, String> {
        let mut keys = Vec::new();
        let mut seen = BTreeSet::new();
        for line in text.lines() {
            let key = line.split_once('#').map_or(line, |(k, _)| k).trim();
            if key.is_empty() {
                continue;
            }
            if !seen.insert(key.to_string()) {
                return Err(format!("{path}: duplicate entry `{key}`"));
            }
            keys.push(key.to_string());
        }
        Ok(Allowlist {
            path: path.to_string(),
            keys,
        })
    }

    /// Compares `found` against the list: `Err` lists every new violation and every stale
    /// entry. `what` names the check in messages.
    pub(crate) fn check(&self, what: &str, found: &[Violation]) -> Result<(), String> {
        let mut errors = Vec::new();
        for v in found {
            if !self.keys.contains(&v.key) {
                errors.push(format!("{what}: {}", v.detail));
            }
        }
        for key in &self.keys {
            if !found.iter().any(|v| &v.key == key) {
                errors.push(format!(
                    "{what}: stale entry `{key}` in {} no longer matches a violation; \
                     delete it (the list only shrinks)",
                    self.path
                ));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_blanks_and_duplicates() {
        let list = Allowlist::parse("a.txt", "# head\n\nFoo  # why\nBar\n").unwrap();
        assert_eq!(list.keys, ["Foo", "Bar"]);
        assert!(Allowlist::parse("a.txt", "Foo\nFoo\n").is_err());
    }

    #[test]
    fn new_violations_and_stale_entries_fail() {
        let list = Allowlist::parse("a.txt", "Foo\nGone\n").unwrap();
        let found = [
            Violation::new("Foo", "Foo x"),
            Violation::new("New", "New y"),
        ];
        let err = list.check("dup-types", &found).unwrap_err();
        assert!(err.contains("dup-types: New y"), "{err}");
        assert!(err.contains("stale entry `Gone`"), "{err}");
        assert!(!err.contains("Foo x"), "{err}");
        let list = Allowlist::parse("a.txt", "Foo\n").unwrap();
        assert!(list.check("dup-types", &found[..1]).is_ok());
    }

    #[test]
    fn missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Allowlist::load(dir.path(), "none").unwrap().keys.is_empty());
    }
}
