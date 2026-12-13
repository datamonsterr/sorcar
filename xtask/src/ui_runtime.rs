//! Source gates for blocking UI work, Tokio runtime ownership and error handling.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Expr, GenericArgument, Item, ItemFn, ItemMod, ItemStruct, ItemUse, PathArguments,
    ReturnType, Stmt, Type, UseTree, Visibility,
};

use crate::allowlist::{Allowlist, Violation};
use crate::scan;

const VIEWS: &str = "crates/sorcar-ui/src/views/";
const RUNTIME_ENTRIES: [&str; 3] = [
    "crates/sorcar-app/src/runtime.rs",
    "crates/sorcar-cli/src/runtime_exec.rs",
    "crates/sorcar-terminal/src/daemon.rs",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Blocking,
    Runtime,
    Errors,
    StructSize,
}

pub(crate) fn ui_blocking(root: &Path) -> Result<(), String> {
    check(root, Check::Blocking, "ui-blocking", None)
}

pub(crate) fn runtime_builder(root: &Path) -> Result<(), String> {
    check(root, Check::Runtime, "runtime-builder", None)
}

pub(crate) fn errors(root: &Path) -> Result<(), String> {
    check(root, Check::Errors, "errors", Some("ignored-results"))
}

pub(crate) fn struct_size(root: &Path) -> Result<(), String> {
    check(root, Check::StructSize, "struct-size", Some("struct-size"))
}

fn check(root: &Path, mode: Check, name: &str, allowlist: Option<&str>) -> Result<(), String> {
    let mut found = Vec::new();
    for (_, src) in scan::crate_src_dirs(root)? {
        let library = src.join("lib.rs").exists();
        for path in scan::rust_files(&src)? {
            let rel = scan::rel_path(root, &path);
            if scan::is_test_file_name(&path)
                || scan::has_dir_component(&path, "testing")
                || (matches!(mode, Check::Blocking | Check::StructSize) && !rel.starts_with(VIEWS))
                || (mode == Check::Runtime && RUNTIME_ENTRIES.contains(&rel.as_str()))
            {
                continue;
            }
            let source = scan::read_to_string(&path)?;
            found.extend(inspect(&source, &rel, mode, library)?);
        }
    }

    if let Some(allowlist) = allowlist {
        Allowlist::load(root, allowlist)?.check(name, &found)?;
    } else if !found.is_empty() {
        return Err(found
            .iter()
            .map(|f| f.detail.as_str())
            .collect::<Vec<_>>()
            .join("\n"));
    }
    println!("{name}: passed");
    Ok(())
}

fn inspect(source: &str, path: &str, mode: Check, library: bool) -> Result<Vec<Violation>, String> {
    let file = syn::parse_file(source).map_err(|error| format!("{path}: {error}"))?;
    let mut view = Source {
        mode,
        library,
        path,
        lines: source.lines().collect(),
        imports: HashMap::new(),
        background: false,
        found: Vec::new(),
        occurrences: BTreeMap::new(),
    };
    view.visit_file(&file);
    Ok(view.found)
}

struct Source<'a> {
    mode: Check,
    library: bool,
    path: &'a str,
    lines: Vec<&'a str>,
    imports: HashMap<String, String>,
    background: bool,
    found: Vec<Violation>,
    occurrences: BTreeMap<String, usize>,
}

impl Source<'_> {
    fn resolved(&self, path: &syn::Path) -> String {
        let mut parts = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string());
        let Some(mut full) = parts.next() else {
            return String::new();
        };
        if let Some(imported) = self.imports.get(&full) {
            full.clone_from(imported);
        }
        for part in parts {
            full.push_str("::");
            full.push_str(&part);
        }
        full
    }

    fn find(&mut self, span: proc_macro2::Span, detail: &str, key: String) {
        let line = span.start().line;
        self.found.push(Violation::new(
            key,
            format!("{}:{line}: {detail}", self.path),
        ));
    }

    fn ignored_result(&mut self, span: proc_macro2::Span) {
        let end = span.end();
        let comment = self
            .lines
            .get(end.line.saturating_sub(1))
            .and_then(|line| line.get(end.column..))
            .map(str::trim_start);
        if comment
            .and_then(|comment| comment.strip_prefix("// ignore:"))
            .is_some_and(|reason| !reason.trim().is_empty())
        {
            return;
        }

        let statement = span.source_text().unwrap_or_default();
        let normalized = statement.split_whitespace().collect::<Vec<_>>().join(" ");
        let key = format!("{}|{normalized}", self.path);
        let count = self.occurrences.entry(key.clone()).or_default();
        *count += 1;
        let key = if *count == 1 {
            key
        } else {
            format!("{key}|{count}")
        };
        self.find(
            span,
            &format!("explain the ignored result with // ignore: <reason> [{key}]"),
            key,
        );
    }

    fn check_return(&mut self, vis: &Visibility, output: &ReturnType) {
        if self.mode == Check::Errors
            && self.library
            && matches!(vis, Visibility::Public(_))
            && string_error(output)
        {
            self.find(
                output.span(),
                "return a typed error instead of Result<_, String>",
                String::new(),
            );
        }
    }

    fn scoped_items(&mut self, items: &[Item]) {
        let before = self.imports.clone();
        for item in items {
            if let Item::Use(item) = item {
                self.visit_item_use(item);
            }
        }
        for item in items {
            self.visit_item(item);
        }
        self.imports = before;
    }
}

impl<'ast> Visit<'ast> for Source<'_> {
    fn visit_file(&mut self, node: &'ast syn::File) {
        self.scoped_items(&node.items);
    }

    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if !test_only(&node.attrs)
            && let Some((_, items)) = &node.content
        {
            self.scoped_items(items);
        }
    }

    fn visit_item_use(&mut self, node: &'ast ItemUse) {
        imports(&node.tree, "", &mut self.imports);
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        if !test_only(&node.attrs) {
            self.check_return(&node.vis, &node.sig.output);
            visit::visit_item_fn(self, node);
        }
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        if !test_only(&node.attrs) {
            self.check_return(&node.vis, &node.sig.output);
            visit::visit_impl_item_fn(self, node);
        }
    }

    fn visit_item_struct(&mut self, node: &'ast ItemStruct) {
        if self.mode == Check::StructSize && node.fields.len() > 20 && !test_only(&node.attrs) {
            let count = node.fields.len();
            let key = format!("{}|{}|{count}", self.path, node.ident);
            self.find(
                node.ident.span(),
                &format!("{} has {count} fields [{key}]", node.ident),
                key,
            );
        }
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        if node.method == "background_spawn" {
            self.visit_expr(&node.receiver);
            let before = self.background;
            for arg in &node.args {
                self.background = before || matches!(arg, Expr::Async(_) | Expr::Closure(_));
                self.visit_expr(arg);
            }
            self.background = before;
        } else {
            visit::visit_expr_method_call(self, node);
        }
    }

    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if let Expr::Path(expr) = node.func.as_ref() {
            let path = self.resolved(&expr.path);
            if self.mode == Check::Blocking && !self.background && blocking_path(&path) {
                self.find(
                    node.span(),
                    &format!("{path} requires cx.background_spawn"),
                    String::new(),
                );
            }
            if self.mode == Check::Runtime && runtime_path(&path) {
                self.find(
                    node.span(),
                    "create Tokio runtimes only in binary entry files",
                    String::new(),
                );
            }
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_stmt(&mut self, node: &'ast Stmt) {
        if self.mode == Check::Errors {
            match node {
                Stmt::Local(local)
                    if local.init.is_some() && matches!(local.pat, syn::Pat::Wild(_)) =>
                {
                    self.ignored_result(node.span());
                }
                Stmt::Expr(Expr::MethodCall(call), Some(_)) if call.method == "ok" => {
                    self.ignored_result(node.span());
                }
                _ => {}
            }
        }
        visit::visit_stmt(self, node);
    }
}

fn imports(tree: &UseTree, prefix: &str, into: &mut HashMap<String, String>) {
    match tree {
        UseTree::Path(path) => imports(&path.tree, &format!("{prefix}{}::", path.ident), into),
        UseTree::Name(name) if name.ident == "self" => {
            let path = prefix.trim_end_matches("::");
            if let Some(last) = path.rsplit("::").next() {
                into.insert(last.to_owned(), path.to_owned());
            }
        }
        UseTree::Name(name) => {
            into.insert(name.ident.to_string(), format!("{prefix}{}", name.ident));
        }
        UseTree::Rename(rename) => {
            let path = if rename.ident == "self" {
                prefix.trim_end_matches("::").to_owned()
            } else {
                format!("{prefix}{}", rename.ident)
            };
            into.insert(rename.rename.to_string(), path);
        }
        UseTree::Group(group) => {
            for member in &group.items {
                imports(member, prefix, into);
            }
        }
        UseTree::Glob(_) => {}
    }
}

fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path()
            .segments
            .last()
            .is_some_and(|part| part.ident == "test")
            || (attr.path().is_ident("cfg")
                && attr
                    .parse_args::<syn::Ident>()
                    .is_ok_and(|ident| ident == "test"))
    })
}

fn blocking_path(path: &str) -> bool {
    path.starts_with("sorcar_git::")
        || path.starts_with("std::fs::")
        || path.starts_with("std::process::Command::")
        || path.ends_with("Store::open")
        || path.ends_with("Store::open_in_memory")
}

fn runtime_path(path: &str) -> bool {
    path.starts_with("tokio::runtime::Builder::") || path == "tokio::runtime::Runtime::new"
}

fn string_error(output: &ReturnType) -> bool {
    let ReturnType::Type(_, ty) = output else {
        return false;
    };
    let Type::Path(path) = ty.as_ref() else {
        return false;
    };
    let Some(last) = path.path.segments.last() else {
        return false;
    };
    if last.ident != "Result" {
        return false;
    }
    let PathArguments::AngleBracketed(args) = &last.arguments else {
        return false;
    };
    matches!(
        args.args.iter().nth(1),
        Some(GenericArgument::Type(Type::Path(path)))
            if path.path.segments.last().is_some_and(|part| part.ident == "String")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qual_006_guards_calls_even_with_import_aliases() {
        let source = r#"
use std::fs as files;
use std::process::Command;
use sorcar_git::status::read_status as status;
fn f(cx: &App) {
    cx.background_spawn(async move { files::read("workspace") });
    cx.background_spawn(files::read("blocked"));
    status();
    Store::open("blocked");
    Command::new("blocked");
}
#[cfg(test)] mod tests { fn test() { std::fs::read("test"); } }
"#;
        let findings = inspect(source, "view.rs", Check::Blocking, true).unwrap();
        assert_eq!(findings.len(), 4, "{findings:?}");
    }

    #[test]
    fn qual_007_runtime_builder_checks_aliases() {
        let findings = inspect(
            "use tokio::runtime::{Builder as B, Runtime}; fn f() { B::new_multi_thread(); Runtime::new(); }",
            "library.rs",
            Check::Runtime,
            true,
        )
        .unwrap();
        assert_eq!(findings.len(), 2);
    }

    #[test]
    fn qual_009_checks_ignored_and_string_errors() {
        let source = r#"
pub fn bad() -> Result<(), String> {
    let _ = operation();
    other().ok();
    let _ = cleanup(); // ignore: cleanup is already reported
    Ok(())
}
impl View { pub fn typed() -> Result<String, IoError> { work() } }
"#;
        let findings = inspect(source, "library.rs", Check::Errors, true).unwrap();
        assert_eq!(findings.len(), 3, "{findings:?}");
    }

    #[test]
    fn qual_023_counts_fields_without_counting_attributes() {
        let fields = (0..21)
            .map(|i| format!("field_{i}: i32,"))
            .collect::<String>();
        let findings = inspect(
            &format!("struct Shell {{ {fields} }}"),
            "shell.rs",
            Check::StructSize,
            true,
        )
        .unwrap();
        assert_eq!(findings[0].key, "shell.rs|Shell|21");
    }
}
