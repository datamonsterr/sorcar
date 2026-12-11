//! Tool-row labels and grapheme-safe truncation (CHAT-017).
//!
//! Ported from Orca's `native-chat-tool-summary.ts` (`summarizeToolInput`, `briefToolArg`,
//! `describeToolInput`) and `native-chat-tool-line-label.ts` (`currentPlanStep`). Orca counts
//! UTF-16 code units; so do the limits here, so labels have the same width as in Orca. Rust
//! strings cannot hold lone surrogates, so the only way to break text is to split a grapheme
//! cluster; every cut below happens on a grapheme boundary.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

/// Longest tool-row target, in UTF-16 code units (Orca `MAX_TOOL_PREVIEW_LENGTH`).
pub const MAX_TOOL_PREVIEW_LENGTH: usize = 80;

/// State of a tool row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolState {
    /// Started, not finished.
    Running,
    /// Finished with `ok: true`.
    Done,
    /// Finished with `ok: false`.
    Failed,
}

/// Length of `s` in UTF-16 code units.
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

fn grapheme_units(g: &str) -> usize {
    utf16_len(g)
}

/// Longest prefix of `s` made of whole graphemes that fits in `limit` UTF-16 units.
pub fn clip_head(s: &str, limit: usize) -> &str {
    let mut units = 0;
    let mut end = 0;
    for (idx, g) in s.grapheme_indices(true) {
        units += grapheme_units(g);
        if units > limit {
            return &s[..idx];
        }
        end = idx + g.len();
    }
    &s[..end]
}

/// Longest suffix of `s` made of whole graphemes that fits in `limit` UTF-16 units.
pub fn clip_tail(s: &str, limit: usize) -> &str {
    let mut units = 0;
    let mut start = s.len();
    for (idx, g) in s.grapheme_indices(true).rev() {
        units += grapheme_units(g);
        if units > limit {
            return &s[start..];
        }
        start = idx;
    }
    &s[start..]
}

/// `s` unchanged when it fits in `max` units, otherwise whole graphemes up to `max - 1` units
/// followed by `…` (Orca `summarizeToolInput`).
pub fn ellipsize(s: &str, max: usize) -> String {
    if utf16_len(s) <= max {
        return s.to_string();
    }
    let mut out = clip_head(s, max.saturating_sub(1)).to_string();
    out.push('…');
    out
}

/// Collapses every whitespace run to one space and trims.
pub fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a tool row says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolLabel {
    /// Tool name as SO reports it, for example `Bash`.
    pub name: String,
    /// Phase verb for plan tools (`Updating plan`, `Updated plan`); `None` for other tools.
    pub verb: Option<String>,
    /// What the tool works on: the in-progress plan step, a path, a command; may be empty.
    pub target: String,
}

impl ToolLabel {
    /// The row text: a plan row shows its step (`Write tests`), other rows the tool name
    /// followed by their target when one is known.
    pub fn text(&self) -> String {
        if self.verb.is_some() {
            return if self.target.is_empty() {
                self.verb.clone().unwrap_or_default()
            } else {
                self.target.clone()
            };
        }
        if self.target.is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.name, self.target)
        }
    }
}

const FINISHED_PLAN_STEP_STATUSES: [&str; 4] = ["done", "completed", "skipped", "failed"];
const PRIMARY_ARG_KEYS: [&str; 9] = [
    "command",
    "cmd",
    "pattern",
    "query",
    "url",
    "prompt",
    "Prompt",
    "description",
    "title",
];
const PATH_KEYS: [&str; 4] = ["file_path", "filePath", "path", "notebook_path"];
const PLAN_OPENING_SCAN_LIMIT: usize = 1_000;

fn is_plan_tool(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "update_steps" | "todowrite" | "update_plan" | "enter_plan_mode" | "exit_plan_mode"
    )
}

/// Decodes JSON text (`{...}` or `[...]`) into a value, as Orca's `normalizeToolInput`.
pub fn normalize_input(input: &Value) -> Value {
    if let Value::String(s) = input {
        let t = s.trim_start();
        if (t.starts_with('{') || t.starts_with('['))
            && let Ok(v @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str::<Value>(s)
        {
            return v;
        }
    }
    input.clone()
}

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The step a plan update is on: the in-progress one, else the first unfinished one with a
/// title; `Some("")` for a finished or empty list; `None` when the input has no step list
/// (Orca `currentPlanStep`). Reads `steps` (Antigravity, possibly as JSON text) and `todos`
/// (Claude `TodoWrite`, with `content`).
pub fn current_plan_step(input: &Value) -> Option<String> {
    let input = normalize_input(input);
    let list = input
        .get("steps")
        .or_else(|| input.get("todos"))
        .map(normalize_input)?;
    let steps = list.as_array()?;
    let mut first_unfinished: Option<String> = None;
    for entry in steps {
        if !entry.is_object() {
            continue;
        }
        let title = str_field(entry, "title").or_else(|| str_field(entry, "content"));
        let status = entry.get("status").and_then(Value::as_str);
        if status == Some("in_progress") {
            if let Some(t) = title {
                first_unfinished = Some(t.to_string());
                break;
            }
            continue;
        }
        if first_unfinished.is_none()
            && status.is_none_or(|s| !FINISHED_PLAN_STEP_STATUSES.contains(&s))
            && let Some(t) = title
        {
            first_unfinished = Some(t.to_string());
        }
    }
    Some(first_unfinished.unwrap_or_default())
}

/// First line of a Markdown field that holds words, skipping fences, rules, tags and tables.
fn markdown_opening_line(text: &str) -> String {
    let scanned = clip_head(text, PLAN_OPENING_SCAN_LIMIT);
    for line in scanned.lines() {
        let t = line.trim();
        let structure = t.is_empty()
            || t.starts_with("```")
            || t.starts_with("~~~")
            || t.starts_with('<')
            || t.starts_with('|')
            || (t.chars().count() >= 3 && t.chars().all(|c| matches!(c, '-' | '*' | '_' | ' ')));
        if structure {
            continue;
        }
        let stripped = t.trim_start_matches('#').trim().replace('`', "");
        return stripped.trim().to_string();
    }
    String::new()
}

fn first_primary_arg(obj: &Value) -> Option<String> {
    PRIMARY_ARG_KEYS
        .iter()
        .find_map(|k| str_field(obj, k))
        .map(collapse_whitespace)
}

/// Shortened path for a row: the tail of a long path, whole graphemes only.
fn path_target(path: &str) -> String {
    if utf16_len(path) <= MAX_TOOL_PREVIEW_LENGTH {
        return path.to_string();
    }
    format!("…{}", clip_tail(path, MAX_TOOL_PREVIEW_LENGTH - 1))
}

/// The label of a tool row. `input` is the tool's argument value when the caller has it (SO's
/// `tool_call_started` carries only the name, so the label then is just the name).
pub fn tool_label(name: &str, state: ToolState, input: Option<&Value>) -> ToolLabel {
    let input = input.map(normalize_input);
    if is_plan_tool(name) {
        let lower = name.trim().to_ascii_lowercase();
        let target = input
            .as_ref()
            .and_then(|i| match lower.as_str() {
                "exit_plan_mode" => str_field(i, "plan").map(markdown_opening_line),
                "enter_plan_mode" => str_field(i, "reason").map(markdown_opening_line),
                _ => current_plan_step(i),
            })
            .unwrap_or_default();
        let verb = match state {
            ToolState::Running => Some("Updating plan"),
            ToolState::Done => Some("Updated plan"),
            ToolState::Failed => None,
        };
        return ToolLabel {
            name: name.to_string(),
            verb: verb.map(String::from),
            target: ellipsize(&target, MAX_TOOL_PREVIEW_LENGTH),
        };
    }
    let target = input
        .as_ref()
        .map(|i| match i {
            Value::String(s) => ellipsize(&collapse_whitespace(s), MAX_TOOL_PREVIEW_LENGTH),
            Value::Object(_) => PATH_KEYS
                .iter()
                .find_map(|k| str_field(i, k))
                .map(path_target)
                .or_else(|| first_primary_arg(i).map(|s| ellipsize(&s, MAX_TOOL_PREVIEW_LENGTH)))
                .unwrap_or_default(),
            _ => String::new(),
        })
        .unwrap_or_default();
    ToolLabel {
        name: name.to_string(),
        verb: None,
        target,
    }
}
