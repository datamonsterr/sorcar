//! Window-free chat view logic: chat list, account/model catalog, picker, events, text lines.

use serde_json::{Value, json};
use sorcar_agents::view::{ChatViewModel, ItemView};

/// JSON-RPC code of "service unavailable" (no account eligible); the chat links to accounts.
pub const UNAVAILABLE_CODE: i64 = -32004;

/// One row of the chat list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatListEntry {
    /// Chat id.
    pub id: String,
    /// Title.
    pub title: String,
    /// Harness name, when known.
    pub harness: Option<String>,
    /// Account name, when known.
    pub account: Option<String>,
    /// Status (snake case), for example `working`.
    pub status: String,
    /// Finished in the background and not looked at.
    pub unread: bool,
}

/// Parses the `chat.list` reply, keeping the runtime's order (newest first).
pub fn parse_chat_list(reply: &Value) -> Vec<ChatListEntry> {
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    reply
        .get("chats")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|r| {
                    Some(ChatListEntry {
                        id: s(r, "id")?,
                        title: s(r, "title").unwrap_or_default(),
                        harness: s(r, "harness"),
                        account: s(r, "account"),
                        status: s(r, "status").unwrap_or_default(),
                        unread: r.get("unread").and_then(Value::as_bool).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Accounts and model choices from `account.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    /// `(account, harness)` pairs of enabled accounts.
    pub accounts: Vec<(String, String)>,
    /// Model choice ids `harness/model[/effort]`.
    pub choices: Vec<String>,
}

impl Catalog {
    /// Parses the `account.list` reply.
    pub fn parse(reply: &Value) -> Self {
        let accounts = reply
            .get("rows")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter(|r| r.get("disabled").and_then(Value::as_bool) != Some(true))
                    .filter_map(|r| {
                        Some((
                            r.get("name")?.as_str()?.to_string(),
                            r.get("harness")?.as_str()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let choices = reply
            .get("choices")
            .and_then(Value::as_array)
            .map(|c| {
                c.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Self { accounts, choices }
    }

    /// Harness names offered, in catalog order, without duplicates (`auto` is implicit).
    pub fn harnesses(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let from_choices = self
            .choices
            .iter()
            .filter_map(|c| c.split('/').next())
            .map(str::to_string);
        let from_accounts = self.accounts.iter().map(|(_, h)| h.clone());
        for h in from_choices.chain(from_accounts) {
            if !out.contains(&h) {
                out.push(h);
            }
        }
        out
    }

    /// Accounts of `harness`.
    pub fn accounts_for(&self, harness: &str) -> Vec<String> {
        self.accounts
            .iter()
            .filter(|(_, h)| h == harness)
            .map(|(n, _)| n.clone())
            .collect()
    }

    /// Model choice ids of `harness` (CHAT-009: from SO's catalog).
    pub fn models_for(&self, harness: &str) -> Vec<String> {
        let prefix = format!("{harness}/");
        self.choices
            .iter()
            .filter(|c| c.starts_with(&prefix))
            .cloned()
            .collect()
    }
}

/// What the user picked for a new chat; `None` everywhere means auto routing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picker {
    /// Harness; `None` is auto.
    pub harness: Option<String>,
    /// Account.
    pub account: Option<String>,
    /// Model choice id.
    pub model: Option<String>,
}

impl Picker {
    /// Picks a harness (clears account and model, which belong to the old one).
    pub fn pick_harness(&mut self, harness: Option<String>) {
        self.harness = harness;
        self.account = None;
        self.model = None;
    }

    /// `chat.start` params for `prompt` in `workspace`.
    pub fn start_params(&self, workspace: &str, prompt: &str) -> Value {
        let mut p = json!({ "workspace": workspace, "prompt": prompt });
        for (key, val) in [
            ("harness", &self.harness),
            ("account", &self.account),
            ("model", &self.model),
        ] {
            if let Some(v) = val {
                p[key] = json!(v);
            }
        }
        p
    }
}

/// Whether a `chat` topic event concerns the shown chat (or says events were missed).
pub fn event_affects(shown: Option<&str>, event: &Value) -> bool {
    let kind = event.get("kind").and_then(Value::as_str).unwrap_or("");
    if kind == "lagged" {
        return true;
    }
    match (shown, event.get("chatId").and_then(Value::as_str)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Whether an event changes the chat list (anything but pure streaming updates still may, so
/// every event does except `warning`).
pub fn event_affects_list(event: &Value) -> bool {
    event.get("kind").and_then(Value::as_str) != Some("warning")
}

/// Plain text of every transcript row, in order (what the view renders).
pub fn transcript_lines(vm: &ChatViewModel) -> Vec<String> {
    vm.items
        .iter()
        .map(|i| match i {
            ItemView::User {
                text,
                send_state,
                error,
                not_answered,
                ..
            } => {
                let mut s = format!("You: {text}");
                if send_state == "sending" {
                    s.push_str(" (sending)");
                }
                if let Some(e) = error {
                    s.push_str(&format!(" (not sent: {e})"));
                }
                if *not_answered {
                    s.push_str(" (not answered)");
                }
                s
            }
            ItemView::Assistant { text, .. } => text.clone(),
            ItemView::Tool {
                label, verb, state, ..
            } => {
                let mark = match state {
                    sorcar_agents::tools::ToolState::Running => "…",
                    sorcar_agents::tools::ToolState::Done => "✓",
                    sorcar_agents::tools::ToolState::Failed => "✗",
                };
                match verb {
                    Some(v) => format!("{mark} {v} {label}"),
                    None => format!("{mark} {label}"),
                }
            }
            ItemView::Divider { text } | ItemView::Notice { text } => text.clone(),
            ItemView::Approval {
                description,
                allowed,
                ..
            } => {
                let state = match allowed {
                    Some(true) => "Allowed",
                    Some(false) => "Denied",
                    None => "Tool approval",
                };
                format!("{state} · {description}")
            }
            ItemView::Question { text, answer, .. } => match answer {
                Some(a) => format!("Worker question · {text} → {a}"),
                None => format!("Worker question · {text}"),
            },
        })
        .collect()
}

/// Header text: `Harness · account · model`.
pub fn header_text(vm: &ChatViewModel) -> String {
    let h = &vm.header;
    format!(
        "{} · {} · {}",
        h.harness,
        h.account.as_deref().unwrap_or("-"),
        h.model.as_deref().unwrap_or("-")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_filters_by_harness() {
        let c = Catalog::parse(&json!({
            "rows": [{"name":"a","harness":"codex"},{"name":"b","harness":"claude","disabled":true}],
            "choices": ["codex/gpt/high", "claude/opus"]
        }));
        assert_eq!(c.harnesses(), vec!["codex", "claude"]);
        assert_eq!(c.accounts_for("claude"), Vec::<String>::new());
        assert_eq!(c.models_for("codex"), vec!["codex/gpt/high"]);
    }

    #[test]
    fn picker_params_omit_auto() {
        let mut p = Picker::default();
        assert_eq!(
            p.start_params("/w", "hi"),
            json!({"workspace":"/w","prompt":"hi"})
        );
        p.pick_harness(Some("codex".into()));
        p.model = Some("codex/gpt".into());
        assert_eq!(p.start_params("/w", "hi")["model"], "codex/gpt");
    }
}
