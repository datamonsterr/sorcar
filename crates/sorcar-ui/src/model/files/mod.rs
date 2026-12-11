//! Window-free file tree, quick-open, file operations, and text search models.
mod listing;
mod search;

pub use listing::*;
pub use search::*;

#[cfg(test)]
mod tests {
    use super::*;
    use listing::scan_stamps;
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::Duration;
    use std::time::Instant;
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    #[test]
    fn edit_008_directories_first_natural_order() {
        let mut e = vec![
            TreeEntry {
                path: "100".into(),
                name: "100".into(),
                is_directory: false,
                is_symlink: false,
                ignored: false,
            },
            TreeEntry {
                path: "9".into(),
                name: "9".into(),
                is_directory: false,
                is_symlink: false,
                ignored: false,
            },
            TreeEntry {
                path: "z".into(),
                name: "z".into(),
                is_directory: true,
                is_symlink: false,
                ignored: false,
            },
            TreeEntry {
                path: "99".into(),
                name: "99".into(),
                is_directory: false,
                is_symlink: false,
                ignored: false,
            },
        ];
        sort_tree_entries(&mut e);
        assert_eq!(
            e.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["z", "9", "99", "100"]
        );
    }
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    #[test]
    fn edit_008_gitignore_and_git_directory_handling() {
        let d = tempfile::tempdir().unwrap();
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(d.path())
            .status()
            .unwrap();
        fs::write(d.path().join(".gitignore"), "ignored.txt\n").unwrap();
        fs::write(d.path().join("ignored.txt"), "").unwrap();
        let set = mark_git_ignored(d.path(), &["ignored.txt".into()]).unwrap();
        assert!(set.contains("ignored.txt"));
        let snap = scan_stamps(d.path()).unwrap();
        assert!(!snap.keys().any(|p| p.starts_with(".git/")));
    }
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    #[test]
    fn edit_008_created_file_appears_within_two_seconds() {
        let d = tempfile::tempdir().unwrap();
        let mut w = TreeWatcher::new(d.path(), Duration::from_millis(5)).unwrap();
        let start = Instant::now();
        fs::write(d.path().join("new.txt"), "x").unwrap();
        loop {
            let diff = w.poll().unwrap();
            if diff.added.contains(&"new.txt".into()) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    #[test]
    fn edit_009_rename_create_and_trash_backend() {
        struct Fake {
            seen: std::sync::Mutex<Vec<PathBuf>>,
        }
        impl TrashBackend for Fake {
            fn trash(&self, p: &Path) -> io::Result<()> {
                self.seen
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
        let made = create_file(d.path().join("dir/new.rs")).unwrap();
        assert!(made.exists());
        let fake = Fake {
            seen: std::sync::Mutex::new(vec![]),
        };
        delete_to_trash(&c.to, &fake).unwrap();
        assert_eq!(
            fake.seen.lock().unwrap().as_slice(),
            std::slice::from_ref(&c.to)
        );
        assert!(c.to.exists());
    }
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    #[test]
    fn edit_010_dot_slash_query_ranks_root_file_first() {
        let p = vec!["main.go".into(), "cmd/server/main.go".into()];
        assert_eq!(rank_quick_open_paths("./main.go", &p, 50), p);
        assert_eq!(normalize_quick_open_query(".\\src\\foo.ts"), "src/foo.ts");
    }
    #[test]
    fn edit_010_nested_registered_worktree_excluded_by_boundary() {
        assert!(is_excluded_by_prefix("src/wt/file.rs", &["src/wt".into()]));
        assert!(!is_excluded_by_prefix("src/wt-keep.ts", &["src/wt".into()]));
    }
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    #[test]
    fn edit_011_builds_orca_ripgrep_globs() {
        let a = build_rg_args(
            "q",
            ".",
            &SearchOptions {
                include_pattern: "*".into(),
                exclude_pattern: "./dist, out".into(),
                ..Default::default()
            },
        );
        let globs = a
            .iter()
            .filter(|s| s.starts_with('!') || *s == "**/*")
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(globs, vec!["**/*", "!/dist", "!out", "!{.git,.jj}"]);
        assert!(listing::expand_glob("src").contains(&"**/src".into()));
        assert!(listing::expand_glob("src").contains(&"**/src/**".into()));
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
}
