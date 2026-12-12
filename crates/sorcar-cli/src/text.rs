//! Plain-text renderings of the commands that print more than raw JSON.

use serde_json::Value;

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn line(text: &str) -> String {
    text.replace(['\r', '\n', '\t'], " ")
}

fn show(v: &Value, key: &str) -> String {
    match v.get(key) {
        None | Some(Value::Null) => "-".into(),
        Some(Value::String(t)) => t.clone(),
        Some(other) => other.to_string(),
    }
}

/// The text form of `value` for `path`, or `None` to fall back to pretty JSON.
pub fn format(path: &[String], value: &Value) -> Option<String> {
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    let out = match path.as_slice() {
        ["chat", "start"] => format!(
            "chat {}\nrun {}\n",
            s(value, "chatId"),
            show(value, "runId")
        ),
        ["chat", "wait"] => format!("{}\n", s(value, "reply")),
        ["chat", "list"] => value
            .get("chats")?
            .as_array()?
            .iter()
            .map(|c| {
                format!(
                    "{}\t{}\t{}\t{}\n",
                    s(c, "id"),
                    line(s(c, "title")),
                    s(c, "state"),
                    line(s(c, "lastReply"))
                )
            })
            .collect(),
        ["account", "list"] => value
            .get("rows")?
            .as_array()?
            .iter()
            .map(|r| {
                format!(
                    "{}\t{}\tsigned_in={}\tenabled={}\tload={}\n",
                    s(r, "name"),
                    s(r, "harness"),
                    s(r, "signed_in"),
                    show(r, "enabled"),
                    s(r, "load")
                )
            })
            .collect(),
        ["status"] if value.get("appVersion").is_some() => format!(
            "sorcar {}\nruntime {}\nSO daemon {} ({})\nworkspaces {}\nterminals {}\nactive runs {}\n",
            show(value, "appVersion"),
            s(value, "runtimeId"),
            show(&value["so"], "version"),
            s(&value["so"], "state"),
            show(value, "workspaces"),
            show(value, "terminals"),
            show(value, "activeRuns"),
        ),
        _ => return None,
    };
    Some(out)
}
