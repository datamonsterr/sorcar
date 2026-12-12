//! Stage, unstage and discard (GIT-005, GIT-006).

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Component, Path, PathBuf};

use sorcar_core::error::Result;
use sorcar_core::{CoreError, ErrorCode};

use crate::Git;

const STDIN_PATHS: [&str; 3] = ["--pathspec-from-file=-", "--pathspec-file-nul", "--"];
const EMPTY_BLOBS: [&[u8]; 2] = [
    b"e69de29bb2d1d6434b8b29ae775ad8c2e48c5391",
    b"473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813",
];

/// Stages the selected literal paths, relative to the runner's working directory.
///
/// If any selection includes an unresolved conflict, the entire request is refused.
pub fn stage(git: &Git, paths: &[impl AsRef<Path>]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let input = encode_paths(paths)?;
    // ls-files does not accept pathspecs on stdin. Read the conflict entries once
    // and check them against both exact selections and selected directory prefixes.
    let unmerged = git.run_bytes(["ls-files", "-u", "-z", "--"])?;
    if !unmerged.is_empty() {
        let selected: HashSet<_> = records(&input).collect();
        for entry in records(&unmerged).filter_map(parse_index_entry) {
            if selected.contains(entry.path)
                || selected.contains(b".".as_slice())
                || entry
                    .path
                    .iter()
                    .enumerate()
                    .any(|(index, byte)| *byte == b'/' && selected.contains(&entry.path[..index]))
            {
                return Err(unmerged_path(entry.path));
            }
        }
    }
    git.run_with_stdin(
        ["--literal-pathspecs", "add"]
            .into_iter()
            .chain(STDIN_PATHS),
        &input,
    )?;
    Ok(())
}

/// Unstages the selected literal paths, preserving their worktree contents.
pub fn unstage(git: &Git, paths: &[impl AsRef<Path>]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let input = encode_paths(paths)?;
    // A path-limited reset on an unborn branch uses an empty tree, removing
    // only the selected index entries and keeping any newer worktree content.
    git.run_with_stdin(
        ["--literal-pathspecs", "reset", "--quiet"]
            .into_iter()
            .chain(STDIN_PATHS),
        &input,
    )?;
    Ok(())
}

/// Discards unstaged changes at a literal path relative to the runner's working directory.
///
/// Tracked content is restored from the index. Untracked and intent-to-add files
/// are removed. The root, paths outside it, and paths through symlink parents are rejected.
pub fn discard(git: &Git, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    let relative = validate_discard_path(git.cwd(), path, is_symlink)?;
    let git_path = git_path(&relative);
    let query = |args: &[&str]| {
        git.run_bytes(
            [OsStr::new("--literal-pathspecs")]
                .into_iter()
                .chain(args.iter().map(OsStr::new))
                .chain([OsStr::new("--"), git_path.as_os_str()]),
        )
    };

    let tracked = query(&["ls-files", "--stage", "-z"])?;
    let mut intent_candidate = None;
    for entry in records(&tracked).filter_map(parse_index_entry) {
        if entry.stage != b"0" {
            return Err(unmerged_path(entry.path));
        }
        if entry.path == git_path.as_encoded_bytes() && EMPTY_BLOBS.contains(&entry.oid) {
            intent_candidate = Some(entry.mode);
        }
    }
    if !tracked.is_empty() {
        let cached_diff = |intent_visibility| {
            query(&[
                "diff",
                "--cached",
                intent_visibility,
                "--no-renames",
                "--name-status",
                "-z",
            ])
        };
        // A regular staged empty file also points to the empty blob. Compare the
        // two cached diffs to identify intent-to-add even when the file is missing
        // or it recreates a staged deletion.
        if let Some(mode) = intent_candidate
            && cached_diff("--ita-visible-in-index")? != cached_diff("--ita-invisible-in-index")?
        {
            let full_path = query(&["ls-files", "--full-name", "-z"])?;
            if let Some(full_path) = records(&full_path).next() {
                remove_empty_index_entry(git, full_path, mode)?;
            }
        } else {
            query(&["restore", "--worktree", "--no-recurse-submodules"])?;
            return Ok(());
        }
    }

    // Git clean checks the live index and does not traverse symlinked directories.
    validate_discard_path(git.cwd(), path, is_symlink)?;
    query(&["clean", "-ffdx"])?;
    Ok(())
}

fn records(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|&byte| byte == 0)
        .filter(|part| !part.is_empty())
}

struct IndexEntry<'a> {
    mode: &'a [u8],
    oid: &'a [u8],
    stage: &'a [u8],
    path: &'a [u8],
}

fn parse_index_entry(record: &[u8]) -> Option<IndexEntry<'_>> {
    let mut fields = record.splitn(2, |&byte| byte == b'\t');
    let mut header = fields.next()?.split(|&byte| byte == b' ');
    Some(IndexEntry {
        mode: header.next()?,
        oid: header.next()?,
        stage: header.next()?,
        path: fields.next()?,
    })
}

fn unmerged_path(path: &[u8]) -> CoreError {
    CoreError::new(
        ErrorCode::Conflict,
        format!("Unresolved conflict at {:?}", String::from_utf8_lossy(path)),
    )
}

fn encode_paths(paths: &[impl AsRef<Path>]) -> Result<Vec<u8>> {
    let mut input = Vec::new();
    for path in paths {
        let path = relative_path(path.as_ref())?;
        let git_path = if path.as_os_str().is_empty() {
            OsString::from(".")
        } else {
            git_path(&path)
        };
        input.extend_from_slice(git_path.as_encoded_bytes());
        input.push(0);
    }
    Ok(input)
}

fn git_path(path: &Path) -> OsString {
    let mut joined = OsString::new();
    for part in path {
        if !joined.is_empty() {
            joined.push("/");
        }
        joined.push(part);
    }
    joined
}

fn invalid_path(path: &Path, reason: &str) -> CoreError {
    CoreError::new(
        ErrorCode::InvalidArgument,
        format!("Path {path:?} {reason}"),
    )
}

fn relative_path(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() || path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(invalid_path(path, "is empty or contains a NUL byte"));
    }
    let mut relative = PathBuf::new();
    for component in path.components() {
        match component {
            // On Windows, a component such as "C:file" may be parsed as a
            // drive-relative path when passed on its own to PathBuf::push.
            Component::Normal(part)
                if matches!(
                    Path::new(part).components().next(),
                    Some(Component::Normal(_))
                ) =>
            {
                relative.push(part);
            }
            Component::CurDir => {}
            _ => {
                return Err(invalid_path(
                    path,
                    "must be relative with no parent components",
                ));
            }
        }
    }
    Ok(relative)
}

fn validate_discard_path(
    root: &Path,
    path: &Path,
    mut probe_symlink: impl FnMut(&Path) -> io::Result<bool>,
) -> Result<PathBuf> {
    let relative = relative_path(path)?;
    let Some(parent) = relative.parent() else {
        return Err(invalid_path(path, "identifies the worktree root"));
    };
    let mut prefix = root.to_path_buf();
    for part in parent {
        prefix.push(part);
        if probe_symlink(&prefix)? {
            return Err(invalid_path(path, "has a symlinked parent directory"));
        }
    }
    Ok(relative)
}

fn is_symlink(path: &Path) -> io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata.file_type().is_symlink()),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

fn remove_empty_index_entry(git: &Git, path: &[u8], mode: &[u8]) -> Result<()> {
    // A cached deletion patch checks that the entry is still empty under Git's
    // index lock. A file staged with real content after our query is preserved.
    let mut patch = b"diff --git ".to_vec();
    append_patch_path(&mut patch, b"a/", path);
    patch.push(b' ');
    append_patch_path(&mut patch, b"b/", path);
    patch.extend_from_slice(b"\ndeleted file mode ");
    patch.extend_from_slice(mode);
    patch.push(b'\n');
    git.run_with_stdin(["apply", "--cached", "-"], &patch)?;
    Ok(())
}

fn append_patch_path(patch: &mut Vec<u8>, prefix: &[u8], path: &[u8]) {
    patch.push(b'"');
    patch.extend_from_slice(prefix);
    for &byte in path {
        match byte {
            b'\\' | b'"' => patch.extend_from_slice(&[b'\\', byte]),
            b' '..=b'~' => patch.push(byte),
            _ => patch.extend_from_slice(&[
                b'\\',
                b'0' + (byte >> 6),
                b'0' + ((byte >> 3) & 7),
                b'0' + (byte & 7),
            ]),
        }
    }
    patch.push(b'"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_repo::{TestRepo, dunce};

    #[test]
    fn git_005_stages_modified_file() {
        let repo = TestRepo::with_commit();
        repo.write("src/index.ts", "original\n");
        repo.commit_all("Add source");
        repo.write("src/index.ts", "modified\n");

        let path = Path::new("src").join("index.ts");
        stage(&repo.runner(), &[&path]).unwrap();

        assert_eq!(
            repo.git(&["diff", "--cached", "--name-only"]),
            "src/index.ts"
        );
        assert_eq!(repo.git(&["status", "--porcelain"]), "M  src/index.ts");
        unstage(&repo.runner(), &[&path]).unwrap();
        assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
        assert_eq!(repo.git(&["status", "--porcelain"]), " M src/index.ts");
    }

    #[test]
    fn git_005_unstages_only_selected_paths_in_unborn_repo() {
        let repo = TestRepo::empty();
        repo.write("selected.txt", "selected\n");
        repo.write("keep.txt", "keep\n");
        stage(&repo.runner(), &["selected.txt", "keep.txt"]).unwrap();
        repo.write("selected.txt", "updated after staging\n");

        unstage(&repo.runner(), &["selected.txt"]).unwrap();

        assert_eq!(repo.git(&["ls-files", "-z"]), "keep.txt\0");
        assert_eq!(repo.read("selected.txt"), "updated after staging\n");
    }

    #[test]
    fn git_005_stages_and_unstages_literal_path_batches() {
        let repo = TestRepo::empty();
        let paths = ["-leading.txt", "a[1].txt", "with space.txt"];
        for path in paths.into_iter().chain(["a1.txt"]) {
            repo.write(path, "contents\n");
        }

        stage(&repo.runner(), &paths).unwrap();
        assert_eq!(
            repo.git(&["ls-files", "-z"]),
            "-leading.txt\0a[1].txt\0with space.txt\0"
        );
        unstage(&repo.runner(), &paths).unwrap();
        assert_eq!(repo.git(&["ls-files", "-z"]), "");
    }

    #[test]
    fn git_005_refuses_conflicts_without_changing_index() {
        let repo = TestRepo::with_commit();
        repo.write("src/conflict.txt", "base\n");
        repo.commit_all("Add file to conflict");
        repo.git(&["switch", "-c", "other"]);
        repo.write("src/conflict.txt", "theirs\n");
        repo.commit_all("Other change");
        repo.git(&["switch", "main"]);
        repo.write("src/conflict.txt", "ours\n");
        repo.commit_all("Our change");
        let merged = repo.runner().output(["merge", "other"]).unwrap();
        assert!(!merged.status.success());
        let unmerged = repo.git(&["ls-files", "-u", "-z"]);
        assert!(!unmerged.is_empty());
        let index = repo.path.join(".git").join("index");
        let before = std::fs::read(&index).unwrap();
        repo.write("unrelated.txt", "untracked\n");

        for requested in ["src/conflict.txt", "src", "."] {
            let error = stage(&repo.runner(), &["unrelated.txt", requested]).unwrap_err();
            assert_eq!(error.code(), ErrorCode::Conflict);
            assert_eq!(std::fs::read(&index).unwrap(), before);
        }
        stage(&repo.runner(), &["unrelated.txt"]).unwrap();
        assert_eq!(repo.git(&["ls-files", "-u", "-z"]), unmerged);
    }

    #[test]
    fn git_006_restores_worktree_from_index() {
        let repo = TestRepo::with_commit();
        repo.write("file.txt", "committed\n");
        repo.commit_all("Add file");
        repo.write("file.txt", "staged\n");
        stage(&repo.runner(), &["file.txt"]).unwrap();
        repo.write("file.txt", "working\n");

        discard(&repo.runner(), "file.txt").unwrap();

        assert_eq!(repo.read("file.txt"), "staged\n");
        assert_eq!(repo.git(&["show", ":file.txt"]), "staged");
        assert_eq!(repo.git(&["status", "--porcelain"]), "M  file.txt");
    }

    #[test]
    fn git_006_removes_intent_to_add_and_leaves_status_clean() {
        let repo = TestRepo::with_commit();
        let intent_to_add = "sub dir/é[1].txt";
        let missing = "sub dir/missing.txt";
        repo.write(intent_to_add, "new\n");
        repo.write(missing, "another new file\n");
        repo.git(&[
            "--literal-pathspecs",
            "add",
            "-N",
            "--",
            intent_to_add,
            missing,
        ]);
        std::fs::remove_file(repo.path.join(missing)).unwrap();
        let subdirectory = Git::new(repo.path.join("sub dir"));

        discard(&subdirectory, "é[1].txt").unwrap();
        assert!(!repo.path.join(intent_to_add).exists());
        discard(&subdirectory, "missing.txt").unwrap();
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn git_006_restores_a_staged_empty_file() {
        let repo = TestRepo::with_commit();
        repo.write("empty.txt", "");
        stage(&repo.runner(), &["empty.txt"]).unwrap();
        repo.write("empty.txt", "modified\n");

        discard(&repo.runner(), "empty.txt").unwrap();

        assert_eq!(repo.read("empty.txt"), "");
        assert_eq!(repo.git(&["status", "--porcelain"]), "A  empty.txt");
    }

    #[test]
    fn git_006_discard_preserves_a_staged_deletion() {
        let repo = TestRepo::with_commit();
        repo.git(&["rm", "--", "README.md"]);
        repo.write("README.md", "recreated\n");
        repo.git(&["add", "-N", "--", "README.md"]);

        discard(&repo.runner(), "README.md").unwrap();

        assert!(!repo.path.join("README.md").exists());
        assert_eq!(repo.git(&["status", "--porcelain"]), "D  README.md");
    }

    #[test]
    fn git_006_rejects_empty_root_and_outside_targets() {
        let repo = TestRepo::with_commit();
        repo.write("README.md", "working\n");
        let outside = dunce(repo.dir.path()).join("outside.txt");
        std::fs::write(&outside, "keep outside\n").unwrap();

        for requested in [
            PathBuf::from(""),
            PathBuf::from("."),
            Path::new("child").join(".."),
            repo.path.clone(),
            Path::new("..").join("outside.txt"),
            outside.clone(),
        ] {
            assert_eq!(
                discard(&repo.runner(), requested).unwrap_err().code(),
                ErrorCode::InvalidArgument
            );
        }
        assert_eq!(repo.read("README.md"), "working\n");
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep outside\n");
    }

    #[test]
    fn git_006_rejects_a_symlinked_parent() {
        let repo = TestRepo::with_commit();
        let outside = repo.path.with_file_name("outside");
        std::fs::create_dir(&outside).unwrap();
        let outside_file = outside.join("keep.txt");
        std::fs::write(&outside_file, "keep outside\n").unwrap();
        let link = repo.path.join("link");
        let child = Path::new("link").join("keep.txt");

        // Exercise the refusal even when Windows does not grant symlink privileges.
        let error =
            validate_discard_path(&repo.path, &child, |prefix| Ok(prefix == link)).unwrap_err();
        assert_eq!(error.code(), ErrorCode::InvalidArgument);
        assert!(error.to_string().contains("symlinked parent directory"));

        #[cfg(unix)]
        let created = std::os::unix::fs::symlink(&outside, &link);
        #[cfg(windows)]
        let created = std::os::windows::fs::symlink_dir(&outside, &link);
        #[cfg(any(unix, windows))]
        if created.is_ok() {
            let error = discard(&repo.runner(), &child).unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidArgument);
            assert!(error.to_string().contains("symlinked parent directory"));
            discard(&repo.runner(), "link").unwrap();
            assert!(std::fs::symlink_metadata(&link).is_err());
        }
        assert_eq!(
            std::fs::read_to_string(outside_file).unwrap(),
            "keep outside\n"
        );
    }

    #[test]
    fn git_006_discards_only_the_literal_target() {
        let repo = TestRepo::with_commit();
        repo.write("a[1].txt", "selected\n");
        repo.write("a1.txt", "other\n");

        discard(&repo.runner(), "a[1].txt").unwrap();
        assert!(!repo.path.join("a[1].txt").exists());
        assert_eq!(repo.read("a1.txt"), "other\n");

        repo.write("a[1].txt", "committed\n");
        repo.commit_all("Add literal name and neighbor");
        repo.write("a[1].txt", "selected\n");
        repo.write("a1.txt", "keep these changes\n");

        discard(&repo.runner(), "a[1].txt").unwrap();
        assert_eq!(repo.read("a[1].txt"), "committed\n");
        assert_eq!(repo.read("a1.txt"), "keep these changes\n");
    }

    #[test]
    fn git_006_preserves_content_staged_before_intent_entry_removal() {
        let repo = TestRepo::with_commit();
        repo.write("new.txt", "staged while discard was running\n");
        stage(&repo.runner(), &["new.txt"]).unwrap();
        let original = repo.git(&["ls-files", "--stage", "-z"]);

        assert!(remove_empty_index_entry(&repo.runner(), b"new.txt", b"100644").is_err());
        assert_eq!(repo.git(&["ls-files", "--stage", "-z"]), original);
    }
}
