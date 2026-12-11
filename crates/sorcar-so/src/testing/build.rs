//! Building SO's test binaries (`fake-harness`, `so`) from the pinned SO checkout.
//!
//! Output goes to `<our workspace target dir>/so-test-support`, never `/tmp`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde_json::Value;

struct Layout {
    /// Root of SO's workspace (contains `Cargo.toml` and `crates/`).
    so_root: PathBuf,
    /// Where cargo builds SO's binaries.
    target_dir: PathBuf,
}

fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())
}

fn layout() -> &'static Layout {
    static LAYOUT: OnceLock<Layout> = OnceLock::new();
    LAYOUT.get_or_init(|| {
        let out = Command::new(cargo())
            .args(["metadata", "--format-version", "1"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("run cargo metadata");
        assert!(
            out.status.success(),
            "cargo metadata failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let meta: Value = serde_json::from_slice(&out.stdout).expect("parse cargo metadata");
        let target = meta["target_directory"]
            .as_str()
            .expect("metadata has target_directory");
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
        Layout {
            so_root,
            target_dir: Path::new(target).join("so-test-support"),
        }
    })
}

/// Builds `bin` of the SO workspace member `package` (a directory name under `crates/`) and
/// returns the executable path cargo reports.
pub fn build_so_bin(package: &str, bin: &str, features: &[&str]) -> PathBuf {
    let l = layout();
    let manifest = l.so_root.join("crates").join(package).join("Cargo.toml");
    let mut cmd = Command::new(cargo());
    cmd.args(["build", "--manifest-path"])
        .arg(&manifest)
        .args(["--bin", bin, "--message-format=json", "--target-dir"])
        .arg(&l.target_dir)
        .current_dir(env!("CARGO_MANIFEST_DIR"));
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
            let path = PathBuf::from(exe);
            assert!(path.exists(), "cargo reported {exe} but it is missing");
            return path;
        }
    }
    panic!("cargo build --bin {bin} reported no executable:\n{stdout}");
}

/// SO's scripted `fake-harness` (built once per test binary).
pub fn fake_harness() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| build_so_bin("so-harness", "fake-harness", &["test-support"]))
        .clone()
}

/// SO's real `so` CLI (built once per test binary).
pub fn so_binary() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| build_so_bin("so", "so", &[])).clone()
}
