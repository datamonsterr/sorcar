//! Agent activity status parsing from terminal OSC sequences and lifecycle state tracking.
//!
//! Ported from Orca's `agent-status-osc.ts`, `agent-status-types.ts`, and
//! `program-status/protocol.ts`.

use std::collections::HashMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::utf8::OscScanner;

const OSC_AGENT_STATUS_PREFIX: &str = "9999;";
const OSC_PROGRAM_STATUS_PREFIX: &str = "7501;";

const AGENT_STATUS_MAX_FIELD_LENGTH: usize = 200;
const AGENT_STATUS_TOOL_NAME_MAX_LENGTH: usize = 60;
const AGENT_STATUS_TOOL_INPUT_MAX_LENGTH: usize = 160;
const AGENT_TYPE_MAX_LENGTH: usize = 40;
const AGENT_MODEL_MAX_LENGTH: usize = 120;

const MAX_JSON_STRUCTURAL_TOKENS: usize = 4096;
const MAX_JSON_NESTING_DEPTH: usize = 16;

const PROGRAM_STATUS_MAX_BODY_BYTES: usize = 4087;
const MAX_KEY_BYTES: usize = 16;
const MAX_MSG_ENCODED: usize = 2732;
const MAX_MSG_DECODED: usize = 2048;
const MAX_TITLE_ENCODED: usize = 256;
const MAX_TITLE_DECODED: usize = 192;
const MAX_APP_BYTES: usize = 32;

/// Lifecycle state of a terminal-hosted agent.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatusState {
    /// No active turn has started yet (or the agent is idle before a turn).
    #[default]
    Idle,
    /// The agent is actively executing a turn.
    Working,
    /// The agent is blocked (e.g. auth or tool error).
    Blocked,
    /// The agent is waiting on user confirmation or a question.
    Waiting,
    /// The agent finished an active turn.
    Done,
    /// The agent process has exited.
    Exited,
}

/// Lifecycle transition events emitted by [`AgentStatusTracker`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum AgentStatusEvent {
    /// Emitted once when an active turn completes (`working -> done`).
    Finish,
    /// Emitted at most once when the agent process exits.
    Exit,
}

/// Normalized status update parsed from an OSC payload (without leading `ESC ]` or terminator).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentStatusUpdate {
    /// Reported agent state.
    pub state: AgentStatusState,
    /// Normalized single-line prompt preview (empty when omitted).
    pub prompt: String,
    /// Optional agent identifier reported in the payload.
    pub agent_type: Option<String>,
    /// Optional model identifier reported in the payload.
    pub model: Option<String>,
    /// Optional tool currently being executed.
    pub tool_name: Option<String>,
    /// Optional short preview of the tool input.
    pub tool_input: Option<String>,
    /// Whether a `done` state came from an interrupt rather than normal completion.
    pub interrupted: bool,
    /// Whether a `done` state represents a session boundary rather than a finished turn.
    pub session_boundary: bool,
}

/// Parses an OSC payload string (without `ESC ]` and terminator, as yielded by [`OscScanner`])
/// into an [`AgentStatusUpdate`].
///
/// Supports both Orca's OSC `9999;<json>` protocol and OSC `7501;<kv-pairs>` root reports.
pub fn parse_agent_status_osc(payload: &str) -> Option<AgentStatusUpdate> {
    if let Some(json_str) = payload.strip_prefix(OSC_AGENT_STATUS_PREFIX) {
        return parse_agent_status_json(json_str);
    }
    if let Some(body) = payload.strip_prefix(OSC_PROGRAM_STATUS_PREFIX) {
        return parse_program_status_update(body);
    }
    None
}

/// Stateful tracker for a terminal's agent lifecycle and completion/exit events.
#[derive(Default)]
pub struct AgentStatusTracker {
    state: AgentStatusState,
    in_turn: bool,
    exited: bool,
    prompt: String,
    scanner: OscScanner,
}

impl AgentStatusTracker {
    /// Creates a new tracker starting in [`AgentStatusState::Idle`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the current tracked agent status.
    pub fn state(&self) -> AgentStatusState {
        self.state
    }

    /// Returns the most recently observed non-empty prompt text, or `""` if none.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// Parses and applies a single OSC payload string (without `ESC ]` and terminator).
    pub fn push_osc(&mut self, payload: &str) -> Option<AgentStatusEvent> {
        let update = parse_agent_status_osc(payload)?;
        self.apply(update)
    }

    /// Feeds raw PTY output bytes through [`OscScanner`] and applies any agent-status OSC updates.
    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<AgentStatusEvent> {
        let mut events = Vec::new();
        for payload in self.scanner.push(bytes) {
            if let Some(event) = self.push_osc(&payload) {
                events.push(event);
            }
        }
        events
    }

    /// Applies an already-parsed [`AgentStatusUpdate`], emitting [`AgentStatusEvent::Finish`] on
    /// active-turn completion.
    pub fn apply(&mut self, update: AgentStatusUpdate) -> Option<AgentStatusEvent> {
        if self.exited {
            return None;
        }
        if !update.prompt.is_empty() {
            self.prompt = update.prompt;
        }

        match update.state {
            AgentStatusState::Working => {
                self.in_turn = true;
                self.state = AgentStatusState::Working;
                None
            }
            AgentStatusState::Blocked => {
                self.state = AgentStatusState::Blocked;
                None
            }
            AgentStatusState::Waiting => {
                self.state = AgentStatusState::Waiting;
                None
            }
            AgentStatusState::Idle | AgentStatusState::Done => {
                if self.in_turn && !update.session_boundary {
                    self.in_turn = false;
                    self.state = AgentStatusState::Done;
                    Some(AgentStatusEvent::Finish)
                } else {
                    if self.state != AgentStatusState::Done {
                        self.state = if update.state == AgentStatusState::Done {
                            AgentStatusState::Done
                        } else {
                            AgentStatusState::Idle
                        };
                    }
                    None
                }
            }
            AgentStatusState::Exited => self.on_exit(),
        }
    }

    /// Marks the agent process as exited, emitting [`AgentStatusEvent::Exit`] at most once.
    pub fn on_exit(&mut self) -> Option<AgentStatusEvent> {
        if self.exited {
            return None;
        }
        self.exited = true;
        self.in_turn = false;
        self.state = AgentStatusState::Exited;
        Some(AgentStatusEvent::Exit)
    }
}

fn parse_agent_status_json(json: &str) -> Option<AgentStatusUpdate> {
    if !json_structure_within_limits(json, MAX_JSON_STRUCTURAL_TOKENS, MAX_JSON_NESTING_DEPTH) {
        return None;
    }
    let value: Value = serde_json::from_str(json).ok()?;
    let obj = value.as_object()?;
    let state = match obj.get("state")?.as_str()? {
        "working" => AgentStatusState::Working,
        "blocked" => AgentStatusState::Blocked,
        "waiting" => AgentStatusState::Waiting,
        "done" => AgentStatusState::Done,
        "idle" => AgentStatusState::Idle,
        _ => return None,
    };

    let prompt = obj
        .get("prompt")
        .and_then(Value::as_str)
        .map(|s| normalize_single_line_preview(s, AGENT_STATUS_MAX_FIELD_LENGTH))
        .unwrap_or_default();
    let agent_type = normalize_optional_field(obj.get("agentType"), AGENT_TYPE_MAX_LENGTH);
    let model = normalize_optional_field(obj.get("model"), AGENT_MODEL_MAX_LENGTH);
    let tool_name =
        normalize_optional_field(obj.get("toolName"), AGENT_STATUS_TOOL_NAME_MAX_LENGTH);
    let tool_input =
        normalize_optional_field(obj.get("toolInput"), AGENT_STATUS_TOOL_INPUT_MAX_LENGTH);
    let is_done = matches!(state, AgentStatusState::Done | AgentStatusState::Idle);
    let interrupted = is_done && obj.get("interrupted").and_then(Value::as_bool) == Some(true);
    let session_boundary =
        is_done && obj.get("sessionBoundary").and_then(Value::as_bool) == Some(true);

    Some(AgentStatusUpdate {
        state,
        prompt,
        agent_type,
        model,
        tool_name,
        tool_input,
        interrupted,
        session_boundary,
    })
}

fn parse_program_status_update(body: &str) -> Option<AgentStatusUpdate> {
    if body.len() > PROGRAM_STATUS_MAX_BODY_BYTES || body.trim() == "?" {
        return None;
    }

    let mut pairs: HashMap<&str, &str> = HashMap::new();
    let mut msg_text: Option<String> = None;

    for pair in body.split(':') {
        let Some((raw_key, raw_value)) = pair.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        let value = raw_value.trim();

        if key.len() > MAX_KEY_BYTES
            || (key == "app" && value.len() > MAX_APP_BYTES)
            || (key == "msg" && value.len() > MAX_MSG_ENCODED)
            || (key == "title" && value.len() > MAX_TITLE_ENCODED)
            || (key == "id" && !is_valid_program_status_id(value))
        {
            return None;
        }
        if !is_valid_key(key) || !is_valid_value(value) {
            continue;
        }
        if key == "msg" || key == "title" {
            let max_decoded = if key == "msg" {
                MAX_MSG_DECODED
            } else {
                MAX_TITLE_DECODED
            };
            let decoded = decode_program_status_text(value, max_decoded)?;
            if key == "msg" {
                msg_text = Some(decoded);
            }
            continue;
        }
        pairs.insert(key, value);
    }

    // Subagent records carry an `id`; only root records project directly onto the pane's main status.
    if pairs.contains_key("id") {
        return None;
    }

    let raw_state = *pairs.get("state")?;
    let kind = pairs.get("kind").copied();
    let state = match raw_state {
        "working" => AgentStatusState::Working,
        "idle" => AgentStatusState::Idle,
        "done" | "error" => AgentStatusState::Done,
        "blocked" => {
            if matches!(kind, Some("permission" | "question")) {
                AgentStatusState::Waiting
            } else {
                AgentStatusState::Blocked
            }
        }
        _ => return None,
    };

    let agent_type = pairs
        .get("app")
        .copied()
        .filter(|app| is_valid_app_name(app))
        .map(map_program_status_app)
        .map(|s| normalize_single_line_preview(s, AGENT_TYPE_MAX_LENGTH))
        .filter(|s| !s.is_empty());

    let tool_input = if !matches!(state, AgentStatusState::Done | AgentStatusState::Idle) {
        msg_text
            .as_deref()
            .map(|m| normalize_single_line_preview(m, AGENT_STATUS_TOOL_INPUT_MAX_LENGTH))
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    Some(AgentStatusUpdate {
        state,
        prompt: String::new(),
        agent_type,
        model: None,
        tool_name: None,
        tool_input,
        interrupted: false,
        session_boundary: false,
    })
}

fn map_program_status_app(app: &str) -> &str {
    match app {
        "claude-code" => "claude",
        "dsh-tui" => "dsh",
        "grok-build" => "grok",
        "kimi-code" => "kimi",
        "kiro-cli" => "kiro",
        "mcode" => "minimax-code",
        other => other,
    }
}

fn is_valid_key(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase())
}

fn is_valid_value(value: &str) -> bool {
    value.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b',' | b'+' | b'/' | b'=' | b'-')
    })
}

fn is_valid_app_name(app: &str) -> bool {
    !app.is_empty()
        && app
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
}

fn is_valid_program_status_id(id: &str) -> bool {
    if id.len() > 128 {
        return false;
    }
    let mut segments = 0usize;
    for segment in id.split('/') {
        segments += 1;
        if segments > 8
            || segment.is_empty()
            || segment.len() > 32
            || !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
        {
            return false;
        }
    }
    true
}

fn decode_program_status_text(encoded: &str, max_decoded: usize) -> Option<String> {
    let unpadded = encoded.trim_end_matches('=');
    if encoded.len() - unpadded.len() > 2 || unpadded.len() % 4 == 1 {
        return None;
    }
    let bytes = STANDARD_NO_PAD.decode(unpadded).ok()?;
    if bytes.len() > max_decoded {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    if text.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(text)
}

fn normalize_optional_field(value: Option<&Value>, max_chars: usize) -> Option<String> {
    let s = value.and_then(Value::as_str)?;
    let normalized = normalize_single_line_preview(s, max_chars);
    (!normalized.is_empty()).then_some(normalized)
}

fn normalize_single_line_preview(value: &str, max_chars: usize) -> String {
    let trimmed = value.trim();
    let mut out = String::new();
    let mut count = 0usize;
    let mut prev_line_sep = false;
    let mut chars = trimmed.chars().peekable();

    while let Some(c) = chars.next() {
        if count >= max_chars {
            break;
        }
        if matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}') {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            if !prev_line_sep {
                out.push(' ');
                count += 1;
            }
            prev_line_sep = true;
        } else {
            out.push(c);
            count += 1;
            prev_line_sep = false;
        }
    }
    out.trim_end().to_owned()
}

fn json_structure_within_limits(content: &str, max_tokens: usize, max_depth: usize) -> bool {
    let mut tokens = 0usize;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    for byte in content.bytes() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                tokens += 1;
                depth += 1;
                if tokens > max_tokens || depth > max_depth {
                    return false;
                }
            }
            b'}' | b']' => {
                tokens += 1;
                if tokens > max_tokens {
                    return false;
                }
                depth = depth.saturating_sub(1);
            }
            b',' | b':' => {
                tokens += 1;
                if tokens > max_tokens {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_017_parses_split_osc_stream_across_every_byte_boundary() {
        let stream = concat!(
            "before😀\x1b]9999;{\"state\":\"working\",\"prompt\":\"漢字\"}\x07between",
            "\x1b]9999;{\"state\":\"done\"}\x1b\\after"
        )
        .as_bytes();

        let expected = vec![
            AgentStatusUpdate {
                state: AgentStatusState::Working,
                prompt: "漢字".to_owned(),
                ..Default::default()
            },
            AgentStatusUpdate {
                state: AgentStatusState::Done,
                ..Default::default()
            },
        ];

        let mut other = OscScanner::new();
        assert_eq!(
            parse_agent_status_osc(&other.push(b"\x1b]9999;{\"state\":\"blocked\"}\x07")[0]),
            Some(AgentStatusUpdate {
                state: AgentStatusState::Blocked,
                ..Default::default()
            })
        );

        for split in 0..=stream.len() {
            let mut scanner = OscScanner::new();
            let mut payloads = scanner.push(&stream[..split]);
            payloads.extend(scanner.push(&stream[split..]));
            let updates: Vec<AgentStatusUpdate> = payloads
                .iter()
                .filter_map(|p| parse_agent_status_osc(p))
                .collect();
            assert_eq!(updates, expected, "split {split}");
        }
    }

    #[test]
    fn term_017_working_then_idle_transitions_to_done_with_one_finish() {
        let mut tracker = AgentStatusTracker::new();
        assert_eq!(tracker.state(), AgentStatusState::Idle);

        // Idle before any work emits no finish event.
        assert_eq!(tracker.push_osc("7501;state=idle"), None);
        assert_eq!(tracker.state(), AgentStatusState::Idle);

        assert_eq!(tracker.push_osc("7501;state=working:app=opencode"), None);
        assert_eq!(tracker.state(), AgentStatusState::Working);

        // 'working' then 'idle' transitions working -> done with exactly one Finish event.
        assert_eq!(
            tracker.push_osc("7501;state=idle:app=opencode"),
            Some(AgentStatusEvent::Finish)
        );
        assert_eq!(tracker.state(), AgentStatusState::Done);

        // Repeated idle/done emits no duplicate Finish event.
        assert_eq!(tracker.push_osc("7501;state=idle:app=opencode"), None);
        assert_eq!(tracker.push_osc("9999;{\"state\":\"done\"}"), None);
        assert_eq!(tracker.state(), AgentStatusState::Done);
    }

    #[test]
    fn term_017_on_exit_emits_exactly_one_exit_even_twice_or_after_finish() {
        // Silent exit emits exactly one Exit event.
        let mut silent = AgentStatusTracker::new();
        assert_eq!(silent.on_exit(), Some(AgentStatusEvent::Exit));
        assert_eq!(silent.state(), AgentStatusState::Exited);
        assert_eq!(silent.on_exit(), None);

        // Exit after Finish still emits exactly one Exit event.
        let mut finished = AgentStatusTracker::new();
        let events = finished.push_bytes(
            b"\x1b]9999;{\"state\":\"working\",\"prompt\":\"hi\"}\x07\x1b]9999;{\"state\":\"idle\"}\x1b\\",
        );
        assert_eq!(events, vec![AgentStatusEvent::Finish]);
        assert_eq!(finished.state(), AgentStatusState::Done);
        assert_eq!(finished.on_exit(), Some(AgentStatusEvent::Exit));
        assert_eq!(finished.state(), AgentStatusState::Exited);
        assert_eq!(finished.on_exit(), None);
        // Subsequent OSC after exit is ignored.
        assert_eq!(finished.push_osc("9999;{\"state\":\"working\"}"), None);
    }

    #[test]
    fn term_017_rejects_malformed_or_deeply_nested_payloads() {
        assert_eq!(parse_agent_status_osc("7;file:///tmp"), None);
        assert_eq!(parse_agent_status_osc("9999;not-json"), None);
        assert_eq!(parse_agent_status_osc("9999;{\"state\":\"paused\"}"), None);
        let deep = format!(
            "9999;{{\"state\":\"working\",\"x\":{}}}",
            "[".repeat(20) + &"]".repeat(20)
        );
        assert_eq!(parse_agent_status_osc(&deep), None);
    }
}
