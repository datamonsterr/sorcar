//! Embedded runtime lifecycle for the desktop application.
use sorcar_rpc::profile::Profile;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

/// Thread and shutdown signal for the embedded runtime.
pub struct EmbeddedRuntime {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}
impl EmbeddedRuntime {
    /// Starts the runtime on a dedicated thread and Tokio executor.
    pub fn start(profile: Profile) -> Result<Self, String> {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (stop, stopped) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("sorcar-runtime".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error.to_string()));
                        return;
                    }
                };
                let started = runtime.block_on(async move {
                    sorcar_runtime::RuntimeBuilder::new(profile)
                        .with_default_modules()?
                        .start()
                        .await
                });
                let handle = match started {
                    Ok(handle) => handle,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error.to_string()));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(()));
                let _ = stopped.recv();
                if let Err(error) = runtime.block_on(handle.shutdown()) {
                    eprintln!("sorcar runtime shutdown failed: {error}");
                }
            })
            .map_err(|error| error.to_string())?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(error) => {
                let _ = thread.join();
                Err(error.to_string())
            }
        }
    }
    /// Requests graceful shutdown and joins the runtime thread.
    pub fn shutdown(mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
impl Drop for EmbeddedRuntime {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn ui_001_app_embeds_runtime_and_writes_runtime_json() {
        let directory = tempfile::tempdir().expect("temporary profile");
        let profile = Profile::at(directory.path());
        let runtime = EmbeddedRuntime::start(profile.clone()).expect("runtime starts");
        assert!(profile.runtime_json().exists());
        runtime.shutdown();
        assert!(!profile.runtime_json().exists());
    }

    #[test]
    fn ui_001_app_runtime_serves_every_default_module() {
        let directory = tempfile::tempdir().expect("temporary profile");
        let profile = Profile::at(directory.path());
        let runtime = EmbeddedRuntime::start(profile.clone()).expect("runtime starts");
        let info = sorcar_rpc::discovery::read_live(&profile).expect("live runtime.json");
        let status = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio")
            .block_on(async {
                let client = sorcar_rpc::client::Client::connect(&info).await?;
                client.status().await
            })
            .expect("status.get");
        let caps: Vec<String> =
            serde_json::from_value(status["capabilities"].clone()).expect("capabilities array");
        for cap in [
            "orchestration.v1",
            "chat.v1",
            "account.v1",
            "workspace.v1",
            "terminal.v1",
        ] {
            assert!(caps.iter().any(|c| c == cap), "missing {cap} in {caps:?}");
        }
        runtime.shutdown();
    }
}
