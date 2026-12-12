//! `cargo xtask sql`: enforce the boundaries for SQLite migrations and connections (QUAL-008).

use std::path::Path;

use proc_macro2::{Delimiter, Group, Ident, TokenStream, TokenTree};
use regex::Regex;

use crate::allowlist::{Allowlist, Violation};
use crate::scan::{self, is_punct};

const ALLOWLIST_NAME: &str = "sql";

/// Runs the `sql` check against the workspace.
pub(crate) fn run(root: &Path) -> Result<(), String> {
    let list = Allowlist::load(root, ALLOWLIST_NAME)?;
    list.check(ALLOWLIST_NAME, &scan_workspace(root)?)?;
    println!(
        "{ALLOWLIST_NAME}: no unallowlisted SQLite schema changes or connection opens ({} files allowlisted)",
        list.keys.len()
    );
    Ok(())
}

fn scan_workspace(root: &Path) -> Result<Vec<Violation>, String> {
    let ddl = Regex::new(r"(?i)\b(create|alter)(?:\s|\\[nrt])+table\b")
        .map_err(|e| format!("cannot compile SQL keyword pattern: {e}"))?;
    let mut violations = Vec::new();
    for (krate, src_dir) in scan::crate_src_dirs(root)? {
        for path in scan::source_files(&src_dir, &["rs", "sql"])? {
            let relative = path.strip_prefix(&src_dir).unwrap_or(&path);
            if scan::has_dir_component(relative, "tests") || scan::is_test_file_name(relative) {
                continue;
            }
            let in_migrations = scan::has_dir_component(relative, "migrations")
                || relative
                    .file_stem()
                    .is_some_and(|stem| stem == "migrations");
            let ddl = (!in_migrations).then_some(&ddl);
            let is_rust = path.extension().is_some_and(|ext| ext == "rs");
            let check_opens = is_rust && !(krate == "sorcar-core" && relative.starts_with("store"));
            if ddl.is_none() && !check_opens {
                continue;
            }
            let rel = scan::rel_path(root, &path);
            let text = scan::read_to_string(&path)?;
            if is_rust {
                scan_rust(
                    scan::rust_tokens(&text, &rel)?,
                    ddl,
                    check_opens,
                    &rel,
                    &mut violations,
                );
            } else if let Some(ddl) = ddl {
                scan_ddl(ddl, &rel, &text, 1, &mut violations);
            }
        }
    }
    Ok(violations)
}

fn scan_rust(
    stream: TokenStream,
    ddl: Option<&Regex>,
    check_opens: bool,
    rel: &str,
    out: &mut Vec<Violation>,
) {
    let tokens: Vec<_> = stream.into_iter().collect();
    let mut remaining = tokens.as_slice();
    let mut test_only = false;
    while let [token, rest @ ..] = remaining {
        if let Some((attribute, after)) = split_attribute(remaining) {
            test_only |= is_cfg_test(attribute);
            remaining = after;
            continue;
        }
        if std::mem::take(&mut test_only)
            && let [
                TokenTree::Ident(keyword),
                TokenTree::Ident(_),
                TokenTree::Group(body),
                after @ ..,
            ] = remaining
            && keyword == "mod"
            && body.delimiter() == Delimiter::Brace
        {
            remaining = after;
            continue;
        }
        match token {
            TokenTree::Group(group) => scan_rust(group.stream(), ddl, check_opens, rel, out),
            TokenTree::Literal(literal) if let Some(ddl) = ddl => {
                scan_ddl(
                    ddl,
                    rel,
                    &literal.to_string(),
                    literal.span().start().line,
                    out,
                );
            }
            TokenTree::Ident(_) if check_opens && let Some(method) = connection_open(remaining) => {
                let line = token.span().start().line;
                out.push(Violation::new(
                    rel,
                    format!("{rel}:{line}: Connection::{method} is only allowed in sorcar-core/src/store/"),
                ));
            }
            _ => {}
        }
        remaining = rest;
    }
}

fn connection_open(tokens: &[TokenTree]) -> Option<&Ident> {
    let [
        TokenTree::Ident(connection),
        colon,
        second_colon,
        TokenTree::Ident(method),
        ..,
    ] = tokens
    else {
        return None;
    };
    if connection != "Connection" || !is_punct(colon, ':') || !is_punct(second_colon, ':') {
        return None;
    }
    (method == "open" || method.to_string().starts_with("open_")).then_some(method)
}

fn split_attribute(tokens: &[TokenTree]) -> Option<(&Group, &[TokenTree])> {
    let [hash, rest @ ..] = tokens else {
        return None;
    };
    if !is_punct(hash, '#') {
        return None;
    }
    let rest = match rest {
        [bang, after @ ..] if is_punct(bang, '!') => after,
        _ => rest,
    };
    match rest {
        [TokenTree::Group(attribute), after @ ..]
            if attribute.delimiter() == Delimiter::Bracket =>
        {
            Some((attribute, after))
        }
        _ => None,
    }
}

fn is_cfg_test(attribute: &Group) -> bool {
    let tokens: Vec<_> = attribute.stream().into_iter().collect();
    if let [TokenTree::Ident(cfg), TokenTree::Group(condition)] = tokens.as_slice()
        && cfg == "cfg"
        && condition.delimiter() == Delimiter::Parenthesis
    {
        let mut condition = condition.stream().into_iter();
        return matches!(condition.next(), Some(TokenTree::Ident(test)) if test == "test")
            && condition.next().is_none();
    }
    false
}

fn scan_ddl(ddl: &Regex, rel: &str, text: &str, first_line: usize, out: &mut Vec<Violation>) {
    for capture in ddl.captures_iter(text) {
        let Some(verb) = capture.get(1) else { continue };
        let line = first_line + text[..verb.start()].bytes().filter(|&c| c == b'\n').count();
        out.push(Violation::new(
            rel,
            format!(
                "{rel}:{line}: {} TABLE is only allowed in a migrations module",
                verb.as_str().to_ascii_uppercase()
            ),
        ));
    }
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
    fn qual_008_sql_flags_create_table_outside_migrations() {
        let dir = tempfile::tempdir().unwrap();
        let rust = "crates/sample/src/schema.rs";
        let sql = "crates/sample/src/schema.sql";
        write_file(
            dir.path(),
            rust,
            "const DDL: &str = r#\"\nCreate\n TABLE items (id TEXT);\n\"#;\n",
        );
        write_file(dir.path(), sql, "\naLtEr TaBlE items ADD name TEXT;\n");
        let found = scan_workspace(dir.path()).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].key, rust);
        assert!(found[0].detail.contains(&format!("{rust}:2: CREATE TABLE")));
        assert_eq!(found[1].key, sql);
        assert!(found[1].detail.contains(&format!("{sql}:2: ALTER TABLE")));
    }

    #[test]
    fn qual_008_sql_allows_migrations_module() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            dir.path(),
            "crates/sample/src/store/migrations.rs",
            "const DDL: &str = \"CREATE TABLE items (id TEXT);\";\n",
        );
        write_file(
            dir.path(),
            "crates/sample/src/store/migrations/0002.sql",
            "ALTER TABLE items ADD name TEXT;\n",
        );
        write_file(
            dir.path(),
            "crates/sample/src/lib.rs",
            "//! The migrations contain CREATE TABLE statements.\n\
             #[cfg(test)]\nmod tests {\n\
                 const DDL: &str = \"CREATE TABLE test (id TEXT);\";\n\
             }\n",
        );
        assert!(scan_workspace(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn qual_008_sql_flags_connection_open_outside_core_store() {
        let dir = tempfile::tempdir().unwrap();
        let migration = "crates/sample/src/migrations.rs";
        let logic = "crates/sorcar-core/src/storehouse.rs";
        write_file(
            dir.path(),
            migration,
            "fn init() { rusqlite::Connection::open(\"db\"); }\n",
        );
        write_file(
            dir.path(),
            logic,
            "#[cfg(test)] mod tests { fn test() { Connection::open(\"db\"); } }\n\
             fn init() {\n\
                 Connection::open_in_memory();\n\
                 Connection ::\n open_with_flags(\"db\", FLAGS);\n\
             }\n",
        );
        for rel in [
            "sorcar-core/src/store/mod.rs",
            "sample/src/tests/helpers.rs",
            "sample/src/db_tests.rs",
        ] {
            write_file(
                dir.path(),
                &format!("crates/{rel}"),
                "fn init() { Connection::open(\"db\"); }\n",
            );
        }
        let found = scan_workspace(dir.path()).unwrap();
        assert_eq!(found.len(), 3, "{found:?}");
        for (violation, (file, line, method)) in found.iter().zip([
            (migration, 1, "open"),
            (logic, 3, "open_in_memory"),
            (logic, 4, "open_with_flags"),
        ]) {
            assert_eq!(violation.key, file);
            assert!(
                violation
                    .detail
                    .contains(&format!("{file}:{line}: Connection::{method}"))
            );
        }
    }
}
