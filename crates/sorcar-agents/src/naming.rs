//! Chat titles (CHAT-011).
//!
//! Ported from Orca's `conversationNameSeed` and `normalizeAgentSessionConversationName`
//! (`conversation-name-generation.ts`, `agent-session-conversation-name.ts`): the title is the
//! first message with whitespace, control and invisible format characters collapsed to single
//! spaces, clipped at a word boundary to 48 UTF-16 units plus `…`. An empty message gives
//! `<Harness> Chat` (`agent-session-chat-label.ts`).

use so_core::Harness;

use crate::tools::{clip_head, utf16_len};

/// A title is never longer than this many characters (CHAT-011).
pub const MAX_TITLE_CHARS: usize = 60;

/// Orca's `MAX_GENERATED_NAME_LENGTH`: where a seed title is clipped.
const SEED_LIMIT: usize = 48;

/// Invisible format characters Orca's `\p{Cf}` run removes (except ZWNJ/ZWJ, kept for emoji
/// and scripts that need them).
fn is_unrenderable(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c,
            '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}' | '\u{200E}' | '\u{200F}'
            | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}')
}

/// Collapses runs of unrenderable characters to one space and trims; `None` when nothing
/// visible remains.
pub fn normalize_name(value: &str) -> Option<String> {
    let mut out = String::new();
    let mut pending_space = false;
    for c in value.chars() {
        if is_unrenderable(c) {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(c);
        }
    }
    let trimmed = out
        .trim_end_matches(['\u{200C}', '\u{200D}', ' '])
        .to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn clip_at_word(name: &str) -> String {
    if utf16_len(name) <= SEED_LIMIT {
        return name.to_string();
    }
    let clipped = clip_head(name, SEED_LIMIT);
    match clipped.rfind(' ') {
        Some(b) if utf16_len(&clipped[..b]) >= SEED_LIMIT / 2 => clipped[..b].to_string(),
        _ => clipped.to_string(),
    }
}

/// The title seeded from the first message, or `None` when the message has no visible text.
pub fn title_from_message(first_message: &str) -> Option<String> {
    let prompt = normalize_name(first_message)?;
    let clipped = clip_at_word(&prompt);
    let name = if clipped == prompt {
        prompt
    } else {
        format!("{clipped}…")
    };
    normalize_name(&name)
}

/// Display name of a harness, as in Orca's agent labels.
pub fn harness_label(harness: Option<Harness>) -> &'static str {
    match harness {
        Some(Harness::Codex) => "Codex",
        Some(Harness::Claude) => "Claude",
        Some(Harness::Agy) => "Agy",
        Some(Harness::Opencode) => "OpenCode",
        None => "Agent",
    }
}

/// The title of a chat: derived from its first message (at most [`MAX_TITLE_CHARS`]
/// characters), or `<Harness> Chat` when the message is empty, for example attachment only.
pub fn chat_title(first_message: &str, harness: Option<Harness>) -> String {
    title_from_message(first_message)
        .map(|t| t.chars().take(MAX_TITLE_CHARS).collect())
        .unwrap_or_else(|| format!("{} Chat", harness_label(harness)))
}
