//! Building SO's test binaries (`fake-harness`, `so`) from the pinned SO checkout.
//!
//! Output goes to `<our workspace target dir>/so-test-support`, never `/tmp`.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use serde_json::Value;

fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())
}

fn target_dir_from_executable(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .find(|ancestor| ancestor.join(".rustc_info.json").is_file())
        .map(Path::to_path_buf)
}

/// Locate our workspace target directory without invoking cargo on the cache-hit path.
fn target_dir() -> PathBuf {
    if let Some(target) = std::env::var_os("CARGO_TARGET_DIR") {
        let target = PathBuf::from(target);
        return if target.is_absolute() {
            target
        } else {
            std::env::current_dir()
                .expect("current directory")
                .join(target)
        };
    }

    let exe = std::env::current_exe().expect("current test executable");
    if let Some(target) = target_dir_from_executable(&exe) {
        return target;
    }

    metadata_layout().1
}

/// Resolve the pinned SO checkout and cargo's configured target directory.
/// Called only when a SO binary's cross-process stamp is missing or stale.
fn metadata_layout() -> (PathBuf, PathBuf) {
    let out = Command::new(cargo())
        .args(["metadata", "--format-version", "1"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::null())
        .output()
        .expect("run cargo metadata");
    assert!(
        out.status.success(),
        "cargo metadata failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta: Value = serde_json::from_slice(&out.stdout).expect("parse cargo metadata");
    let target = PathBuf::from(
        meta["target_directory"]
            .as_str()
            .expect("metadata has target_directory"),
    );
    let manifest = meta["packages"]
        .as_array()
        .and_then(|pkgs| pkgs.iter().find(|p| p["name"] == "so-supervisor"))
        .and_then(|p| p["manifest_path"].as_str())
        .expect("so-supervisor is in the dependency graph");
    // <root>/crates/so-supervisor/Cargo.toml
    let so_root = Path::new(manifest)
        .ancestors()
        .nth(3)
        .expect("so-supervisor manifest has a workspace root")
        .to_path_buf();
    assert!(
        so_root.join("Cargo.toml").exists(),
        "{} is not SO's workspace root",
        so_root.display()
    );
    (so_root, target)
}

fn stamp_name(bin: &str, features: &[&str]) -> String {
    let suffix = if features.is_empty() {
        String::new()
    } else {
        format!("-{}", features.join("-"))
    };
    format!("{bin}{suffix}.stamp")
}

fn cached_build(
    target_dir: &Path,
    bin: &str,
    features: &[&str],
    test_executable: &Path,
    build: impl FnOnce() -> PathBuf,
) -> PathBuf {
    let support_dir = target_dir.join("so-test-support");
    fs::create_dir_all(&support_dir).expect("create SO test support directory");
    let lock = File::create(support_dir.join("build.lock")).expect("open SO test build lock");
    lock.lock().expect("lock SO test build cache");

    let stamp = support_dir.join(stamp_name(bin, features));
    let test_mtime = fs::metadata(test_executable)
        .and_then(|metadata| metadata.modified())
        .expect("read test executable modification time");
    if let Ok(contents) = fs::read_to_string(&stamp) {
        let cached_exe = PathBuf::from(contents.trim_end());
        let valid = cached_exe.is_file()
            && fs::metadata(&stamp)
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|stamp_mtime| stamp_mtime > test_mtime);
        if valid {
            return cached_exe;
        }
    }

    let executable = build();
    assert!(
        executable.is_file(),
        "SO build returned missing executable {}",
        executable.display()
    );
    let mut stamp_file = File::create(&stamp).expect("create SO test binary stamp");
    writeln!(stamp_file, "{}", executable.display()).expect("write SO test binary stamp");
    executable
}

fn build_so_bin_uncached(package: &str, bin: &str, features: &[&str]) -> PathBuf {
    let (so_root, _) = metadata_layout();
    let manifest = so_root.join("crates").join(package).join("Cargo.toml");
    let output_dir = target_dir().join("so-test-support");
    let mut cmd = Command::new(cargo());
    cmd.args(["build", "--manifest-path"])
        .arg(&manifest)
        .args(["--bin", bin, "--message-format=json", "--target-dir"])
        .arg(&output_dir)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::null());
    if !features.is_empty() {
        cmd.args(["--features", &features.join(",")]);
    }
    let out = cmd.output().expect("run cargo build for an SO binary");
    assert!(
        out.status.success(),
        "cargo build --bin {bin} ({}) failed:\n{}",
        manifest.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if msg["reason"].as_str() == Some("compiler-artifact")
            && msg["target"]["name"].as_str() == Some(bin)
            && let Some(exe) = msg["executable"].as_str()
        {
            return PathBuf::from(exe);
        }
    }
    panic!("cargo build --bin {bin} reported no executable:\n{stdout}");
}

/// Builds `bin` of the SO workspace member `package` and returns its executable path.
pub fn build_so_bin(package: &str, bin: &str, features: &[&str]) -> PathBuf {
    let target = target_dir();
    let test_executable = std::env::current_exe().expect("current test executable");
    cached_build(&target, bin, features, &test_executable, || {
        build_so_bin_uncached(package, bin, features)
    })
}

/// SO's scripted `fake-harness`.
pub fn fake_harness() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| build_so_bin("so-harness", "fake-harness", &["test-support"]))
        .clone()
}

/// SO's real `so` CLI.
pub fn so_binary() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| build_so_bin("so", "so", &[])).clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn target_dir_search_finds_both_cargo_test_executable_layouts() {
        let root = target_dir().join(format!("qual-042-target-search-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let marker = root.join(".rustc_info.json");
        let deps_executable = root.join("debug/deps/test-binary");
        let build_executable = root.join("debug/build/package/hash/out/test-binary");
        fs::create_dir_all(deps_executable.parent().expect("deps executable parent"))
            .expect("create deps layout");
        fs::create_dir_all(build_executable.parent().expect("build executable parent"))
            .expect("create build layout");
        fs::write(&marker, "{}").expect("write target root marker");
        fs::write(&deps_executable, "").expect("create deps executable");
        fs::write(&build_executable, "").expect("create build executable");

        assert_eq!(
            target_dir_from_executable(&deps_executable),
            Some(root.clone())
        );
        assert_eq!(
            target_dir_from_executable(&build_executable),
            Some(root.clone())
        );

        fs::remove_dir_all(root).expect("remove target search fixture");
    }

    #[test]
    fn qual_042_so_test_binaries_are_built_once() {
        let test_executable = std::env::current_exe().expect("current test executable");
        let target = target_dir().join("qual-042-cache-test");
        let _ = fs::remove_dir_all(&target);
        let built_executable = target.join("fake-harness");
        fs::create_dir_all(&target).expect("create test cache directory");
        fs::write(&built_executable, "fake binary").expect("write fake executable");
        let builds = AtomicUsize::new(0);

        let first = cached_build(
            &target,
            "fake-harness",
            &["test-support"],
            &test_executable,
            || {
                builds.fetch_add(1, Ordering::SeqCst);
                built_executable.clone()
            },
        );
        let second = cached_build(
            &target,
            "fake-harness",
            &["test-support"],
            &test_executable,
            || {
                builds.fetch_add(1, Ordering::SeqCst);
                panic!("valid cache stamp must skip the build closure");
            },
        );

        assert_eq!(first, built_executable);
        assert_eq!(second, built_executable);
        assert_eq!(builds.load(Ordering::SeqCst), 1);
        fs::remove_dir_all(target).expect("remove test cache directory");
    }
}
