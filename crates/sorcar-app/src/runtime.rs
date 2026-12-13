//! Embedded runtime lifecycle for the desktop application.
use sorcar_rpc::profile::Profile;
use sorcar_runtime::LocalClient;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use tokio::runtime::Handle;

/// Thread and shutdown signal for the embedded runtime.
pub(crate) struct EmbeddedRuntime {
    tokio: Handle,
    client: LocalClient,
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}
impl EmbeddedRuntime {
    /// Starts the runtime on a dedicated thread and Tokio executor.
    pub(crate) fn start(profile: Profile) -> Result<Self, String> {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (stop, stopped) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("sorcar-runtime".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .worker_threads(2)
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error.to_string())); // ignore: startup caller already exited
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
                        let _ = ready_tx.send(Err(error.to_string())); // ignore: startup caller already exited
                        return;
                    }
                };
                let _ = ready_tx.send(Ok((runtime.handle().clone(), handle.local_client()))); // ignore: startup caller already exited
                let _ = stopped.recv(); // ignore: a disconnected sender also requests shutdown
                if let Err(error) = runtime.block_on(handle.shutdown()) {
                    eprintln!("sorcar runtime shutdown failed: {error}");
                }
            })
            .map_err(|error| error.to_string())?;
        match ready_rx.recv() {
            Ok(Ok((tokio, client))) => Ok(Self {
                tokio,
                client,
                stop,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join(); // ignore: the startup or shutdown outcome is already known
                Err(error)
            }
            Err(error) => {
                let _ = thread.join(); // ignore: the startup or shutdown outcome is already known
                Err(error.to_string())
            }
        }
    }
    pub(crate) fn tokio(&self) -> &Handle {
        &self.tokio
    }

    pub(crate) fn client(&self) -> LocalClient {
        self.client.clone()
    }

    /// Requests graceful shutdown and joins the runtime thread.
    pub(crate) fn shutdown(self) {
        drop(self);
    }
}
impl Drop for EmbeddedRuntime {
    fn drop(&mut self) {
        let _ = self.stop.send(()); // ignore: a disconnected receiver has already stopped
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            eprintln!("sorcar runtime thread panicked");
        }
    }
}

#[cfg(test)]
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
        let status = runtime
            .tokio()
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
