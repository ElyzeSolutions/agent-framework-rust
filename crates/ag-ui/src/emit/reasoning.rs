//! What the model thinks.

use agent_framework_core::types::ReasoningContent;

use super::EventWriter;
use crate::ids::new_id;
use crate::protocol::{Event, EventKind};

impl EventWriter {
    /// Closes the open reasoning.
    pub fn close_reasoning(&mut self) -> Vec<Event> {
        let Some(message_id) = self.reasoning.open.take() else {
            return Vec::new();
        };
        vec![
            EventKind::ReasoningMessageEnd {
                message_id: message_id.clone(),
            }
            .into(),
            EventKind::ReasoningEnd { message_id }.into(),
        ]
    }

    pub(super) fn write_reasoning(&mut self, content: &ReasoningContent, events: &mut Vec<Event>) {
        let text = content.text.as_deref().unwrap_or_default();
        let protected = content.protected_data.as_deref();
        if text.is_empty() && protected.is_none() {
            return;
        }
        let given = content.id.as_deref().filter(|id| !id.is_empty());
        let id = given
            .or(self.reasoning.open.as_deref())
            .map_or_else(new_id, str::to_owned);
        if self.reasoning.open.as_ref() != Some(&id) {
            events.extend(self.close_reasoning());
            events.push(
                EventKind::ReasoningStart {
                    message_id: id.clone(),
                }
                .into(),
            );
            events.push(
                EventKind::ReasoningMessageStart {
                    message_id: id.clone(),
                    role: "reasoning".to_owned(),
                }
                .into(),
            );
            self.reasoning.open = Some(id.clone());
        }
        if !text.is_empty() {
            events.push(
                EventKind::ReasoningMessageContent {
                    message_id: id.clone(),
                    delta: text.to_owned(),
                }
                .into(),
            );
        }
        // Only the provider can read this. It must never stand in a text.
        if let Some(protected) = protected {
            events.push(
                EventKind::ReasoningEncryptedValue {
                    subtype: "message".to_owned(),
                    entity_id: id.clone(),
                    encrypted_value: protected.to_owned(),
                }
                .into(),
            );
        }
        if self.reasoning.add(&id, text, protected) {
            self.segments.add_reasoning(&id);
        }
    }
}
