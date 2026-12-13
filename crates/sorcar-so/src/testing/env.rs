//! [`SoTestEnv`]: an isolated SO config dir with a restartable in-process supervisor.

use std::path::{Path, PathBuf};

use std::sync::Arc;
use std::time::Duration;

use so_accounts::HostEnv;
use so_core::{Config, Paths, Platform};
use so_supervisor::transport::Endpoint;
use so_supervisor::{Supervisor, SupervisorHandle, SupervisorOptions, default_handlers};
use so_testkit::{TestEnv, write_account_toml_in, write_executable};
use tokio::sync::Mutex;

use super::build::fake_harness;
use crate::SoConfig;

struct Shared {
    env: TestEnv,
    config: Config,
    idle_exit: std::sync::Mutex<Duration>,
    handle: Mutex<Option<SupervisorHandle>>,
}

impl Shared {
    async fn start(&self) -> Result<(), String> {
        let mut slot = self.handle.lock().await;
        if let Some(old) = slot.take() {
            if !*old.state().shutdown_signal().borrow() {
                *slot = Some(old);
                return Ok(());
            }
            // It idled out; finish its shutdown before binding again.
            old.shutdown().await;
        }
        let host = HostEnv {
            home: self.env.home.clone(),
            path_var: Some("/usr/bin:/bin".into()),
            platform: Platform::current(),
        };
        let idle = *self.idle_exit.lock().unwrap_or_else(|e| e.into_inner());
        let opts = SupervisorOptions::new(
            self.env.paths.clone(),
            self.config.clone(),
            self.env.sock.clone(),
        )
        .with_idle_exit(idle)
        .with_lock_wait(Duration::ZERO)
        .with_host(host)
        .with_setup(default_handlers);
        let handle = Supervisor::start(opts).await.map_err(|e| e.to_string())?;
        *slot = Some(handle);
        Ok(())
    }
}

/// An isolated SO config dir, home, repo and socket (under a short temp dir, so the socket
/// path stays below the Unix limit) plus a supervisor that can be stopped and restarted on the
/// same socket and config.
pub struct SoTestEnv {
    shared: Arc<Shared>,
    repo: PathBuf,
}

impl Default for SoTestEnv {
    fn default() -> Self {
        Self::new()
    }
}

impl SoTestEnv {
    /// A fresh environment with no accounts and no supervisor running. The supervisor
    /// idle-exits after 10 minutes unless [`SoTestEnv::with_idle_exit`] says otherwise.
    pub fn new() -> Self {
        let env = TestEnv::new();
        let repo = env.dir.path().join("repo");
        std::fs::create_dir_all(&repo).expect("create repo dir");
        // SO reports canonical paths; on macOS /tmp is a link to /private/tmp.
        let repo = repo.canonicalize().expect("canonical repo dir");
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.email", "t@example.com"]);
        git(&repo, &["config", "user.name", "t"]);
        std::fs::write(repo.join("a.txt"), "a").expect("write a.txt");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "init"]);
        let no_key = env.dir.path().join("no-cloudflare.env");
        let mut config = Config::default();
        config.router.clef.key_file = no_key.to_string_lossy().into_owned();
        config.report.key_file = no_key.to_string_lossy().into_owned();
        // The supervisor strips its children's environment; keep coverage profiles flowing.
        config.accounts.pass_env = vec!["LLVM_PROFILE_FILE".into()];
        config.notifications.desktop = false;
        Self {
            shared: Arc::new(Shared {
                env,
                config,
                idle_exit: std::sync::Mutex::new(Duration::from_secs(600)),
                handle: Mutex::new(None),
            }),
            repo,
        }
    }

    /// Sets how long the supervisor must be client-less and run-less before it exits.
    /// Takes effect at the next start.
    #[must_use]
    pub fn with_idle_exit(self, idle: Duration) -> Self {
        *self
            .shared
            .idle_exit
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = idle;
        self
    }

    /// SO's config directory (accounts, state.db, operator token).
    pub fn paths(&self) -> &Paths {
        &self.shared.env.paths
    }

    /// The fake `$HOME` (account credential homes live in it as `.<account>`).
    pub fn home(&self) -> &Path {
        &self.shared.env.home
    }

    /// The supervisor socket.
    pub fn socket(&self) -> &Path {
        &self.shared.env.sock
    }

    /// A git repository to use as the runs' cwd.
    pub fn repo(&self) -> &Path {
        &self.repo
    }

    /// The root of the temp dir holding everything above.
    pub fn dir(&self) -> &Path {
        self.shared.env.dir.path()
    }

    /// An account of `harness` whose binary replays `script` through SO's `fake-harness`.
    pub fn write_account(&self, name: &str, harness: &str, cap: u32, script: &str) {
        self.write_scripted_account(name, harness, cap, script, "FAKE_HARNESS", &fake_harness());
    }

    /// Serve a JSONL app-server conversation on a loopback WebSocket.
    pub fn write_codex_account(&self, name: &str, cap: u32, script: &str) {
        let binary = super::build::build_so_bin("so-harness", "fake-codex", &["test-support"]);
        self.write_scripted_account(name, "codex", cap, script, "FAKE_CODEX", &binary);
    }

    fn write_scripted_account(
        &self,
        name: &str,
        harness: &str,
        cap: u32,
        script: &str,
        prefix: &str,
        binary: &Path,
    ) {
        let dir = self.dir();
        let wrapper = dir.join(format!("{name}.sh"));
        let script_path = dir.join(format!("{name}.jsonl"));
        let log = dir.join(format!("{name}.log"));
        std::fs::write(&script_path, script).expect("write fake-harness script");
        let body = format!(
            "#!/bin/sh\nexport {prefix}_SCRIPT={}\nexport {prefix}_LOG={}\nexec {} \"$@\"\n",
            script_path.display(),
            log.display(),
            binary.display()
        );
        write_executable(&wrapper, &body);
        self.write_account_binary(name, harness, cap, &wrapper);
    }

    /// An account of `harness` whose binary is the executable `binary`.
    pub fn write_account_binary(&self, name: &str, harness: &str, cap: u32, binary: &Path) {
        write_account_toml_in(self.paths(), self.home(), name, harness, binary, Some(cap));
    }

    /// Starts the supervisor in this process (no-op while one is running).
    pub async fn start_supervisor(&self) -> Result<(), String> {
        self.shared.start().await
    }

    /// Stops the supervisor and waits until its socket and lock are released.
    pub async fn stop_supervisor(&self) {
        let old = self.shared.handle.lock().await.take();
        if let Some(h) = old {
            h.shutdown().await;
        }
    }

    /// Whether a supervisor is up and has not started shutting down (e.g. by idle exit).
    pub async fn supervisor_running(&self) -> bool {
        match &*self.shared.handle.lock().await {
            Some(h) => !*h.state().shutdown_signal().borrow(),
            None => false,
        }
    }

    /// Number of clients the supervisor currently has connected.
    pub async fn connected_clients(&self) -> Option<usize> {
        let slot = self.shared.handle.lock().await;
        slot.as_ref().map(|h| h.state().connected_clients())
    }

    /// Waits until the supervisor has begun shutting down, panicking if it does not within `max`.
    pub async fn wait_supervisor_exit(&self, max: Duration) -> bool {
        super::wait_until_async_result(max, || async { !self.supervisor_running().await })
            .await
            .is_ok()
    }

    /// A client config pointing at this environment. When nothing listens, the autostart
    /// callback starts the supervisor in-process (on the current tokio runtime).
    pub fn so_config(&self) -> SoConfig {
        let shared = self.shared.clone();
        self.base_config().with_spawner(move || {
            let rt = tokio::runtime::Handle::try_current()
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            let shared = shared.clone();
            rt.spawn(async move {
                let _ = shared.start().await;
            });
            Ok(())
        })
    }

    /// A client config whose autostart always fails, as if `so` could not be run.
    pub fn so_config_failing_spawn(&self) -> SoConfig {
        self.base_config().with_spawner(|| {
            Err(std::io::Error::other(
                "test: autostart of the SO daemon is disabled",
            ))
        })
    }

    fn base_config(&self) -> SoConfig {
        SoConfig::new(
            Endpoint::new(self.socket()),
            self.paths().clone(),
            PathBuf::from("so-not-used-in-tests"),
            self.repo.clone(),
        )
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = sorcar_git::test_repo::hermetic_git()
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
