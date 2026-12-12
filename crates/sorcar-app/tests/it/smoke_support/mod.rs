#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

pub(crate) const DEADLINE: Duration = Duration::from_secs(60);

pub(crate) fn ptyd_executable() -> PathBuf {
    let current = std::env::current_exe().expect("current_exe");
    let profile = current
        .ancestors()
        .find(|p| {
            matches!(
                p.file_name().and_then(|n| n.to_str()),
                Some("debug" | "release")
            )
        })
        .expect("target profile directory");
    let candidate = profile.join(format!("sorcar-ptyd{}", std::env::consts::EXE_SUFFIX));
    if candidate.is_file() {
        return candidate;
    }
    let status = Command::new(env!("CARGO"))
        .args(["build", "-p", "sorcar-ptyd"])
        .status()
        .expect("build sorcar-ptyd");
    assert!(status.success(), "step ptyd build failed");
    assert!(
        candidate.is_file(),
        "step ptyd build: missing {}",
        candidate.display()
    );
    candidate
}

pub(crate) async fn eventually<T, F, Fut>(step: &str, mut poll: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = Instant::now() + DEADLINE;
    loop {
        if let Some(value) = poll().await {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "step {step} timed out after {DEADLINE:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub(crate) fn string<'a>(value: &'a Value, key: &str, step: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("step {step}: missing string {key}: {value}"))
}

pub(crate) fn git(repo: &Path, args: &[&str], step: &str) -> String {
    let output = sorcar_git::test_repo::hermetic_git()
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("step {step}: git {:?}: {error}", args));
    assert!(
        output.status.success(),
        "step {step}: git {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}
