//! Test fixtures (feature `test-support`, Unix only): a real in-process SO supervisor over an
//! isolated config dir, with accounts backed by SO's scripted `fake-harness`.
//!
//! `so_testkit::fake_harness()` runs `cargo build -p so-harness --features test-support`, which
//! cannot work from a workspace that merely depends on SO. [`build`] locates SO's checkout via
//! `cargo metadata` and builds the binaries with `--manifest-path` instead.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

pub mod build;
mod env;

pub use env::SoTestEnv;
pub use so_testkit::{
    CLAUDE_TRANSCRIPT, WAIT_TIMEOUT, WAIT_TIMEOUT_MS, expect_stdin, first_turn, init_msg,
    ok_script, poll_until, result_msg, script, stdout_steps, write_executable,
};

/// Polls a synchronous condition until it holds or the timeout expires.
pub fn wait_until(what: &str, timeout: std::time::Duration, mut cond: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + timeout;
    while !cond() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Polls an async condition until it holds or the timeout expires.
pub async fn wait_until_async<F, Fut>(what: &str, timeout: std::time::Duration, mut cond: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    wait_until_async_result(timeout, &mut cond)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

/// Result from [`wait_until_async_result`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitTimeout;

/// Polls an async condition until it holds or the timeout expires, without panicking.
pub async fn wait_until_async_result<F, Fut>(
    timeout: std::time::Duration,
    mut cond: F,
) -> Result<(), WaitTimeout>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    while !cond().await {
        if tokio::time::Instant::now() >= deadline {
            return Err(WaitTimeout);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Ok(())
}

/// The prompt [`ok_script`] and [`idle_script`] expect on stdin.
pub const PROMPT: &str = "do the task";

/// A script that reads [`PROMPT`] and finishes successfully.
pub fn finishing_script() -> String {
    ok_script(PROMPT, &[])
}

/// A script that reads [`PROMPT`], starts a turn and then waits to be cancelled.
pub fn idle_script() -> String {
    script(&[
        expect_stdin(PROMPT),
        serde_json::json!({"stdout": first_turn()[0]}),
    ])
}
