#[path = "home.rs"]
mod home;
use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use sorcar_terminal::client::PtydClient;
use sorcar_terminal::protocol::Endpoint;

/// Starts a real daemon with an isolated shell environment and reaps it on drop.
pub(crate) struct IsolatedPtyd {
    child: Child,
    endpoint: Endpoint,
}

impl IsolatedPtyd {
    pub(crate) async fn start(
        exe: &Path,
        endpoint: Endpoint,
        home: &Path,
    ) -> io::Result<(Self, PtydClient)> {
        std::fs::create_dir_all(home)?;
        let mut cmd = Command::new(exe);
        cmd.arg("--endpoint")
            .arg(endpoint.to_string())
            .envs(home::home_env(home))
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        #[cfg(unix)]
        cmd.env("SHELL", "/bin/sh")
            .env_remove("ENV")
            .env_remove("BASH_ENV");
        let mut daemon = Self {
            child: cmd.spawn()?,
            endpoint,
        };
        let client =
            eventually(&mut daemon.child, &daemon.endpoint, Duration::from_secs(10)).await?;
        Ok((daemon, client))
    }
}

impl Drop for IsolatedPtyd {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let endpoint = self.endpoint.clone();
        let _ = std::thread::spawn(move || {
            if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                runtime.block_on(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(2), async {
                        if let Ok(client) = PtydClient::connect(&endpoint).await {
                            let _ = client.shutdown(true).await;
                        }
                    })
                    .await;
                });
            }
        })
        .join();
        wait_until(Duration::from_secs(2), || {
            matches!(self.child.try_wait(), Ok(Some(_)))
        });
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn eventually(
    child: &mut Child,
    endpoint: &Endpoint,
    timeout: Duration,
) -> io::Result<PtydClient> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(client) = PtydClient::connect(endpoint).await {
            return Ok(client);
        }
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(format!(
                "sorcar-ptyd exited with {status}"
            )));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "starting sorcar-ptyd",
            ));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while !condition() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    condition()
}
