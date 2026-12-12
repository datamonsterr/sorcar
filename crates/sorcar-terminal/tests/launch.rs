//! Unix integration tests for terminal launch and shell integration.
#![cfg(unix)]
#![allow(
    clippy::expect_used,
    reason = "integration-test code: clippy.toml allow-*-in-tests covers only #[test] fns and #[cfg(test)] modules"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use sorcar_terminal::emulator::Emulator;
use sorcar_terminal::launch::{LaunchContext, LaunchRequest, build_spawn_spec};
use sorcar_terminal::session::{PtySession, SHELL_READY_MARKER_PREFIX, SpawnSpec};

struct LiveSession {
    session: PtySession,
    raw: Arc<Mutex<Vec<u8>>>,
    emulator: Arc<Mutex<Emulator>>,
}

impl LiveSession {
    fn spawn(spec: SpawnSpec) -> Self {
        let raw = Arc::new(Mutex::new(Vec::new()));
        let emulator = Arc::new(Mutex::new(Emulator::new(
            usize::from(spec.cols),
            usize::from(spec.rows),
            200,
        )));
        let raw_cb = Arc::clone(&raw);
        let emu_cb = Arc::clone(&emulator);
        let session = PtySession::spawn(
            spec,
            move |bytes| {
                if let Ok(mut guard) = raw_cb.lock() {
                    guard.extend_from_slice(bytes);
                }
                if let Ok(mut guard) = emu_cb.lock() {
                    guard.feed(bytes);
                }
            },
            |_| {},
        )
        .expect("PTY session should spawn");
        Self {
            session,
            raw,
            emulator,
        }
    }

    fn write_line(&self, line: &str) {
        let mut bytes = line.as_bytes().to_vec();
        bytes.push(b'\n');
        self.session.write(&bytes).expect("write command to PTY");
    }

    fn raw_bytes(&self) -> Vec<u8> {
        self.raw.lock().expect("raw output lock").clone()
    }

    fn raw_text(&self) -> String {
        String::from_utf8_lossy(&self.raw_bytes()).into_owned()
    }

    fn visible_text(&self) -> Vec<String> {
        self.emulator.lock().expect("emulator lock").visible_text()
    }

    fn cwd(&self) -> Option<String> {
        self.emulator
            .lock()
            .expect("emulator lock")
            .cwd()
            .map(str::to_owned)
    }

    fn wait_for_text(&self, needle: &str, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            let text = self.raw_text();
            if text.contains(needle) {
                return text;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {needle:?}; output was:\n{text:?}"
            );
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn wait_for_cwd_pred<F>(&self, timeout: Duration, pred: F) -> String
    where
        F: Fn(&str) -> bool,
    {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(cwd) = self.cwd()
                && pred(&cwd)
            {
                return cwd;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for OSC 7 cwd; last cwd={:?}, raw={:?}",
                self.cwd(),
                self.raw_text()
            );
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn close(self) {
        let _ = self.session.close(Duration::from_millis(200));
    }
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

#[cfg(unix)]
fn isolated_unix_context(
    home: &Path,
    integration_dir: &Path,
    shell: Option<&str>,
) -> LaunchContext {
    let mut ctx = LaunchContext::for_current_host(integration_dir.to_path_buf());
    ctx.parent_env
        .insert("HOME".to_owned(), home.to_string_lossy().into_owned());
    ctx.parent_env.insert(
        "XDG_CONFIG_HOME".to_owned(),
        home.join(".config").to_string_lossy().into_owned(),
    );
    ctx.parent_env.remove("ZDOTDIR");
    ctx.parent_env.remove("ENV");
    ctx.parent_env.remove("BASH_ENV");
    ctx.parent_env.remove("PROMPT_COMMAND");
    ctx.parent_env.remove("SORCAR_USER_ZDOTDIR");
    ctx.parent_env.remove("SORCAR_ZSH_WRAPPER_DIR");
    ctx.parent_env.remove("SORCAR_CLI_BIN_DIR");
    ctx.settings_shell_path = shell.map(str::to_owned);
    ctx.ready_timeout = Duration::from_secs(5);
    ctx
}

#[cfg(unix)]
fn unix_request(handle: &str, cwd: &Path) -> LaunchRequest {
    LaunchRequest {
        handle: handle.to_owned(),
        cwd: cwd.to_path_buf(),
        cols: 120,
        rows: 30,
        program: None,
        args: None,
        env: BTreeMap::new(),
        startup_command: None,
    }
}

#[cfg(unix)]
fn find_binary(name: &str) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

#[cfg(unix)]
fn write_executable_stub(dir: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    std::fs::create_dir_all(dir).expect("create cli dir");
    let path = dir.join(name);
    std::fs::write(&path, "#!/bin/sh\necho sorcar-stub\n").expect("write stub");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod stub");
    path
}

#[cfg(unix)]
fn canonical_string(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

#[test]
#[cfg(unix)]
fn term_008_launch_bash_prints_ready_marker_once_and_runs_startup_command() {
    let bash = find_binary("bash").expect("bash must be installed");
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::create_dir_all(&work).expect("create work");

    let ctx = isolated_unix_context(&home, &temp.path().join("integration"), Some(&bash));
    let mut req = unix_request("term-008-bash", &work);
    req.startup_command = Some("echo started-$((40+2))".to_owned());

    let spec = build_spawn_spec(&req, &ctx).expect("build bash spec");
    let live = LiveSession::spawn(spec);

    live.wait_for_text("started-42", Duration::from_secs(8));
    // Trigger a second prompt to confirm the ready marker is not emitted again.
    live.write_line("echo second-prompt-$((1+1))");
    let output = live.wait_for_text("second-prompt-2", Duration::from_secs(8));
    let raw = live.raw_bytes();
    live.close();

    assert_eq!(
        output.matches("started-42").count(),
        1,
        "startup command output should appear exactly once; got:\n{output:?}"
    );
    assert!(
        !contains_bytes(&raw, SHELL_READY_MARKER_PREFIX),
        "ready marker bytes leaked into output stream: {raw:?}"
    );
}

#[test]
#[cfg(unix)]
fn term_011_launch_osc7_reports_cwd_after_cd() {
    let bash = find_binary("bash").expect("bash must be installed");
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::create_dir_all(&work).expect("create work");

    let ctx = isolated_unix_context(&home, &temp.path().join("integration"), Some(&bash));
    let mut req = unix_request("term-011-osc7", &work);
    req.startup_command = Some("mkdir sub && cd sub && echo moved-$((1+1))".to_owned());

    let spec = build_spawn_spec(&req, &ctx).expect("build bash spec");
    let live = LiveSession::spawn(spec);

    live.wait_for_text("moved-2", Duration::from_secs(8));
    let reported = live.wait_for_cwd_pred(Duration::from_secs(8), |cwd| cwd.ends_with("/sub"));
    live.close();

    let expected = canonical_string(&work.join("sub"));
    let actual = canonical_string(Path::new(&reported));
    assert!(
        actual.ends_with("/sub"),
        "expected canonical cwd ending with /sub, got {actual:?}"
    );
    assert_eq!(actual, expected);
}

#[test]
fn term_011_launch_osc7_decodes_spaces_in_cwd() {
    let bash = find_binary("bash").expect("bash must be installed");
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::create_dir_all(&work).expect("create work");

    let ctx = isolated_unix_context(&home, &temp.path().join("integration"), Some(&bash));
    let mut req = unix_request("term-011-spaces", &work);
    req.startup_command = Some("mkdir 'with space' && cd 'with space'".to_owned());

    let spec = build_spawn_spec(&req, &ctx).expect("build bash spec");
    let live = LiveSession::spawn(spec);

    let reported =
        live.wait_for_cwd_pred(Duration::from_secs(8), |cwd| cwd.ends_with("/with space"));
    live.close();

    assert_eq!(
        canonical_string(Path::new(&reported)),
        canonical_string(&work.join("with space"))
    );
}

#[test]
#[cfg(unix)]
fn term_011_launch_respawn_in_recorded_cwd() {
    let bash = find_binary("bash").expect("bash must be installed");
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::create_dir_all(&work).expect("create work");

    let ctx = isolated_unix_context(&home, &temp.path().join("integration"), Some(&bash));
    let mut first_req = unix_request("term-011-first", &work);
    first_req.startup_command = Some("mkdir -p deep/sub && cd deep/sub".to_owned());

    let first_spec = build_spawn_spec(&first_req, &ctx).expect("build first spec");
    let first = LiveSession::spawn(first_spec);
    let recorded_cwd =
        first.wait_for_cwd_pred(Duration::from_secs(8), |cwd| cwd.ends_with("/deep/sub"));
    first.close();

    let mut second_req = unix_request("term-011-respawn", Path::new(&recorded_cwd));
    second_req.startup_command = Some("pwd".to_owned());
    let second_spec = build_spawn_spec(&second_req, &ctx).expect("build respawn spec");
    let second = LiveSession::spawn(second_spec);

    let expected = canonical_string(&work.join("deep/sub"));
    let output = second.wait_for_text(&expected, Duration::from_secs(8));
    second.close();

    assert!(output.contains(&expected));
}

#[test]
#[cfg(unix)]
fn term_004_launch_sorcar_cli_on_path_despite_rc_rewrite() {
    let bash = find_binary("bash").expect("bash must be installed");
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    let cli_dir = temp.path().join("cli-bin");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::create_dir_all(&work).expect("create work");
    std::fs::write(
        home.join(".bashrc"),
        "export PATH=/usr/bin:/bin\nexport SORCAR_RC_RAN=yes\n",
    )
    .expect("write .bashrc");
    let stub_path = write_executable_stub(&cli_dir, "sorcar");

    let mut ctx = isolated_unix_context(&home, &temp.path().join("integration"), Some(&bash));
    ctx.sorcar_cli_dir = Some(cli_dir);

    let mut req = unix_request("term-004-bash", &work);
    req.startup_command = Some("echo RC=$SORCAR_RC_RAN && command -v sorcar".to_owned());
    let spec = build_spawn_spec(&req, &ctx).expect("build bash spec");
    let live = LiveSession::spawn(spec);

    let expected = stub_path.to_string_lossy().into_owned();
    let output = live.wait_for_text(&expected, Duration::from_secs(8));
    live.close();

    assert!(
        output.contains("RC=yes"),
        "user .bashrc did not run:\n{output}"
    );
    assert!(output.contains(&expected));
}

#[test]
#[cfg(unix)]
fn term_004_launch_zsh_sorcar_cli_on_path_despite_rc_rewrite() {
    let Some(zsh) = find_binary("zsh") else {
        return;
    };
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    let cli_dir = temp.path().join("cli-bin");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::create_dir_all(&work).expect("create work");
    std::fs::write(
        home.join(".zshrc"),
        "export PATH=/usr/bin:/bin\nexport SORCAR_RC_RAN=yes\n",
    )
    .expect("write .zshrc");
    let stub_path = write_executable_stub(&cli_dir, "sorcar");

    let mut ctx = isolated_unix_context(&home, &temp.path().join("integration"), Some(&zsh));
    ctx.sorcar_cli_dir = Some(cli_dir);

    let mut req = unix_request("term-004-zsh", &work);
    req.startup_command = Some("echo RC=$SORCAR_RC_RAN && command -v sorcar".to_owned());
    let spec = build_spawn_spec(&req, &ctx).expect("build zsh spec");
    let live = LiveSession::spawn(spec);

    let expected = stub_path.to_string_lossy().into_owned();
    let output = live.wait_for_text(&expected, Duration::from_secs(8));
    let raw = live.raw_bytes();
    live.close();

    assert!(
        output.contains("RC=yes"),
        "user .zshrc did not run:\n{output}"
    );
    assert!(output.contains(&expected));
    assert!(!contains_bytes(&raw, SHELL_READY_MARKER_PREFIX));
}

#[test]
#[cfg(unix)]
fn term_004_launch_fish_sorcar_cli_on_path_despite_rc_rewrite() {
    let Some(fish) = find_binary("fish") else {
        return;
    };
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    let cli_dir = temp.path().join("cli-bin");
    let fish_cfg = home.join(".config").join("fish");
    std::fs::create_dir_all(&fish_cfg).expect("create fish config dir");
    std::fs::create_dir_all(&work).expect("create work");
    std::fs::write(
        fish_cfg.join("config.fish"),
        "set -gx PATH /usr/bin /bin\nset -gx SORCAR_RC_RAN yes\n",
    )
    .expect("write config.fish");
    let stub_path = write_executable_stub(&cli_dir, "sorcar");

    let mut ctx = isolated_unix_context(&home, &temp.path().join("integration"), Some(&fish));
    ctx.sorcar_cli_dir = Some(cli_dir);

    let mut req = unix_request("term-004-fish", &work);
    req.startup_command = Some("echo RC=$SORCAR_RC_RAN; and command -v sorcar".to_owned());
    let spec = build_spawn_spec(&req, &ctx).expect("build fish spec");
    let live = LiveSession::spawn(spec);

    let expected = stub_path.to_string_lossy().into_owned();
    let output = live.wait_for_text(&expected, Duration::from_secs(8));
    let raw = live.raw_bytes();
    live.close();

    assert!(
        output.contains("RC=yes"),
        "user config.fish did not run:\n{output}"
    );
    assert!(output.contains(&expected));
    assert!(!contains_bytes(&raw, SHELL_READY_MARKER_PREFIX));
}

#[test]
#[cfg(unix)]
fn term_008_launch_fish_ready_marker_and_osc7() {
    let Some(fish) = find_binary("fish") else {
        return;
    };
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::create_dir_all(&work).expect("create work");

    let ctx = isolated_unix_context(&home, &temp.path().join("integration"), Some(&fish));
    let mut req = unix_request("term-008-fish", &work);
    req.startup_command = Some("mkdir fishsub; and cd fishsub; and echo fish-ok".to_owned());

    let spec = build_spawn_spec(&req, &ctx).expect("build fish spec");
    let live = LiveSession::spawn(spec);

    live.wait_for_text("fish-ok", Duration::from_secs(8));
    let reported = live.wait_for_cwd_pred(Duration::from_secs(8), |cwd| cwd.ends_with("/fishsub"));
    let raw = live.raw_bytes();
    live.close();

    assert_eq!(
        canonical_string(Path::new(&reported)),
        canonical_string(&work.join("fishsub"))
    );
    assert!(!contains_bytes(&raw, SHELL_READY_MARKER_PREFIX));
}

#[test]
#[cfg(unix)]
fn term_008_launch_posix_sh_ready_marker_and_osc7() {
    let Some(sh) = find_binary("dash").or_else(|| find_binary("sh")) else {
        return;
    };
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::create_dir_all(&work).expect("create work");

    let ctx = isolated_unix_context(&home, &temp.path().join("integration"), Some(&sh));
    let mut req = unix_request("term-008-sh", &work);
    req.startup_command = Some("mkdir shsub && cd shsub && echo sh-$((1+1))".to_owned());

    let spec = build_spawn_spec(&req, &ctx).expect("build sh spec");
    let live = LiveSession::spawn(spec);

    live.wait_for_text("sh-2", Duration::from_secs(8));
    let reported = live.wait_for_cwd_pred(Duration::from_secs(8), |cwd| cwd.ends_with("/shsub"));
    let raw = live.raw_bytes();
    live.close();

    assert_eq!(
        canonical_string(Path::new(&reported)),
        canonical_string(&work.join("shsub"))
    );
    assert!(!contains_bytes(&raw, SHELL_READY_MARKER_PREFIX));
}

#[test]
#[cfg(unix)]
fn term_001_launch_shell_has_no_leaked_query_reply() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::create_dir_all(&work).expect("create work");

    let ctx = isolated_unix_context(&home, &temp.path().join("integration"), None);
    let req = unix_request("term-001-default", &work);
    let spec = build_spawn_spec(&req, &ctx).expect("build default shell spec");
    let live = LiveSession::spawn(spec);

    let settle_until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < settle_until {
        thread::sleep(Duration::from_millis(25));
    }
    let visible = live.visible_text().join("\n");
    live.close();

    for leaked in ["997;1n", "997;2n", ";1R", "rgb:", "[?6", "[?1;"] {
        assert!(
            !visible.contains(leaked),
            "default shell leaked query reply {leaked:?} into visible screen:\n{visible:?}"
        );
    }
}

#[test]
#[cfg(unix)]
fn term_003_launch_env_in_live_shell() {
    let bash = find_binary("bash").expect("bash must be installed");
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("create home");
    std::fs::create_dir_all(&work).expect("create work");

    let mut ctx = isolated_unix_context(&home, &temp.path().join("integration"), Some(&bash));
    ctx.parent_env.insert("NO_COLOR".to_owned(), "1".to_owned());

    let mut req = unix_request("handle-live-42", &work);
    req.startup_command = Some("env && echo ENV_DONE_$((1+1))".to_owned());
    let spec = build_spawn_spec(&req, &ctx).expect("build bash spec");
    let live = LiveSession::spawn(spec);

    let output = live.wait_for_text("ENV_DONE_2", Duration::from_secs(8));
    live.close();

    assert!(output.contains("TERM=xterm-256color"), "output:\n{output}");
    assert!(output.contains("TERM_PROGRAM=sorcar"), "output:\n{output}");
    assert!(
        output.contains("SORCAR_TERMINAL_HANDLE=handle-live-42"),
        "output:\n{output}"
    );
    assert!(!output.contains("NO_COLOR="), "NO_COLOR leaked:\n{output}");
}
