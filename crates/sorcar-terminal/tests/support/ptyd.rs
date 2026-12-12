#[path = "home.rs"]
mod home;

use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use sorcar_terminal::client::PtydClient;
use sorcar_terminal::protocol::Endpoint;

/// Starts a real daemon with an isolated shell environment and reaps it on drop.
pub struct IsolatedPtyd {
    child: Child,
    endpoint: Endpoint,
}

impl IsolatedPtyd {
    pub async fn start(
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
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(client) = PtydClient::connect(&daemon.endpoint).await {
                return Ok((daemon, client));
            }
            if let Some(status) = daemon.child.try_wait()? {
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
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
