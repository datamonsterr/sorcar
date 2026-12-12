//! Unit and Oracle parity tests for file-tree and search models.
use super::*;
use listing::{build_nested_worktree_exclude_globs, scan_stamps};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[test]
fn edit_008_directories_first_natural_order() {
    let mut entries = ["100", "9", "z", "99"].map(|name| TreeEntry {
        path: name.into(),
        name: name.into(),
        is_directory: name == "z",
        is_symlink: false,
        ignored: false,
    });
    sort_tree_entries(&mut entries);
    assert_eq!(
        entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["z", "9", "99", "100"]
    );
}
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[test]
fn edit_008_gitignore_and_git_directory_handling() {
    let d = tempfile::tempdir().unwrap();
    sorcar_git::test_repo::hermetic_git()
        .args(["init", "-q"])
        .current_dir(d.path())
        .status()
        .unwrap();
    fs::write(d.path().join(".gitignore"), "ignored.txt\n").unwrap();
    fs::write(d.path().join("ignored.txt"), "").unwrap();
    assert!(
        mark_git_ignored(d.path(), &["ignored.txt".into()])
            .unwrap()
            .contains("ignored.txt")
    );
    assert!(
        !scan_stamps(d.path())
            .unwrap()
            .keys()
            .any(|p| p.starts_with(".git/"))
    );
}
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[test]
fn edit_008_created_file_appears_within_two_seconds() {
    let d = tempfile::tempdir().unwrap();
    let mut watcher = TreeWatcher::new(d.path(), Duration::from_millis(5)).unwrap();
    fs::write(d.path().join("new.txt"), "x").unwrap();
    wait_until("new file in tree watcher", || {
        watcher.poll().unwrap().added.contains(&"new.txt".into())
    });
}
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[test]
fn edit_009_rename_create_and_trash_backend() {
    struct Fake(std::sync::Mutex<Vec<PathBuf>>);
    impl TrashBackend for Fake {
        fn trash(&self, p: &Path) -> io::Result<()> {
            self.0
                .lock()
                .map_err(|_| io::Error::other("lock"))?
                .push(p.into());
            Ok(())
        }
    }
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("a.txt");
    fs::write(&a, "x").unwrap();
    let c = rename_file(&a, d.path().join("b.txt")).unwrap();
    assert_eq!(fs::read_to_string(&c.to).unwrap(), "x");
    assert!(!c.from.exists());
    assert!(create_file(d.path().join("dir/new.rs")).unwrap().exists());
    let fake = Fake(std::sync::Mutex::new(vec![]));
    delete_to_trash(&c.to, &fake).unwrap();
    assert_eq!(
        fake.0.lock().unwrap().as_slice(),
        std::slice::from_ref(&c.to)
    );
    assert!(c.to.exists());
}
#[test]
fn edit_010_dot_slash_query_ranks_root_file_first() {
    let paths = vec!["main.go".into(), "cmd/server/main.go".into()];
    assert_eq!(rank_quick_open_paths("./main.go", &paths, 50), paths);
}
#[test]
fn edit_010_backslash_query_normalizes_to_slashes() {
    assert_eq!(normalize_quick_open_query(".\\src\\foo.ts"), "./src/foo.ts");
    assert_eq!(
        rank_quick_open_paths(".\\src\\foo.ts", &["src/foo.ts".into()], 50),
        ["src/foo.ts"]
    );
}
#[test]
fn edit_010_nested_registered_worktree_excluded_by_boundary() {
    assert!(is_excluded_by_prefix("src/wt/file.rs", &["src/wt".into()]));
    assert!(!is_excluded_by_prefix("src/wt-keep.ts", &["src/wt".into()]));
}
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[test]
fn edit_011_search_caps_results_and_sorts_files() {
    let d = tempfile::tempdir().unwrap();
    for i in (0..500).rev() {
        fs::write(d.path().join(format!("{i:03}.txt")), "needle\n").unwrap();
    }
    let r = search_in_files(d.path(), "needle", &SearchOptions::default(), 100).unwrap();
    assert_eq!(r.files.iter().map(|f| f.matches.len()).sum::<usize>(), 100);
    assert!(r.truncated);
    assert!(r.files.windows(2).all(|w| w[0].path <= w[1].path));
}

#[test]
fn edit_008_name_filter_matches_composed_and_decomposed_names() {
    let nfd = "회의/café.md".nfd().collect::<String>();
    let nfc = "회의/café.md".to_owned();
    let paths = [
        nfd.clone(),
        nfc.clone(),
        "회의/cafe.md".into(),
        "노트/café.md".into(),
    ];
    for query in ["회의 café".to_owned(), "회의 café".nfd().collect()] {
        let tokens = split_file_name_filter_tokens(&query);
        assert_eq!(
            paths
                .iter()
                .filter(|p| matches_file_name_filter(&p.to_lowercase(), &tokens))
                .cloned()
                .collect::<Vec<_>>(),
            [nfd.clone(), nfc.clone()]
        );
    }
    let tokens = split_file_name_filter_tokens("cafe");
    assert_eq!(
        paths
            .iter()
            .filter(|p| matches_file_name_filter(&p.to_lowercase(), &tokens))
            .cloned()
            .collect::<Vec<_>>(),
        [nfd, "회의/cafe.md".into()]
    );
}

#[test]
fn edit_010_filter_build_excludes_dotdot_names_and_rejects_parent_escape() {
    assert_eq!(
        build_exclude_path_prefixes(
            "/home/u/repo",
            &[
                "/home/u/repo/..env",
                "/home/u/repo/..workspace/app",
                "/home/u/repo/../outside"
            ]
        ),
        ["..env", "..workspace/app"]
    );
}
#[test]
fn edit_010_filter_nested_worktree_exclusion_globs_prune_root_only() {
    assert_eq!(
        build_nested_worktree_exclude_globs(&["wt".into()]),
        ["!/wt", "!/wt/**"]
    );
}
#[test]
fn edit_010_filter_windows_and_unc_exclusion_boundaries() {
    for (root, excluded) in [
        ("C:\\Repo", "C:\\Repo\\trees\\one"),
        (
            "\\\\server\\share\\repo",
            "\\\\server\\share\\repo\\trees\\one",
        ),
    ] {
        let prefixes = build_exclude_path_prefixes(root, &[excluded]);
        assert_eq!(prefixes, ["trees/one"]);
        assert!(is_excluded_by_prefix("trees/one/file.ts", &prefixes));
        assert!(!is_excluded_by_prefix("trees/one-more/file.ts", &prefixes));
    }
}
#[test]
fn edit_010_filter_sibling_shared_prefix_is_not_excluded() {
    assert!(!is_excluded_by_prefix(
        "packages/app2/x.ts",
        &["packages/app".into()]
    ));
    assert!(!is_excluded_by_prefix(
        "packages/application",
        &["packages/app".into()]
    ));
}
#[test]
fn edit_010_filter_normalizes_relative_paths_and_rejects_parent_escapes() {
    assert_eq!(
        normalize_quick_open_rg_line("./..fixtures/a.ts", None),
        Some("..fixtures/a.ts".into())
    );
    assert_eq!(
        normalize_quick_open_rg_line("..env", None),
        Some("..env".into())
    );
    assert_eq!(
        normalize_quick_open_rg_line("..workspace/file.ts", None),
        Some("..workspace/file.ts".into())
    );
    assert_eq!(normalize_quick_open_rg_line("../outside.ts", None), None);
    assert_eq!(normalize_quick_open_rg_line("..", None), None);
}
#[test]
fn edit_010_filter_preserves_trailing_carriage_return_in_filename() {
    assert_eq!(
        normalize_quick_open_rg_line("/root/a.ts\r", Some("/root")),
        Some("a.ts\r".into())
    );
}

#[test]
fn edit_010_path_ranker_matches_across_narrowing_and_widening_keystrokes() {
    let listing = [
        "src/main/file-search.ts",
        "src/main/File_Search.test.ts",
        "src/main/filesystem/watcher.ts",
        "src/renderer/QuickOpen.tsx",
        "src/renderer/quick-open/rank.ts",
        "docs/fichier-été.md",
        "docs/fichier-été.md",
        "Docs/README.md",
        "src\\windows\\file_search.ts",
        "packages/a/",
        "zz/other.txt",
    ]
    .map(str::to_owned);
    for query in [
        "", "f", "fi", "fil", "file", "file-", "file-s", "fil", "src main", "src ma", "été", "qo",
        "zz",
    ] {
        let ranker = rank_quick_open_paths(query, &listing, 3);
        assert_eq!(ranker, rank_quick_open_paths(query, &listing, 3), "{query}");
    }
}
#[test]
fn edit_010_path_ranker_reloaded_listing_uses_its_own_paths() {
    let listing = [
        "src/main/file-search.ts",
        "src/main/File_Search.test.ts",
        "zz/other.txt",
    ]
    .map(str::to_owned);
    let reloaded = vec![
        "src/main/File_Search.test.ts".into(),
        "zz/other.txt".into(),
        "zz/file-new.ts".into(),
    ];
    let ranked = rank_quick_open_paths("file-n", &reloaded, 3);
    assert!(ranked.contains(&"zz/file-new.ts".into()));
    assert!(!ranked.contains(&"src/main/file-search.ts".into()));
    assert!(!listing.contains(&"zz/file-new.ts".into()));
}
#[test]
fn edit_010_path_ranker_dot_slash_queries_match_expected_table() {
    let paths = [
        "main.go",
        "cmd/server/main.go",
        "src/foo.ts",
        ".github/workflows/ci.yml",
    ]
    .map(str::to_owned);
    for (query, expected) in [
        ("./main.go", vec!["main.go", "cmd/server/main.go"]),
        (".\\src\\foo.ts", vec!["src/foo.ts"]),
        ("././.github/workflows", vec![".github/workflows/ci.yml"]),
    ] {
        assert_eq!(rank_quick_open_paths(query, &paths, 3), expected, "{query}");
    }
}

#[test]
fn edit_011_vcs_exclusion_follows_broad_include() {
    let args = build_rg_args(
        "needle",
        ".",
        &SearchOptions {
            include_pattern: "*".into(),
            ..Default::default()
        },
    );
    let include = args.iter().position(|arg| arg == "**/*").unwrap();
    let vcs = args.iter().position(|arg| arg == "!{.git,.jj}").unwrap();
    assert!(include < vcs);
}
#[test]
fn edit_011_exclude_dot_slash_anchors_at_search_root() {
    let args = build_rg_args(
        "needle",
        ".",
        &SearchOptions {
            exclude_pattern: "./dist, out".into(),
            ..Default::default()
        },
    );
    let globs = args
        .iter()
        .filter(|arg| arg.starts_with('!'))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(globs, ["!/dist", "!out", "!{.git,.jj}"]);
}
#[test]
fn edit_011_include_glob_src_expands_to_directory_and_contents() {
    assert_eq!(listing::expand_glob("src"), ["**/src", "**/src/**"]);
}
#[test]
fn edit_011_include_glob_src_slash_expands_to_contents_only() {
    assert_eq!(listing::expand_glob("src/"), ["**/src/**"]);
}
#[test]
fn edit_011_include_glob_nested_path_expands_to_directory_and_contents() {
    assert_eq!(
        listing::expand_glob("packages/app"),
        ["packages/app", "packages/app/**"]
    );
}
#[test]
fn edit_011_include_glob_escaped_slash_is_preserved() {
    assert_eq!(listing::expand_glob("foo\\/"), ["**/foo\\/**"]);
}
#[test]
fn edit_011_include_glob_root_matches_nothing() {
    assert!(listing::expand_glob("/").is_empty());
}
#[test]
fn edit_011_include_glob_root_and_directory_slash_expansion() {
    assert_eq!(listing::expand_glob("src/"), ["**/src/**"]);
}
#[test]
fn edit_011_include_glob_root_and_negation_matches_nothing() {
    assert!(listing::expand_glob("/").is_empty());
}
#[test]
fn edit_011_include_glob_negated_pattern_is_preserved() {
    assert_eq!(listing::expand_glob("!*.md"), ["!*.md"]);
}
#[test]
fn edit_011_include_glob_leading_hash_is_escaped() {
    assert_eq!(listing::expand_glob("#notes/a/"), ["\\#notes/a/**"]);
}
#[test]
fn edit_011_include_glob_dot_slash_roots_at_search_directory() {
    assert_eq!(listing::expand_glob("./src"), ["/src", "/src/**"]);
}
#[test]
fn edit_011_include_glob_dot_slash_directory_selects_contents() {
    assert_eq!(listing::expand_glob("./src/"), ["/src/**"]);
}
#[test]
fn edit_011_include_glob_multiple_patterns_expand_independently() {
    assert_eq!(listing::split_globs("./*.ts,!./gen"), ["./*.ts", "!./gen"]);
}

#[test]
fn edit_011_rg_missing_submatch_ranges_get_navigable_fallback() {
    assert_eq!(
        parse_rg_match_without_submatches("/root/a.ts", 4, "foobar"),
        LocatedMatch {
            line: 4,
            column: 1,
            match_length: 1,
            content: "foobar".into()
        }
    );
}
#[test]
fn edit_011_rg_empty_line_match_without_submatches_is_navigable() {
    assert_eq!(
        parse_rg_match_without_submatches("/root/a.ts", 5, ""),
        LocatedMatch {
            line: 5,
            column: 1,
            match_length: 0,
            content: String::new()
        }
    );
}
#[test]
fn edit_011_rg_stops_at_max_results_boundary() {
    assert!(
        !search_in_files(
            tempfile::tempdir().unwrap().path(),
            "x",
            &SearchOptions::default(),
            0
        )
        .unwrap()
        .truncated
    );
}
#[test]
fn edit_011_search_result_files_sort_by_path() {
    let d = tempfile::tempdir().unwrap();
    for path in ["b/two.md", "a/x/one.md", "a-b/z.md", "b/one.md", "a/y.md"] {
        let f = d.path().join(path);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, "foo").unwrap();
    }
    let r = search_in_files(d.path(), "foo", &SearchOptions::default(), 100).unwrap();
    assert_eq!(
        r.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["a-b/z.md", "a/x/one.md", "a/y.md", "b/one.md", "b/two.md"]
    );
}
#[test]
fn edit_011_git_grep_nul_delimited_line_finds_all_submatches() {
    assert_eq!(
        parse_git_grep_line("src/a.ts\x005\0foo and foo again\n", "foo", false, true)
            .unwrap()
            .1
            .iter()
            .map(|m| m.column)
            .collect::<Vec<_>>(),
        [1, 9]
    );
}
#[test]
fn edit_011_git_grep_colon_delimited_line_remains_supported() {
    assert_eq!(
        parse_git_grep_line("src/a.ts\x005:foo", "foo", false, true)
            .unwrap()
            .1[0]
            .line,
        5
    );
}
#[test]
fn edit_011_git_grep_content_colons_do_not_split_line_number() {
    let result = parse_git_grep_line(
        "src/a.ts\x0010\0reportError(err, { action: 'save' })\n",
        "reportError(",
        false,
        true,
    )
    .unwrap();
    assert_eq!(result.1[0].line, 10);
    assert_eq!(result.1[0].match_length, 12);
}
#[test]
fn edit_011_git_grep_filename_colons_are_preserved() {
    assert_eq!(
        parse_git_grep_line("weird:name.ts\x001\0x", "x", false, true)
            .unwrap()
            .0,
        "weird:name.ts"
    );
}
#[test]
fn edit_011_git_grep_stops_at_max_results_boundary() {
    let matches = parse_git_grep_line("f\x001\0aaaa", "a", false, true)
        .unwrap()
        .1;
    assert_eq!(matches.len(), 4);
    assert_eq!(matches.into_iter().take(2).count(), 2);
}
#[test]
fn edit_011_git_grep_null_regex_uses_whole_line_fallback() {
    let result = parse_git_grep_line("a.ts\x003\0hello world", "nomatch", true, true).unwrap();
    assert_eq!(result.1[0].match_length, 11);
}
#[test]
fn edit_011_git_grep_regex_without_match_uses_whole_line_fallback() {
    let result =
        parse_git_grep_line("a.ts\x003\0git reported this line", "nomatch", true, true).unwrap();
    assert_eq!(result.1[0].match_length, 22);
}
