//! Test layout, sleep discipline, and the last nextest timing report.

use std::path::Path;

use crate::scan::{read_to_string, rel_path, rust_files};

pub(crate) fn layout(root: &Path) -> Result<(), String> {
    let metadata =
        crate::util::cargo_output(root, &["metadata", "--no-deps", "--format-version", "1"])?;
    let metadata: serde_json::Value = serde_json::from_str(&metadata).map_err(|e| e.to_string())?;
    layout_with_metadata(root, &metadata)
}

fn layout_with_metadata(root: &Path, metadata: &serde_json::Value) -> Result<(), String> {
    let targets = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p["name"].as_str()?;
            let tests: Vec<String> = p["targets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|t| {
                    t["kind"]
                        .as_array()
                        .is_some_and(|k| k.iter().any(|v| v == "test"))
                })
                .filter_map(|t| t["src_path"].as_str().map(str::to_string))
                .collect();
            Some((name.to_string(), tests))
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut errors = Vec::new();
    for entry in std::fs::read_dir(root.join("crates")).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            continue;
        }
        let dir = entry.path();
        if !dir.join("src").is_dir() {
            continue;
        }
        let tests = dir.join("tests");
        let package = entry.file_name().to_string_lossy().into_owned();
        let test_targets = targets.get(&package).cloned().unwrap_or_default();
        let integration: Vec<_> = test_targets
            .iter()
            .filter(|p| !p.ends_with("_e2e.rs"))
            .collect();
        if integration.len() > 1 {
            errors.push(format!(
                "{}: {} Cargo integration targets; consolidate under tests/it/main.rs",
                rel_path(root, &tests),
                integration.len()
            ));
        }
        let src_has_test = rust_files(&dir.join("src"))?.iter().any(|p| {
            read_to_string(p).is_ok_and(|s| s.contains("#[test]") || s.contains("#[tokio::test]"))
        });
        let has_tests = !test_targets.is_empty();
        if !src_has_test && !has_tests {
            errors.push(format!(
                "{}: library crate has no unit or integration tests",
                rel_path(root, &dir)
            ));
        }
    }
    finish("test-layout", errors)
}

pub(crate) fn flaky(root: &Path) -> Result<(), String> {
    let allow_path = root.join("xtask/allow/test-sleeps.txt");
    let allow_text = std::fs::read_to_string(&allow_path).unwrap_or_default();
    let allow: std::collections::BTreeSet<_> = allow_text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .collect();
    let mut errors = Vec::new();
    let crates = root.join("crates");
    for path in rust_files(&crates)? {
        let rel = rel_path(root, &path);
        let text = read_to_string(&path)?;
        let in_test_tree = rel.contains("/tests/");
        let is_test_module = text.contains("#[cfg(test)]");
        if !in_test_tree && !is_test_module {
            continue;
        }
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if !(trimmed.contains("thread::sleep(") || trimmed.contains("tokio::time::sleep(")) {
                continue;
            }
            let loc = format!("{rel}:{}", idx + 1);
            if allow.contains(loc.as_str()) || helper_body(&text, idx + 1) {
                continue;
            }
            errors.push(format!("{loc}: replace bare sleep with a condition/event wait or add a reviewed allowlist entry"));
        }
    }
    finish("flaky", errors)
}

fn helper_body(source: &str, line: usize) -> bool {
    let before = source.lines().take(line).collect::<Vec<_>>().join("\n");
    let Some(start) = before.rfind("fn ") else {
        return false;
    };
    let tail = &before[start + 3..];
    let name: String = tail
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if !["wait_until", "wait_until_async", "eventually", "within"].contains(&name.as_str()) {
        return false;
    }
    let open = before[start..].find('{').map(|i| start + i);
    let Some(open) = open else {
        return false;
    };
    let body = &source[open..];
    let target = source
        .lines()
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        + line.saturating_sub(1);
    let relative = target.saturating_sub(open);
    let mut depth = 0i32;
    for (i, c) in body.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 && i < relative {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

fn finish(name: &str, errors: Vec<String>) -> Result<(), String> {
    if errors.is_empty() {
        println!("{name}: passed");
        Ok(())
    } else {
        Err(format!("{name}:\n{}", errors.join("\n")))
    }
}

pub(crate) fn report(root: &Path) -> Result<(), String> {
    let packages = crate_names(root)?;
    let xml_path = root.join(crate::ci::JUNIT_PATH);
    let xml = std::fs::read_to_string(&xml_path).unwrap_or_default();
    let totals = junit_totals(&xml, &packages);
    println!("crate                unit integration e2e gpui nextest-count nextest-seconds");
    for name in packages {
        let source = if name == "xtask" {
            root.join("xtask/src")
        } else {
            root.join("crates").join(&name).join("src")
        };
        let unit = count_tests(&source);
        let (cases, seconds) = totals.get(&name).copied().unwrap_or_default();
        let integration = integration_count(root, &name);
        let e2e = e2e_count(root, &name);
        let gpui = gpui_count(root, &name);
        println!(
            "{name:<20} {unit:>4} {integration:>11} {e2e:>3} {gpui:>4} {cases:>13} {:>15.2}",
            seconds,
        );
    }
    if xml.is_empty() {
        eprintln!(
            "test-report: no JUnit file at {} (counts shown as zero)",
            crate::ci::JUNIT_PATH
        );
    }
    Ok(())
}

fn attr(head: &str, name: &str) -> String {
    head.split_once(&format!("{name}=\""))
        .and_then(|(_, s)| s.split_once('"').map(|(v, _)| v.to_string()))
        .unwrap_or_default()
}
fn junit_totals(
    xml: &str,
    packages: &[String],
) -> std::collections::BTreeMap<String, (usize, f64)> {
    let mut totals = std::collections::BTreeMap::<String, (usize, f64)>::new();
    for suite in xml.split("<testsuite").skip(1) {
        let suite_head = suite.split('>').next().unwrap_or("");
        let suite_name = attr(suite_head, "name");
        let body = suite.split_once('>').map_or("", |(_, rest)| {
            rest.split("</testsuite>").next().unwrap_or("")
        });
        for node in body.split("<testcase").skip(1) {
            let head = node.split('>').next().unwrap_or("");
            let classname = attr(head, "classname");
            let seconds = attr(head, "time").parse::<f64>().unwrap_or(0.0);
            let identity = [
                suite_name.split("::").next().unwrap_or(""),
                classname.split("::").next().unwrap_or(""),
            ];
            let package = packages
                .iter()
                .find(|p| identity.contains(&p.as_str()))
                .cloned()
                .unwrap_or_else(|| "unknown".into());
            let item = totals.entry(package).or_default();
            item.0 += 1;
            item.1 += seconds;
        }
    }
    totals
}
fn crate_names(root: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for e in std::fs::read_dir(root.join("crates")).map_err(|e| e.to_string())? {
        let e = e.map_err(|e| e.to_string())?;
        if e.file_type().map_err(|e| e.to_string())?.is_dir() {
            names.push(e.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    names.push("xtask".to_string());
    Ok(names)
}
fn count_tests(dir: &Path) -> usize {
    let files = if dir.is_file() {
        vec![dir.to_path_buf()]
    } else {
        rust_files(dir).unwrap_or_default()
    };
    files
        .iter()
        .filter_map(|p| read_to_string(p).ok())
        .map(|s| s.matches("#[test]").count() + s.matches("#[tokio::test").count())
        .sum()
}
fn gpui_count(root: &Path, crate_name: &str) -> usize {
    let dir = root.join("crates").join(crate_name);
    rust_files(&dir)
        .unwrap_or_default()
        .iter()
        .filter_map(|p| read_to_string(p).ok())
        .map(|s| s.matches("#[gpui::test]").count())
        .sum()
}
fn e2e_count(root: &Path, crate_name: &str) -> usize {
    let tests = root.join("crates").join(crate_name).join("tests");
    std::fs::read_dir(tests)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| {
            e.path()
                .file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with("_e2e.rs"))
        })
        .map(|e| count_tests(&e.path()))
        .sum()
}
fn integration_count(root: &Path, crate_name: &str) -> usize {
    let tests = root.join("crates").join(crate_name).join("tests");
    let consolidated = count_tests(&tests.join("it"));
    let top_level = std::fs::read_dir(&tests)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .filter(|p| {
            !p.file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with("_e2e.rs"))
        })
        .map(|p| count_tests(&p))
        .sum::<usize>();
    consolidated + top_level
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qual_044_fails_multiple_cargo_integration_targets() {
        let d = tempfile::tempdir().unwrap();
        let c = d.path().join("crates/a");
        std::fs::create_dir_all(c.join("src")).unwrap();
        std::fs::create_dir_all(c.join("tests")).unwrap();
        std::fs::write(c.join("Cargo.toml"), "[package]\nname='a'\n").unwrap();
        std::fs::write(c.join("src/lib.rs"), "pub fn x() {}\n").unwrap();
        std::fs::write(c.join("tests/a.rs"), "#[test] fn a() {}\n").unwrap();
        std::fs::write(c.join("tests/b.rs"), "#[test] fn b() {}\n").unwrap();
        let metadata = serde_json::json!({"packages":[{"name":"a","targets":[{"kind":["test"],"src_path":c.join("tests/a.rs")},{"kind":["test"],"src_path":c.join("tests/b.rs")}]}]});
        let e = layout_with_metadata(d.path(), &metadata).unwrap_err();
        assert!(e.contains("Cargo integration targets"));
    }

    #[test]
    fn qual_044_fails_library_without_unit_or_integration_tests() {
        let d = tempfile::tempdir().unwrap();
        let c = d.path().join("crates/a");
        std::fs::create_dir_all(c.join("src")).unwrap();
        std::fs::write(c.join("Cargo.toml"), "[package]\nname='a'\n").unwrap();
        std::fs::write(c.join("src/lib.rs"), "pub fn x() {}\n").unwrap();
        let metadata = serde_json::json!({"packages":[{"name":"a","targets":[]}]});
        assert!(
            layout_with_metadata(d.path(), &metadata)
                .unwrap_err()
                .contains("no unit or integration tests")
        );
    }

    #[test]
    fn qual_044_accepts_unit_tests_and_single_consolidated_target() {
        let d = tempfile::tempdir().unwrap();
        let c = d.path().join("crates/a");
        std::fs::create_dir_all(c.join("src")).unwrap();
        std::fs::create_dir_all(c.join("tests/it")).unwrap();
        std::fs::write(
            c.join("src/lib.rs"),
            "#[cfg(test)] mod tests { #[test] fn unit() {} }\n",
        )
        .unwrap();
        std::fs::write(c.join("tests/it/main.rs"), "#[test] fn it() {}\n").unwrap();
        let metadata = serde_json::json!({"packages":[{"name":"a","targets":[{"kind":["test"],"src_path":c.join("tests/it/main.rs")}]}]});
        assert!(layout_with_metadata(d.path(), &metadata).is_ok());
    }
    #[test]
    fn qual_047_allows_wait_helpers_but_flags_bare_sleeps() {
        let s =
            "fn wait_until() { thread::sleep(x); }\n#[test] fn test() { tokio::time::sleep(x); }";
        assert!(helper_body(s, 1));
        assert!(!helper_body(s, 2));
    }

    #[test]
    fn qual_047_fails_bare_sleep_and_passes_wait_helper() {
        let d = tempfile::tempdir().unwrap();
        let tests = d.path().join("crates/a/tests");
        std::fs::create_dir_all(&tests).unwrap();
        std::fs::write(tests.join("it.rs"), "fn eventually() { thread::sleep(d); }\n#[test] fn waits() { eventually(); }\n#[test] fn bare() { tokio::time::sleep(d); }\n").unwrap();
        assert!(flaky(d.path()).unwrap_err().contains("it.rs:3"));
        std::fs::write(
            tests.join("it.rs"),
            "fn eventually() { thread::sleep(d); }\n#[test] fn waits() { eventually(); }\n",
        )
        .unwrap();
        assert!(flaky(d.path()).is_ok());
    }

    #[test]
    fn qual_044_junit_uses_exact_suite_and_class_identity() {
        let xml = r#"<testsuites><testsuite name="sorcar-ui::it"><testcase name="x" classname="sorcar-ui::it" time="1.2"/></testsuite><testsuite name="xtask::bin/xtask"><testcase name="y" classname="xtask::bin/xtask" time="0.4"/></testsuite><testsuite name="sorcar-ui-kit::it"><testcase name="z" classname="sorcar-ui-kit::it" time="3.0"/></testsuite></testsuites>"#;
        let got = junit_totals(
            xml,
            &["sorcar-ui".into(), "sorcar-ui-kit".into(), "xtask".into()],
        );
        assert_eq!(got["sorcar-ui"], (1, 1.2));
        assert_eq!(got["sorcar-ui-kit"], (1, 3.0));
        assert_eq!(got["xtask"], (1, 0.4));
    }

    #[test]
    fn qual_044_counts_rust_files_and_parameterized_tokio_tests() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("it.rs");
        std::fs::write(
            &file,
            "#[test] fn plain() {}\n#[tokio::test(flavor = \"multi_thread\")] async fn async_test() {}\n",
        )
        .unwrap();
        assert_eq!(count_tests(&file), 2);
        assert_eq!(count_tests(d.path()), 2);
    }

    #[test]
    fn qual_044_counts_top_level_and_e2e_test_files() {
        let d = tempfile::tempdir().unwrap();
        let tests = d.path().join("crates/a/tests");
        std::fs::create_dir_all(&tests).unwrap();
        std::fs::write(tests.join("it.rs"), "#[test] fn integration() {}\n").unwrap();
        std::fs::write(
            tests.join("flow_e2e.rs"),
            "#[tokio::test(flavor = \"current_thread\")] async fn e2e() {}\n",
        )
        .unwrap();
        assert_eq!(integration_count(d.path(), "a"), 1);
        assert_eq!(e2e_count(d.path(), "a"), 1);
    }
}
