//! Commands that combine several runtime calls or reshape a reply: `status`, `chat start`,
//! `chat list`, `chat wait` and `account list`. The pure parts are unit tested here.

use serde_json::{Map, Value, json};
use sorcar_rpc::{CallOptions, Client};

use crate::args::CliError;
use crate::runtime_exec::from_rpc;

/// Longest last reply `chat list` shows, in UTF-16 code units.
pub const REPLY_UNITS: usize = 200;

/// One runtime call over an open connection.
pub async fn rpc(client: &Client, method: &str, params: Value) -> Result<Value, CliError> {
    client
        .call(method, params, CallOptions::default())
        .await
        .map_err(from_rpc)
}

/// Runs the commands of this module; `None` means `path` is a plain one-call command.
pub async fn run(
    client: &Client,
    path: &[&str],
    method: &str,
    params: Value,
) -> Option<Result<Value, CliError>> {
    Some(match path {
        ["status"] => status(client, method, params).await,
        ["chat", "start"] => chat_start(client, method, params).await,
        ["chat", "list"] => chat_list(client, method, params).await,
        ["chat", "wait"] => chat_wait(client, method, params).await,
        ["account", "list"] => account_list(client, method, params).await,
        _ => return None,
    })
}

/// Cuts `text` to at most `max` UTF-16 code units. A character that would straddle the limit
/// (an emoji is two units) is dropped whole, and so is a joiner left dangling at the cut.
pub fn cut_utf16(text: &str, max: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in text.chars() {
        units += c.len_utf16();
        if units > max {
            break;
        }
        out.push(c);
    }
    if out.len() < text.len() && out.ends_with('\u{200d}') {
        out.pop();
    }
    out
}

/// The text of the last assistant block of a chat view.
pub fn last_reply(view: &Value) -> Option<String> {
    view.get("items")?
        .as_array()?
        .iter()
        .rev()
        .find_map(|item| item.get("Assistant")?.get("text")?.as_str())
        .map(str::to_string)
}

async fn chat_start(client: &Client, method: &str, params: Value) -> Result<Value, CliError> {
    let mut reply = rpc(client, method, params).await?;
    let chat = reply["chatId"].as_str().unwrap_or_default().to_string();
    let shown = rpc(client, "chat.show", json!({ "chat": chat })).await.ok();
    let run_id = shown.map_or(Value::Null, |s| s["runId"].clone());
    if let Some(obj) = reply.as_object_mut() {
        obj.insert("runId".into(), run_id);
    }
    Ok(reply)
}

async fn chat_list(client: &Client, method: &str, params: Value) -> Result<Value, CliError> {
    let mut reply = rpc(client, method, params).await?;
    if let Some(chats) = reply.get_mut("chats").and_then(Value::as_array_mut) {
        for chat in chats {
            let id = chat["id"].clone();
            let view = rpc(client, "chat.view", json!({ "chat": id })).await.ok();
            let last = view.as_ref().and_then(last_reply);
            if let Some(obj) = chat.as_object_mut() {
                obj.insert(
                    "state".into(),
                    obj.get("status").cloned().unwrap_or_default(),
                );
                obj.insert(
                    "lastReply".into(),
                    last.map_or(Value::Null, |t| json!(cut_utf16(&t, REPLY_UNITS))),
                );
            }
        }
    }
    Ok(reply)
}

async fn chat_wait(client: &Client, method: &str, params: Value) -> Result<Value, CliError> {
    let mut reply = rpc(client, method, params).await?;
    if reply["timedOut"] == json!(true) {
        return Err(CliError::new("timeout", "chat wait timed out"));
    }
    let last = last_reply(&reply["view"]);
    if let Some(obj) = reply.as_object_mut() {
        obj.insert("reply".into(), last.map_or(Value::Null, Value::String));
    }
    Ok(reply)
}

/// Adds `enabled` (the inverse of `disabled`) to every account row.
pub fn with_enabled(mut view: Value) -> Value {
    if let Some(rows) = view.get_mut("rows").and_then(Value::as_array_mut) {
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            let disabled = row
                .get("disabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            row.insert("enabled".into(), json!(!disabled));
        }
    }
    view
}

async fn account_list(client: &Client, method: &str, params: Value) -> Result<Value, CliError> {
    Ok(with_enabled(rpc(client, method, params).await?))
}

/// Number of entries in a list reply that is either an array or `{ key: [...] }`.
pub fn count(list: &Value, key: &str) -> usize {
    list.as_array()
        .or_else(|| list.get(key).and_then(Value::as_array))
        .map_or(0, Vec::len)
}

/// Builds the `status` document from the runtime status and the other replies.
pub fn status_summary(
    status: &Value,
    so: &Value,
    workspaces: Option<usize>,
    terminals: Option<usize>,
) -> Value {
    let daemon = &so["daemon"];
    let connected = daemon["connected"].as_bool().unwrap_or(false);
    let mut out: Map<String, Value> = status.as_object().cloned().unwrap_or_default();
    out.insert("appVersion".into(), status["version"].clone());
    out.insert(
        "so".into(),
        json!({
            "state": if connected { "connected" } else { "unavailable" },
            "connected": connected,
            "version": daemon["version"],
            "warning": daemon["warning"],
        }),
    );
    out.insert("workspaces".into(), json!(workspaces));
    out.insert("terminals".into(), json!(terminals));
    out.insert("activeRuns".into(), daemon["active_runs"].clone());
    Value::Object(out)
}

async fn status(client: &Client, method: &str, params: Value) -> Result<Value, CliError> {
    let status = rpc(client, method, params).await?;
    // A runtime without the agents, workspace or terminal module still reports its own status.
    let so = rpc(client, "so.status", json!({}))
        .await
        .unwrap_or_default();
    let workspaces = rpc(client, "workspace.list", json!({})).await;
    let terminals = rpc(client, "terminal.list", json!({})).await;
    Ok(status_summary(
        &status,
        &so,
        workspaces.ok().map(|l| count(&l, "workspaces")),
        terminals.ok().map(|l| count(&l, "terminals")),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_never_splits_an_emoji() {
        let text = format!("{}😀tail", "a".repeat(199));
        let cut = cut_utf16(&text, 200);
        assert_eq!(cut, "a".repeat(199));
        let text = format!("{}😀tail", "a".repeat(198));
        let cut = cut_utf16(&text, 200);
        assert_eq!(cut.encode_utf16().count(), 200);
        assert!(cut.ends_with('😀'));
        assert_eq!(cut_utf16("short", 200), "short");
    }

    #[test]
    fn cut_drops_a_dangling_joiner() {
        let text = format!("{}👨\u{200d}👩", "a".repeat(197));
        assert_eq!(cut_utf16(&text, 200), format!("{}👨", "a".repeat(197)));
    }

    #[test]
    fn last_reply_is_the_final_assistant_block() {
        let view = json!({ "items": [
            { "Assistant": { "id": "1", "text": "first" } },
            { "User": { "id": "2", "text": "u" } },
            { "Assistant": { "id": "3", "text": "last" } },
            { "Tool": { "id": "4", "label": "Bash" } },
        ] });
        assert_eq!(last_reply(&view).as_deref(), Some("last"));
        assert_eq!(last_reply(&json!({ "items": [] })), None);
    }

    #[test]
    fn rows_gain_enabled() {
        let view = with_enabled(json!({ "rows": [{ "disabled": true }, { "disabled": false }] }));
        assert_eq!(view["rows"][0]["enabled"], json!(false));
        assert_eq!(view["rows"][1]["enabled"], json!(true));
    }

    #[test]
    fn status_summary_collects_versions_and_counts() {
        let status = json!({ "runtimeId": "r1", "version": "1.2.3" });
        let so = json!({ "daemon": { "connected": true, "version": "9.9", "active_runs": 2 } });
        let out = status_summary(&status, &so, Some(3), Some(4));
        assert_eq!(out["appVersion"], json!("1.2.3"));
        assert_eq!(out["so"]["state"], json!("connected"));
        assert_eq!(out["so"]["version"], json!("9.9"));
        assert_eq!(out["workspaces"], json!(3));
        assert_eq!(out["terminals"], json!(4));
        assert_eq!(out["activeRuns"], json!(2));
        assert_eq!(count(&json!({ "terminals": [1, 2] }), "terminals"), 2);
        assert_eq!(count(&json!([1]), "terminals"), 1);
    }
}
