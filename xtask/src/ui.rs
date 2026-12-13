//! Checks the source boundaries for theme tokens and shared GPUI inputs.

use std::path::Path;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use crate::scan;

const VIEWS: &str = "crates/sorcar-ui/src/views";
const KIT: &str = "crates/sorcar-ui-kit/src";
const THEME: &str = "crates/sorcar-ui-kit/src/theme.rs";
const INPUT: &str = "crates/sorcar-ui-kit/src/components/text_input.rs";
const EDITOR: &str = "crates/sorcar-ui/src/views/editor/";

/// Checks that views and components paint with theme tokens.
pub(crate) fn theme(root: &Path) -> Result<(), String> {
    let mut findings = Vec::new();
    for dir in [VIEWS, KIT] {
        for path in scan::rust_files(&root.join(dir))? {
            let relative = scan::rel_path(root, &path);
            if relative != THEME {
                inspect(&path, &relative, &mut findings, |tokens, index| {
                    color_literal(tokens, index).then_some("use a palette token for this color")
                })?;
            }
        }
    }
    finish("theme", findings)
}

/// Checks that views use shared component and text input implementations.
pub(crate) fn components(root: &Path) -> Result<(), String> {
    let mut findings = Vec::new();
    for path in scan::rust_files(&root.join("crates"))? {
        let relative = scan::rel_path(root, &path);
        let is_view = relative
            .strip_prefix(VIEWS)
            .is_some_and(|suffix| suffix.starts_with('/'));
        let allow_editor = relative.starts_with(EDITOR);
        if relative == INPUT {
            continue;
        }
        inspect(&path, &relative, &mut findings, |tokens, index| {
            if !allow_editor && input_impl(tokens, index) {
                return Some("use the shared TextInput instead of implementing EntityInputHandler");
            }
            if is_view && duplicate_component(tokens, index) {
                return Some("use the shared Button, Badge, or ListRow");
            }
            None
        })?;
    }
    finish("components", findings)
}

fn inspect(
    path: &Path,
    relative: &str,
    findings: &mut Vec<String>,
    check: impl Fn(&[TokenTree], usize) -> Option<&'static str>,
) -> Result<(), String> {
    let source = scan::read_to_string(path)?;
    let tokens = scan::rust_tokens(&source, relative)?;
    walk(tokens, &mut |tokens, index| {
        if let Some(message) = check(tokens, index) {
            let line = tokens[index].span().start().line;
            findings.push(format!("{relative}:{line}: {message}"));
        }
    });
    Ok(())
}

fn finish(check: &str, findings: Vec<String>) -> Result<(), String> {
    if findings.is_empty() {
        println!("{check}: passed");
        Ok(())
    } else {
        Err(findings.join("\n"))
    }
}

fn walk(stream: TokenStream, visit: &mut impl FnMut(&[TokenTree], usize)) {
    let tokens: Vec<_> = stream.into_iter().collect();
    for (index, token) in tokens.iter().enumerate() {
        visit(&tokens, index);
        if let TokenTree::Group(group) = token {
            walk(group.stream(), visit);
        }
    }
}

fn color_literal(tokens: &[TokenTree], index: usize) -> bool {
    let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(args))) =
        (tokens.get(index), tokens.get(index + 1))
    else {
        return false;
    };
    if args.delimiter() != Delimiter::Parenthesis {
        return false;
    }
    let mut arguments = args.stream().into_iter();
    name == "hsla"
        || ((name == "rgb" || name == "rgba")
            && matches!(arguments.next(), Some(TokenTree::Literal(value)) if value.to_string().starts_with("0x")))
}

fn input_impl(tokens: &[TokenTree], index: usize) -> bool {
    is_ident(tokens.get(index), "EntityInputHandler")
        && is_ident(tokens.get(index + 1), "for")
        && tokens[..index].iter().rev()
            .take_while(|token| !scan::is_punct(token, ';')
                && !matches!(token, TokenTree::Group(group) if group.delimiter() == Delimiter::Brace))
            .any(|token| is_ident(Some(token), "impl"))
}

fn duplicate_component(tokens: &[TokenTree], index: usize) -> bool {
    if !is_ident(tokens.get(index), "fn")
        || !["button", "badge", "list_row"]
            .into_iter()
            .any(|name| is_ident(tokens.get(index + 1), name))
    {
        return false;
    }
    // Skip visibility restrictions (pub(crate), pub(super), pub(in ...))
    // when checking whether the declaration is public.
    let mut before = tokens[..index].iter().rev().peekable();
    while matches!(before.peek(), Some(TokenTree::Ident(name)) if ["async", "const", "unsafe", "extern"].contains(&name.to_string().as_str()))
    {
        before.next();
    }
    if matches!(before.peek(), Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis)
    {
        before.next();
    }
    !is_ident(before.next(), "pub")
}

fn is_ident(token: Option<&TokenTree>, value: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(ident)) if ident == value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn qual_020_theme_checks_calls_in_views_and_kit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, THEME, "fn color() { gpui::rgb(0x112233); }");
        write(
            root,
            &format!("{VIEWS}/panel.rs"),
            r#"
            fn panel() { rgb( palette.text ); /* rgb(0x111111) */ }
            const HELP: &str = "use hsla(...)";
        "#,
        );
        assert!(theme(root).is_ok());
        write(
            root,
            &format!("{KIT}/control.rs"),
            "fn control() { gpui::rgba(\n 0x1122_33ff); }",
        );
        write(
            root,
            &format!("{VIEWS}/panel.rs"),
            "fn panel() { rgb(0x112233); hsla(0., 0., 0., 1.); }",
        );
        let errors = theme(root).unwrap_err();
        assert_eq!(errors.lines().count(), 3, "{errors}");
        assert!(errors.contains("control.rs:1"), "{errors}");
    }

    #[test]
    fn qual_021_components_rejects_duplicate_inputs_and_view_helpers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, INPUT, "impl EntityInputHandler for TextInput {}");
        write(
            root,
            &format!("{EDITOR}mod.rs"),
            "impl EntityInputHandler for Editor {}",
        );
        write(root, &format!("{VIEWS}/shell.rs"), "pub fn button() {}");
        assert!(components(root).is_ok());
        write(
            root,
            &format!("{VIEWS}/shell.rs"),
            r"
            impl gpui::EntityInputHandler
                for Prompt {}
            fn button() {}
            fn badge() {}
            fn list_row() {}
        ",
        );
        let errors = components(root).unwrap_err();
        assert_eq!(errors.lines().count(), 4, "{errors}");
    }
}
