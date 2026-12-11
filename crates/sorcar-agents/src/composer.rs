//! The composer: message queue while the agent works, slash commands, and the SO message
//! params a submit turns into (CHAT-004, CHAT-007, CHAT-016).

use serde::{Deserialize, Serialize};
use so_core::MessageKind;
use so_core::proto::SendMessageParams;

/// A message waiting for the current turn to end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedCard {
    /// Card id (caller-chosen, unique per chat).
    pub id: String,
    /// The message text, kept verbatim.
    pub text: String,
}

/// Several queued cards merged into the one follow-up that is sent when the turn ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedBatch {
    /// Ids of the cards that went into this batch, in submit order.
    pub card_ids: Vec<String>,
    /// The follow-up text ([`join_queued`]).
    pub text: String,
}

/// Cards in submit order plus the draft text of the input box.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Composer {
    /// Text currently typed in the input box.
    pub draft: String,
    cards: Vec<QueuedCard>,
}

impl Composer {
    /// An empty composer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Queued cards in submit order.
    pub fn cards(&self) -> &[QueuedCard] {
        &self.cards
    }

    /// Adds a card at the end of the queue (the agent is working; nothing is sent).
    pub fn queue(&mut self, id: impl Into<String>, text: impl Into<String>) {
        self.cards.push(QueuedCard {
            id: id.into(),
            text: text.into(),
        });
    }

    /// Deletes a card before the flush; it is never sent. Returns whether it existed.
    pub fn delete_card(&mut self, id: &str) -> bool {
        let before = self.cards.len();
        self.cards.retain(|c| c.id != id);
        self.cards.len() != before
    }

    /// Drops every card (chat deletion drops queued cards first, CHAT-012).
    pub fn clear(&mut self) {
        self.cards.clear();
    }

    /// Empties the queue into one batch, or `None` when no card is queued.
    pub fn take_batch(&mut self) -> Option<QueuedBatch> {
        if self.cards.is_empty() {
            return None;
        }
        let cards = std::mem::take(&mut self.cards);
        let texts: Vec<&str> = cards.iter().map(|c| c.text.as_str()).collect();
        Some(QueuedBatch {
            text: join_queued(&texts),
            card_ids: cards.into_iter().map(|c| c.id).collect(),
        })
    }
}

/// Joins queued message texts into one follow-up, in order, each text byte for byte.
///
/// Ported from Orca's `combinedQueueBody` (`journal-domain-queue-batch.ts`): card `n` is
/// introduced by `Queued #n`, a blank line, then its text, and cards are separated by
/// `\n\n---\n\n`. A single card is sent as it is, without a header.
pub fn join_queued(texts: &[&str]) -> String {
    if let [only] = texts {
        return (*only).to_string();
    }
    let mut out = String::new();
    for (i, text) in texts.iter().enumerate() {
        if i > 0 {
            out.push_str("\n\n---\n\n");
        }
        out.push_str(&format!("Queued #{}\n\n{text}", i + 1));
    }
    out
}

/// A command typed in the composer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlashCommand {
    /// `/compact` with nothing after it.
    Compact,
    /// `/new`: start a new chat in the same workspace with the same harness.
    New,
}

/// Result of parsing composer text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashParse {
    /// A command the composer handles itself; nothing is sent to the run.
    Command(SlashCommand),
    /// A command that takes no arguments was given some (`/new extra`).
    TakesNoArguments(String),
    /// Ordinary text for the agent (including `/compact now`).
    Plain,
}

/// Splits `/name rest` like Orca's `commandParts`: the text must start with `/`, trailing
/// whitespace is ignored, the name is lowercased and the argument trimmed.
fn command_parts(text: &str) -> Option<(String, String)> {
    if !text.starts_with('/') {
        return None;
    }
    let body = text[1..].trim_end();
    let ws = |c: char| c.is_whitespace() || c == '\u{feff}';
    let name_end = body.find(ws).unwrap_or(body.len());
    let (name, rest) = body.split_at(name_end);
    if name.is_empty() {
        return None;
    }
    Some((name.to_lowercase(), rest.trim().to_string()))
}

/// Parses composer text. Case-insensitive on the name: `/COMPACT` is the compact command,
/// `/compact now` and ` /compact` are plain text, `/new` starts a new chat (CHAT-016; Orca
/// `isBareStructuredAgentSessionCompactCommand`, `commandParts`).
pub fn parse_slash(text: &str) -> SlashParse {
    match command_parts(text) {
        Some((name, arg)) if name == "compact" && arg.is_empty() => {
            SlashParse::Command(SlashCommand::Compact)
        }
        Some((name, arg)) if name == "new" => {
            if arg.is_empty() {
                SlashParse::Command(SlashCommand::New)
            } else {
                SlashParse::TakesNoArguments(name)
            }
        }
        _ => SlashParse::Plain,
    }
}

/// `send_message` params for a follow-up or live message.
pub fn message_params(run: &str, text: &str) -> SendMessageParams {
    SendMessageParams {
        run: run.to_string(),
        text: text.to_string(),
        kind: Some(MessageKind::Message),
    }
}

/// `send_message` params answering an agent question: `kind=answer` (CHAT-007).
pub fn answer_params(run: &str, text: &str) -> SendMessageParams {
    SendMessageParams {
        run: run.to_string(),
        text: text.to_string(),
        kind: Some(MessageKind::Answer),
    }
}
