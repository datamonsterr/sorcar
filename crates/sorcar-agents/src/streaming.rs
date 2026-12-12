//! Streaming preview versus final reply (CHAT-002 line 2).
//!
//! Ported from Orca's `deriveNativeChatStreamingText` / `hasArrivedReply` /
//! `replyCoversPreview` (`native-chat-streaming.ts`). A preview is hidden when the latest
//! assistant reply already contains it, or, when no tool/thought row follows that reply, when
//! the preview merely extends it. Comparison ignores whitespace differences. A preview that
//! starts a new, shorter reply stays visible, and a user message ends the search.

use crate::tools::collapse_whitespace;
use crate::transcript::Item;

/// SO cuts an `assistant_message` excerpt at this many characters, ending in `…`.
const SO_EXCERPT_CHARS: usize = 280;

fn reply_text(text: &str) -> String {
    let t = text.trim();
    if t.chars().count() >= SO_EXCERPT_CHARS && t.ends_with('…') {
        t.trim_end_matches('…').trim_end().to_string()
    } else {
        t.to_string()
    }
}

fn covers(reply: &str, preview: &str, allow_extending: bool) -> bool {
    if reply.contains(preview) {
        return true;
    }
    if allow_extending && !reply.is_empty() && preview.starts_with(reply) {
        return true;
    }
    let reply_c = collapse_whitespace(reply);
    let preview_c = collapse_whitespace(preview);
    if allow_extending && !reply_c.is_empty() && preview_c.starts_with(&reply_c) {
        return true;
    }
    reply_c.contains(&preview_c)
}

fn has_arrived_reply(items: &[Item], preview: &str) -> bool {
    let mut latest = true;
    for item in items.iter().rev() {
        match item {
            Item::User(_) => return false,
            Item::Assistant { text, .. } => {
                let reply = reply_text(text);
                if !reply.is_empty() {
                    return covers(&reply, preview, latest);
                }
                latest = false;
            }
            _ => latest = false,
        }
    }
    false
}

/// The preview to render, or `None` when nothing is working, the preview is empty, or a reply
/// with the same text has arrived.
pub fn derive_streaming_text(
    items: &[Item],
    preview: Option<&str>,
    working: bool,
) -> Option<String> {
    if !working {
        return None;
    }
    let text = preview?.trim();
    if text.is_empty() || has_arrived_reply(items, text) {
        return None;
    }
    Some(text.to_string())
}
