//! SO native stream and approval event reduction.
use super::{Event, EventType, Item, Transcript, excerpt, opt_string};

impl Transcript {
    pub(super) fn apply_native(&mut self, ev: &Event) {
        let data = &ev.data;
        match ev.event_type {
            EventType::AssistantDelta => {
                let key = opt_string(data, "item_id");
                if key != self.preview_item {
                    self.preview = None;
                    self.preview_item = key;
                }
                if let Some(delta) = data["text"].as_str() {
                    let text = self.preview.get_or_insert_default();
                    let remaining = (256_usize * 1024).saturating_sub(text.len());
                    text.push_str(&delta[..delta.floor_char_boundary(remaining)]);
                }
            }
            EventType::ApprovalRequested => {
                if let Some(request_id) = opt_string(data, "request_id") {
                    self.items.push(Item::Approval {
                        request_id,
                        description: opt_string(data, "description").unwrap_or_default(),
                        allowed: None,
                    });
                }
            }
            EventType::ApprovalResolved => {
                if let (Some(id), Some(value)) =
                    (data["request_id"].as_str(), data["allowed"].as_bool())
                {
                    for item in self.items.iter_mut().rev() {
                        if let Item::Approval {
                            request_id,
                            allowed,
                            ..
                        } = item
                            && request_id == id
                        {
                            allowed.get_or_insert(value);
                            break;
                        }
                    }
                }
            }
            EventType::TurnInterrupted => self.mark_stopped(),
            EventType::AssistantMessage => {
                if opt_string(data, "item_id") == self.preview_item {
                    self.preview = None;
                    self.preview_item = None;
                }
                if let Some(text) = excerpt(data).filter(|t| !t.trim().is_empty()) {
                    self.items.push(Item::Assistant {
                        id: ev.id.clone(),
                        text,
                    });
                }
            }
            _ => {}
        }
    }
}
