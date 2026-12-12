//! The real [`Executor`]: runs `sorcar serve` in-process and sends every other command to the
//! running runtime over JSON-RPC.

use serde_json::{Map, Value, json};
use sorcar_rpc::{Client, Profile, RpcError, discovery};
use sorcar_runtime::RuntimeBuilder;

use crate::args::{CliError, FlagValue, ParsedArgs};
use crate::compose;
use crate::run::Executor;
use crate::spec::CommandSpec;

/// Flags the CLI consumes itself; they are never forwarded as RPC params.
const LOCAL_FLAGS: [&str; 2] = ["json", "help"];

/// Executes commands against the runtime of the profile named by `SORCAR_HOME` (or the default).
pub struct RuntimeExecutor {
    rt: tokio::runtime::Runtime,
}

impl RuntimeExecutor {
    /// Builds the executor with its own tokio runtime.
    pub fn new() -> Result<Self, CliError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| CliError::new("internal", format!("cannot start tokio: {e}")))?;
        Ok(Self { rt })
    }
}

impl Executor for RuntimeExecutor {
    fn execute(&self, spec: &CommandSpec, parsed: &ParsedArgs) -> Result<Value, CliError> {
        let profile = Profile::resolve().map_err(from_rpc)?;
        if spec.path == ["serve"] {
            return self.rt.block_on(serve(profile));
        }
        let Some(method) = spec.method else {
            return Err(CliError::new(
                "invalid_argument",
                format!("Command `{}` has no runtime method", spec.path.join(" ")),
            ));
        };
        let mut params = params_from_flags(parsed);
        // For `terminal` subcommands (except create/list), fall back to SORCAR_TERMINAL_HANDLE.
        if spec.path.first().copied() == Some("terminal")
            && !matches!(spec.path.get(1).copied(), Some("create") | Some("list"))
            && let Some(obj) = params.as_object_mut()
            && !obj.contains_key("terminal")
            && let Ok(handle) = std::env::var("SORCAR_TERMINAL_HANDLE")
            && !handle.is_empty()
        {
            obj.insert("terminal".to_string(), Value::String(handle));
        }
        // Lets the runtime resolve the `current` workspace selector.
        if let (Some(obj), Ok(cwd)) = (params.as_object_mut(), std::env::current_dir()) {
            obj.entry("cwd")
                .or_insert_with(|| Value::String(cwd.to_string_lossy().into_owned()));
        }
        self.rt.block_on(call(&profile, spec.path, method, params))
    }
}

/// Runs a headless runtime in the foreground until Ctrl-C (`sorcar serve`).
async fn serve(profile: Profile) -> Result<Value, CliError> {
    let handle = RuntimeBuilder::new(profile)
        .with_default_modules()
        .map_err(from_rpc)?
        .start()
        .await
        .map_err(from_rpc)?;
    let info = handle.info().clone();
    eprintln!(
        "sorcar runtime {} listening on {} (Ctrl-C to stop)",
        info.runtime_id, info.endpoint.path
    );
    let stopped = tokio::signal::ctrl_c().await;
    handle.shutdown().await.map_err(from_rpc)?;
    stopped.map_err(|e| CliError::new("internal", format!("cannot wait for Ctrl-C: {e}")))?;
    Ok(json!({ "runtimeId": info.runtime_id, "stopped": true }))
}

async fn call(
    profile: &Profile,
    path: &[&str],
    method: &str,
    params: Value,
) -> Result<Value, CliError> {
    let info = discovery::read_live(profile).map_err(from_rpc)?;
    let client = Client::connect(&info).await.map_err(from_rpc)?;
    match compose::run(&client, path, method, params.clone()).await {
        Some(outcome) => outcome,
        None => compose::rpc(&client, method, params).await,
    }
}

/// Turns validated flags into an RPC params object: `--x v` -> `{"x": "v"}`, switches -> `true`.
pub fn params_from_flags(parsed: &ParsedArgs) -> Value {
    let mut params = Map::new();
    for (name, value) in &parsed.flags {
        if LOCAL_FLAGS.contains(&name.as_str()) {
            continue;
        }
        let value = match value {
            FlagValue::Str(s) => Value::String(s.clone()),
            FlagValue::Switch => Value::Bool(true),
        };
        params.insert(name.clone(), value);
    }
    Value::Object(params)
}

/// Maps a runtime error to a CLI error, keeping `data` and using `data.code` as the CLI code.
pub fn from_rpc(err: RpcError) -> CliError {
    let code = err.domain_code().unwrap_or("internal").to_string();
    let mut data = err.data.unwrap_or_else(|| json!({}));
    if code == "not_running"
        && let Some(obj) = data.as_object_mut()
        && !obj.contains_key("nextSteps")
    {
        obj.insert(
            "nextSteps".into(),
            json!(["Run `sorcar serve` or open the sorcar app, then retry."]),
        );
    }
    CliError {
        code,
        message: err.message,
        data: Some(data),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sorcar_rpc::ErrorCode;
    use std::collections::BTreeMap;

    #[test]
    fn flags_become_params_without_local_switches() {
        let mut flags = BTreeMap::new();
        flags.insert("json".to_string(), FlagValue::Switch);
        flags.insert("enter".to_string(), FlagValue::Switch);
        flags.insert("text".to_string(), FlagValue::Str("ls".into()));
        let parsed = ParsedArgs {
            command_path: vec!["terminal".into(), "send".into()],
            flags,
            positional_flag_conflicts: vec![],
        };
        assert_eq!(
            params_from_flags(&parsed),
            json!({ "enter": true, "text": "ls" })
        );
    }

    #[test]
    fn not_running_error_gets_a_next_step() {
        let err = from_rpc(RpcError::new(
            ErrorCode::NotRunning,
            "sorcar is not running",
        ));
        assert_eq!(err.code, "not_running");
        assert!(err.data.and_then(|d| d.get("nextSteps").cloned()).is_some());
    }
}
