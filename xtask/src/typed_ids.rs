//! `cargo xtask typed-ids`: require typed public ID fields (QUAL-004).
//!
//! Includes bare `id` fields because the remaining exceptions fit in the same small file-level
//! allowlist as `*_id` fields.

use std::path::Path;

use proc_macro2::{Ident, TokenStream, TokenTree};

use crate::allowlist::{Allowlist, Violation};
use crate::scan::{self, is_punct};

const ALLOWLIST_NAME: &str = "typed-ids";

/// Runs the `typed-ids` check against the workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let list = Allowlist::load(root, ALLOWLIST_NAME)?;
    list.check(ALLOWLIST_NAME, &scan_workspace(root)?)?;
    println!(
        "{ALLOWLIST_NAME}: no unallowlisted string ID fields ({} files allowlisted)",
        list.keys.len()
    );
    Ok(())
}

fn scan_workspace(root: &Path) -> Result<Vec<Violation>, String> {
    let mut violations = Vec::new();
    for (_, src_dir) in scan::crate_src_dirs(root)? {
        for path in scan::rust_files(&src_dir)? {
            let rel_path = path.strip_prefix(root).unwrap_or(&path);
            if scan::has_dir_component(rel_path, "tests") || scan::is_test_file_name(rel_path) {
                continue;
            }
            let rel = scan::rel_path(root, &path);
            let text = scan::read_to_string(&path)?;
            scan_tokens(scan::rust_tokens(&text, &rel)?, &rel, &mut violations);
        }
    }
    Ok(violations)
}

fn scan_tokens(stream: TokenStream, rel: &str, out: &mut Vec<Violation>) {
    let tokens: Vec<_> = stream.into_iter().collect();
    for (idx, token) in tokens.iter().enumerate() {
        if let TokenTree::Group(group) = token {
            scan_tokens(group.stream(), rel, out);
        } else if let Some((field, ty)) = string_id_field(&tokens[idx..]) {
            let line = token.span().start().line;
            out.push(Violation::new(
                rel,
                format!("{rel}:{line}: public ID field `{field}` uses `{ty}`; use a typed ID"),
            ));
        }
    }
}

fn string_id_field(tokens: &[TokenTree]) -> Option<(&Ident, &'static str)> {
    let [
        TokenTree::Ident(visibility),
        TokenTree::Ident(field),
        colon,
        ty @ ..,
    ] = tokens
    else {
        return None;
    };
    if visibility != "pub" || !is_punct(colon, ':') {
        return None;
    }
    if field != "id" && field != "r#id" && !field.to_string().ends_with("_id") {
        return None;
    }
    match ty {
        [TokenTree::Ident(ident), rest @ ..] if ident == "String" && ends_field(rest) => {
            Some((field, "String"))
        }
        [
            TokenTree::Ident(option),
            open,
            TokenTree::Ident(ident),
            rest @ ..,
        ] if option == "Option" && is_punct(open, '<') && ident == "String" => {
            let rest = match rest {
                [comma, after @ ..] if is_punct(comma, ',') => after,
                _ => rest,
            };
            match rest {
                [close, after @ ..] if is_punct(close, '>') && ends_field(after) => {
                    Some((field, "Option<String>"))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn ends_field(tokens: &[TokenTree]) -> bool {
    tokens.first().is_none_or(|token| is_punct(token, ','))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn qual_004_typed_ids_flags_string_id_field() {
        let dir = tempfile::tempdir().unwrap();
        let rel = "crates/sample/src/model.rs";
        write_file(
            dir.path(),
            rel,
            "pub struct Model { pub run_id: String,\n\
             pub chat_id: Option<\n String>,\n\
             pub id: Option<String>,\n}\n\
             pub struct Child { pub id: String }\n",
        );
        let found = scan_workspace(dir.path()).unwrap();
        assert_eq!(found.len(), 4, "{found:?}");
        for (violation, (line, field)) in
            found
                .iter()
                .zip([(1, "run_id"), (2, "chat_id"), (4, "id"), (6, "id")])
        {
            assert_eq!(violation.key, rel);
            assert!(
                violation.detail.contains(&format!("{rel}:{line}:")),
                "{violation:?}"
            );
            assert!(
                violation.detail.contains(&format!("`{field}`")),
                "{violation:?}"
            );
        }
    }

    #[test]
    fn qual_004_typed_ids_passes_newtype_field() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/sample/src/model.rs",
            "pub struct RunId(String);\n\
             pub struct Model {\n\
                 pub run_id: RunId,\n\
                 pub id: Option<RunId>,\n\
                 pub display_name: String,\n\
                 pub(crate) chat_id: String,\n\
                 child_id: String,\n\
                 // pub other_id: String,\n\
             }\n",
        );
        for rel in ["tests/helper.rs", "tests_fixture.rs", "fixture_tests.rs"] {
            write_file(
                dir.path(),
                &format!("crates/sample/src/{rel}"),
                "pub struct Fixture { pub id: String }\n",
            );
        }
        assert!(scan_workspace(dir.path()).unwrap().is_empty());
    }
}
