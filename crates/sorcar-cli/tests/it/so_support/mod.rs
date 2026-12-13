//! Fixture: a fake SO supervisor in this process plus a real `sorcar serve` child pointed at it.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::path::Path;
use std::process::{Child, Command as StdCommand, Output, Stdio};
use std::time::{Duration, Instant};

use assert_cmd::Command;
use serde_json::Value;
use sorcar_rpc::{Profile, discovery};
use sorcar_so::testing::build::fake_harness;
use sorcar_so::testing::{SoTestEnv, write_executable};
use sorcar_terminal::client::PtydClient;
use sorcar_terminal_rpc::ptyd_endpoint;

/// `sorcar serve` over a temp profile, talking to the SO supervisor of `env`.
pub(crate) struct Fx {
    pub env: SoTestEnv,
    pub home: tempfile::TempDir,
    child: Child,
}

impl Fx {
    /// Starts the supervisor of `env` (accounts already written) and the runtime.
    pub(crate) async fn start(env: SoTestEnv) -> Self {
        ensure_ptyd();
        env.start_supervisor().await.unwrap();
        let home = tempfile::tempdir().unwrap();
        let child = StdCommand::new(assert_cmd::cargo::cargo_bin!("sorcar"))
            .arg("serve")
            .env("SORCAR_HOME", home.path())
            .env("SO_SOCKET", env.socket())
            .env("SO_CONFIG_DIR", &env.paths().config_dir)
            .current_dir(env.repo())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let fx = Self { env, home, child };
        let profile = Profile::at(fx.home.path());
        sorcar_so::testing::wait_until_async("runtime ready", Duration::from_secs(10), || async {
            discovery::read_live(&profile).is_ok()
        })
        .await;
        fx
    }

    /// Runs `sorcar <args>` in the test repo.
    pub(crate) async fn cli(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("sorcar"));
        cmd.env("SORCAR_HOME", self.home.path())
            .env("SO_SOCKET", self.env.socket())
            .env("SO_CONFIG_DIR", &self.env.paths().config_dir)
            .current_dir(self.env.repo())
            .timeout(Duration::from_secs(90))
            .args(args);
        tokio::task::spawn_blocking(move || cmd.output())
            .await
            .unwrap()
            .unwrap()
    }

    /// Runs the CLI with `--json` and returns the `result` of its single `ok` document.
    pub(crate) async fn json(&self, args: &[&str]) -> Value {
        let mut all = args.to_vec();
        all.push("--json");
        let out = self.cli(&all).await;
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let doc: Value = serde_json::from_str(stdout.trim())
            .unwrap_or_else(|e| panic!("{args:?}: {e}: {stdout} {}", stderr(&out)));
        assert_eq!(doc["ok"], true, "{args:?}: {doc}");
        doc["result"].clone()
    }

    pub(crate) fn workspace(&self) -> String {
        self.env.repo().display().to_string()
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let endpoint = ptyd_endpoint(self.home.path());
        let pid = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()?;
            runtime.block_on(async move {
                let client = PtydClient::connect(&endpoint).await.ok()?;
                let pid = client.daemon_pid();
                let _ = client.shutdown(true).await;
                Some(pid)
            })
        })
        .join()
        .ok()
        .flatten();
        if let Some(pid) = pid {
            eventually(Duration::from_secs(2), || !daemon_alive(pid));
            if daemon_alive(pid) {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &pid.to_string()])
                    .status();
            }
        }
    }
}

fn eventually(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while !condition() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    condition()
}

fn daemon_alive(pid: u32) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .map(|out| {
            let stat = String::from_utf8_lossy(&out.stdout);
            !stat.trim().is_empty() && !stat.trim().starts_with('Z')
        })
        .unwrap_or(false)
}

pub(crate) fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

pub(crate) fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

/// Replaces every string equal to `from` in `v` by `to`.
pub(crate) fn replace_text(v: &mut Value, from: &str, to: &str) {
    match v {
        Value::String(s) if s == from => *s = to.to_string(),
        Value::Array(a) => a.iter_mut().for_each(|x| replace_text(x, from, to)),
        Value::Object(o) => o.values_mut().for_each(|x| replace_text(x, from, to)),
        _ => {}
    }
}

/// A claude script that reads `expected` on stdin and replies `reply`.
pub(crate) fn reply_script(expected: &str, reply: &str) -> String {
    use sorcar_so::testing::{expect_stdin, first_turn, script, stdout_steps};
    let mut turn = first_turn();
    turn.iter_mut().for_each(|m| replace_text(m, "done", reply));
    let mut steps = vec![expect_stdin(expected)];
    steps.extend(stdout_steps(&turn));
    script(&steps)
}

/// An account whose first launch replays `first` and whose `--resume` launches replay `resume`.
pub(crate) fn write_resumable(env: &SoTestEnv, name: &str, first: &str, resume: &str) {
    let dir = env.dir();
    let first_p = dir.join(format!("{name}.first.jsonl"));
    let resume_p = dir.join(format!("{name}.resume.jsonl"));
    std::fs::write(&first_p, first).unwrap();
    std::fs::write(&resume_p, resume).unwrap();
    let wrapper = dir.join(format!("{name}.sh"));
    let body = format!(
        "#!/bin/sh\nexport FAKE_HARNESS_LOG={}\nS={}\ncase \" $* \" in\n  *\" --resume \"*) S={};;\nesac\nexport FAKE_HARNESS_SCRIPT=$S\nexec {} \"$@\"\n",
        dir.join(format!("{name}.log")).display(),
        first_p.display(),
        resume_p.display(),
        fake_harness().display()
    );
    write_executable(&wrapper, &body);
    env.write_account_binary(name, "claude", 4, &wrapper);
}

pub(crate) fn dir_of(p: &Path) -> String {
    p.display().to_string()
}

/// `terminal.list` needs `sorcar-ptyd` next to the `sorcar` binary; builds it when missing.
fn ensure_ptyd() {
    static BUILT: std::sync::Once = std::sync::Once::new();
    BUILT.call_once(|| {
        let sorcar = assert_cmd::cargo::cargo_bin!("sorcar");
        let ptyd = sorcar.with_file_name(format!("sorcar-ptyd{}", std::env::consts::EXE_SUFFIX));
        if !ptyd.is_file() {
            let status = StdCommand::new(env!("CARGO"))
                .args(["build", "-p", "sorcar-ptyd"])
                .status()
                .expect("cargo build -p sorcar-ptyd");
            assert!(status.success(), "failed to build sorcar-ptyd");
        }
    });
}
