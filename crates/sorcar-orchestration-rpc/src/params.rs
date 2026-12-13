//! Lenient JSON-RPC parameter parsing for orchestration methods.

use serde_json::{Map, Value};
use sorcar_orchestration::engine::{
    AcceptInput, AskInput, CheckInput, DispatchSelector, GateCreateInput, GateResolveInput,
    InboxInput, RejectInput, ReplyInput, RunCreateInput, SendInput, TaskCancelInput,
    TaskCreateInput, TaskListInput, TaskUpdateInput, WorkerListInput, WorkerStartInput,
};
use sorcar_rpc::proto::{ErrorCode, RpcError};

use crate::errors::invalid_argument;

pub(crate) fn as_object(params: Value) -> Result<Map<String, Value>, RpcError> {
    match params {
        Value::Null => Ok(Map::new()),
        Value::Object(map) => Ok(map),
        _ => Err(RpcError::new(
            ErrorCode::InvalidParams,
            "Params must be a JSON object",
        )),
    }
}

fn kebab_to_camel(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut upper_next = false;
    for ch in key.chars() {
        if ch == '-' {
            upper_next = true;
        } else if upper_next {
            out.extend(ch.to_uppercase());
            upper_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn get_field<'a>(map: &'a Map<String, Value>, kebab: &str) -> Option<&'a Value> {
    if let Some(val) = map.get(kebab) {
        return Some(val);
    }
    if kebab.contains('-') {
        return map.get(&kebab_to_camel(kebab));
    }
    None
}

fn get_field_any<'a, 'k>(
    map: &'a Map<String, Value>,
    keys: &[&'k str],
) -> Option<(&'k str, &'a Value)> {
    for key in keys {
        if let Some(val) = get_field(map, key)
            && !val.is_null()
        {
            return Some((*key, val));
        }
    }
    None
}

pub(crate) fn opt_string(map: &Map<String, Value>, key: &str) -> Result<Option<String>, RpcError> {
    opt_string_any(map, &[key])
}

fn opt_string_any(map: &Map<String, Value>, keys: &[&str]) -> Result<Option<String>, RpcError> {
    let Some((matched, val)) = get_field_any(map, keys) else {
        return Ok(None);
    };
    match val {
        Value::String(s) => Ok(Some(s.clone())),
        _ => Err(invalid_argument(format!(
            "Invalid --{matched}: expected string"
        ))),
    }
}

fn req_string_any(
    map: &Map<String, Value>,
    keys: &[&str],
    label: &str,
) -> Result<String, RpcError> {
    opt_string_any(map, keys)?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid_argument(format!("--{label} is required")))
}

fn parse_bool(map: &Map<String, Value>, key: &str) -> Result<bool, RpcError> {
    let Some(val) = get_field(map, key) else {
        return Ok(false);
    };
    match val {
        Value::Null => Ok(false),
        Value::Bool(b) => Ok(*b),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.eq_ignore_ascii_case("true") {
                Ok(true)
            } else if trimmed.eq_ignore_ascii_case("false") {
                Ok(false)
            } else {
                Err(invalid_argument(format!(
                    "Invalid --{key}: expected boolean"
                )))
            }
        }
        _ => Err(invalid_argument(format!(
            "Invalid --{key}: expected boolean"
        ))),
    }
}

fn opt_u64(map: &Map<String, Value>, key: &str) -> Result<Option<u64>, RpcError> {
    let Some(val) = get_field(map, key) else {
        return Ok(None);
    };
    match val {
        Value::Null => Ok(None),
        Value::Number(n) => n.as_u64().map(Some).ok_or_else(|| {
            invalid_argument(format!("Invalid --{key}: expected non-negative integer"))
        }),
        Value::String(s) => s.trim().parse::<u64>().map(Some).map_err(|_| {
            invalid_argument(format!("Invalid --{key}: expected non-negative integer"))
        }),
        _ => Err(invalid_argument(format!(
            "Invalid --{key}: expected non-negative integer"
        ))),
    }
}

fn opt_usize(map: &Map<String, Value>, key: &str) -> Result<Option<usize>, RpcError> {
    let Some(val) = opt_u64(map, key)? else {
        return Ok(None);
    };
    usize::try_from(val)
        .map(Some)
        .map_err(|_| invalid_argument(format!("Invalid --{key}: integer out of range")))
}

fn opt_deps(map: &Map<String, Value>) -> Result<Option<String>, RpcError> {
    let Some(val) = get_field(map, "deps") else {
        return Ok(None);
    };
    match val {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        Value::Array(_) => serde_json::to_string(val)
            .map(Some)
            .map_err(|_| invalid_argument("Invalid --deps: must be a JSON array of task IDs")),
        _ => Err(invalid_argument(
            "Invalid --deps: must be a JSON array of task IDs",
        )),
    }
}

fn string_list(map: &Map<String, Value>, key: &str) -> Result<Vec<String>, RpcError> {
    let Some(val) = get_field(map, key) else {
        return Ok(Vec::new());
    };
    match val {
        Value::Null => Ok(Vec::new()),
        Value::String(s) => Ok(s
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect()),
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(s) = item.as_str() else {
                    return Err(invalid_argument(format!(
                        "Invalid --{key}: array entries must be strings"
                    )));
                };
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_string());
                }
            }
            Ok(out)
        }
        _ => Err(invalid_argument(format!(
            "Invalid --{key}: expected comma-separated string or array"
        ))),
    }
}

async fn text_or_file(
    map: &Map<String, Value>,
    text_key: &str,
    file_key: &str,
) -> Result<Option<String>, RpcError> {
    let text = opt_string(map, text_key)?;
    let file = opt_string(map, file_key)?;
    if text.is_some() && file.is_some() {
        return Err(invalid_argument(format!(
            "--{text_key} and --{file_key} cannot be combined"
        )));
    }
    if let Some(path) = file {
        let trimmed = path.trim();
        if trimmed == "-" {
            return Err(invalid_argument(format!(
                "--{file_key} '-' (stdin) is not supported over RPC"
            )));
        }
        if trimmed.is_empty() {
            return Err(invalid_argument(format!(
                "--{file_key} path must not be empty"
            )));
        }
        let content = tokio::fs::read_to_string(trimmed).await.map_err(|e| {
            invalid_argument(format!("Failed to read --{file_key} '{trimmed}': {e}"))
        })?;
        return Ok(Some(content));
    }
    Ok(text)
}

pub(crate) fn parse_run_create(map: &Map<String, Value>) -> Result<RunCreateInput, RpcError> {
    Ok(RunCreateInput {
        objective: opt_string(map, "objective")?.unwrap_or_default(),
        from: opt_string(map, "from")?,
        cwd: opt_string(map, "cwd")?,
    })
}

pub(crate) async fn parse_task_create(
    map: &Map<String, Value>,
) -> Result<TaskCreateInput, RpcError> {
    Ok(TaskCreateInput {
        run: opt_string(map, "run")?.map(Into::into),
        spec: text_or_file(map, "spec", "spec-file")
            .await?
            .unwrap_or_default(),
        title: opt_string_any(map, &["task-title", "title"])?,
        display_name: opt_string(map, "display-name")?,
        deps: opt_deps(map)?,
        parent: opt_string(map, "parent")?.map(Into::into),
    })
}

pub(crate) fn parse_task_list(map: &Map<String, Value>) -> Result<TaskListInput, RpcError> {
    Ok(TaskListInput {
        run: opt_string(map, "run")?.map(Into::into),
        status: opt_string(map, "status")?,
        ready: parse_bool(map, "ready")?,
    })
}

pub(crate) async fn parse_task_update(
    map: &Map<String, Value>,
) -> Result<TaskUpdateInput, RpcError> {
    Ok(TaskUpdateInput {
        run: opt_string(map, "run")?.map(Into::into),
        id: req_string_any(map, &["id"], "id")?.into(),
        status: opt_string(map, "status")?,
        result: opt_string(map, "result")?,
        note: text_or_file(map, "note", "note-file").await?,
        deps: opt_deps(map)?,
    })
}

pub(crate) fn parse_task_cancel(map: &Map<String, Value>) -> Result<TaskCancelInput, RpcError> {
    Ok(TaskCancelInput {
        run: opt_string(map, "run")?.map(Into::into),
        task: req_string_any(map, &["task", "id"], "task")?.into(),
    })
}

pub(crate) fn parse_gate_create(map: &Map<String, Value>) -> Result<GateCreateInput, RpcError> {
    Ok(GateCreateInput {
        task: req_string_any(map, &["task", "task-id"], "task")?.into(),
        question: opt_string(map, "question")?.unwrap_or_default(),
        options: string_list(map, "options")?,
    })
}

pub(crate) fn parse_gate_resolve(map: &Map<String, Value>) -> Result<GateResolveInput, RpcError> {
    Ok(GateResolveInput {
        id: req_string_any(map, &["id", "gate", "gate-id"], "id")?.into(),
        resolution: req_string_any(map, &["resolution", "answer"], "resolution")?,
    })
}

pub(crate) async fn parse_worker_start(
    map: &Map<String, Value>,
) -> Result<WorkerStartInput, RpcError> {
    Ok(WorkerStartInput {
        machine: opt_string(map, "machine")?,
        run: opt_string(map, "run")?.map(Into::into),
        task: opt_string(map, "task")?.map(Into::into),
        spec: text_or_file(map, "spec", "spec-file").await?,
        task_title: opt_string_any(map, &["task-title", "title"])?,
        deps: opt_deps(map)?,
        parent: opt_string(map, "parent")?.map(Into::into),
        worktree: opt_string(map, "worktree")?,
        harness: opt_string_any(map, &["harness", "agent"])?,
        account: opt_string(map, "account")?,
        model: opt_string(map, "model")?,
        effort: opt_string(map, "effort")?,
        name: opt_string(map, "name")?,
        retry_of: opt_string(map, "retry-of")?.map(Into::into),
        review: parse_bool(map, "review")?,
        checks: string_list(map, "checks")?,
        request_id: opt_string_any(map, &["retry-request", "request-id"])?.map(Into::into),
    })
}

pub(crate) fn parse_worker_list(map: &Map<String, Value>) -> Result<WorkerListInput, RpcError> {
    Ok(WorkerListInput {
        run: opt_string(map, "run")?.map(Into::into),
        limit: opt_usize(map, "limit")?,
    })
}

pub(crate) async fn parse_send(map: &Map<String, Value>) -> Result<SendInput, RpcError> {
    Ok(SendInput {
        run: opt_string(map, "run")?.map(Into::into),
        from: opt_string(map, "from")?,
        to: opt_string(map, "to")?,
        msg_type: opt_string_any(map, &["type", "msg-type"])?,
        subject: opt_string(map, "subject")?,
        body: text_or_file(map, "body", "body-file").await?,
        task_id: opt_string(map, "task-id")?.map(Into::into),
        dispatch_id: opt_string(map, "dispatch-id")?.map(Into::into),
        priority: opt_string(map, "priority")?,
        outcome: opt_string(map, "outcome")?,
        files_modified: string_list(map, "files-modified")?,
        report_path: opt_string(map, "report-path")?,
        request_id: opt_string_any(map, &["retry-request", "request-id"])?.map(Into::into),
    })
}

pub(crate) fn parse_ask(map: &Map<String, Value>) -> Result<AskInput, RpcError> {
    Ok(AskInput {
        run: opt_string(map, "run")?.map(Into::into),
        from: opt_string(map, "from")?,
        question: opt_string(map, "question")?.unwrap_or_default(),
        options: string_list(map, "options")?,
        timeout_ms: opt_u64(map, "timeout-ms")?,
        wait: parse_bool(map, "wait")?,
    })
}

pub(crate) async fn parse_reply(map: &Map<String, Value>) -> Result<ReplyInput, RpcError> {
    Ok(ReplyInput {
        id: req_string_any(map, &["id"], "id")?.into(),
        body: text_or_file(map, "body", "body-file")
            .await?
            .unwrap_or_default(),
    })
}

pub(crate) fn parse_check(map: &Map<String, Value>) -> Result<CheckInput, RpcError> {
    Ok(CheckInput {
        run: opt_string(map, "run")?.map(Into::into),
        peek: parse_bool(map, "peek")?,
        wait: parse_bool(map, "wait")?,
        timeout_ms: opt_u64(map, "timeout-ms")?,
        types: string_list(map, "types")?,
    })
}

pub(crate) fn parse_inbox(map: &Map<String, Value>) -> Result<InboxInput, RpcError> {
    Ok(InboxInput {
        run: opt_string(map, "run")?.map(Into::into),
        limit: opt_usize(map, "limit")?,
    })
}

pub(crate) fn parse_dispatch_selector(
    map: &Map<String, Value>,
) -> Result<DispatchSelector, RpcError> {
    Ok(DispatchSelector {
        run: opt_string(map, "run")?.map(Into::into),
        dispatch: opt_string_any(map, &["dispatch", "dispatch-id"])?.map(Into::into),
        task: opt_string_any(map, &["task", "task-id"])?.map(Into::into),
    })
}

pub(crate) fn parse_accept(map: &Map<String, Value>) -> Result<AcceptInput, RpcError> {
    Ok(AcceptInput {
        target: parse_dispatch_selector(map)?,
        merge: parse_bool(map, "merge")?,
    })
}

pub(crate) fn parse_reject(map: &Map<String, Value>) -> Result<RejectInput, RpcError> {
    Ok(RejectInput {
        target: parse_dispatch_selector(map)?,
        feedback: opt_string(map, "feedback")?.unwrap_or_default(),
    })
}
