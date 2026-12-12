//! TERM-014: an agent launched in a terminal uses an SO account (`so exec <account> -- ...`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::path::Path;

use sorcar_so::{AccountLaunch, exec_argv};

#[test]
fn term_014_exec_argv_uses_so_exec() {
    let args = vec!["--model".to_string(), "gpt".to_string()];
    assert_eq!(
        exec_argv(Path::new("so"), "codex-acc2", &args),
        ["so", "exec", "codex-acc2", "--", "--model", "gpt"]
    );
    assert_eq!(
        exec_argv(Path::new("/opt/so/bin/so"), "codex-acc2", &[]),
        ["/opt/so/bin/so", "exec", "codex-acc2", "--"]
    );
}

#[test]
fn term_014_account_launch_runs_so_exec() {
    let launch = AccountLaunch::new(Path::new("so"), "codex-acc2", &["resume".to_string()])
        .with_cwd("/work");
    assert_eq!(launch.program, Path::new("so"));
    assert_eq!(launch.args, ["exec", "codex-acc2", "--", "resume"]);
    assert_eq!(launch.argv(), ["so", "exec", "codex-acc2", "--", "resume"]);
    let cmd = launch.command();
    assert_eq!(cmd.get_program(), "so");
    assert_eq!(cmd.get_current_dir(), Some(Path::new("/work")));
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        ["exec", "codex-acc2", "--", "resume"]
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn term_014_exec_sets_codex_home_and_counts_active() {
    use std::process::Stdio;
    use std::time::Duration;

    use sorcar_so::SoConnection;
    use sorcar_so::testing::{SoTestEnv, build::so_binary, poll_until, write_executable};

    // Build SO's real `so` first: it can take minutes and must not stall the supervisor.
    let so = so_binary();
    let env = SoTestEnv::new();
    let marker = env.dir().join("codex-home.txt");
    // Records the environment it was launched with, then stays alive like an agent TUI.
    let agent = env.dir().join("fake-codex-agent.sh");
    write_executable(
        &agent,
        &format!(
            "#!/bin/sh\nprintf %s \"$CODEX_HOME\" > {}\nexec sleep 120\n",
            marker.display()
        ),
    );
    env.write_account_binary("codex-acc2", "codex", 3, &agent);
    env.start_supervisor().await.unwrap();
    let conn = SoConnection::new(env.so_config_failing_spawn());
    let active = |conn: SoConnection| async move {
        let list = conn.account_list().await.unwrap();
        list.accounts
            .iter()
            .find(|a| a.name == "codex-acc2")
            .map(|a| (a.active_runs, a.cap))
    };
    assert_eq!(active(conn.clone()).await, Some((0, 3)));

    let mut cmd = AccountLaunch::new(&so, "codex-acc2", &[])
        .with_cwd(env.repo())
        .command();
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", env.home())
        .env("SO_CONFIG_DIR", &env.paths().config_dir)
        .env("SO_SOCKET", env.socket())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().unwrap();

    // CODEX_HOME is the account's credential home.
    let home = poll_until(
        Duration::from_millis(50),
        || async {
            std::fs::read_to_string(&marker)
                .ok()
                .filter(|s| !s.is_empty())
        },
        || "the launched agent never wrote CODEX_HOME".to_string(),
    )
    .await;
    assert_eq!(Path::new(&home), env.home().join(".codex-acc2"));

    // The interactive session counts against the account's cap.
    poll_until(
        Duration::from_millis(50),
        || {
            let conn = conn.clone();
            async move { (active(conn).await == Some((1, 3))).then_some(()) }
        },
        || "codex-acc2 never showed one more active run".to_string(),
    )
    .await;

    child.kill().unwrap();
    child.wait().unwrap();
    poll_until(
        Duration::from_millis(50),
        || {
            let conn = conn.clone();
            async move { (active(conn).await == Some((0, 3))).then_some(()) }
        },
        || "codex-acc2 stayed active after the agent exited".to_string(),
    )
    .await;
}
