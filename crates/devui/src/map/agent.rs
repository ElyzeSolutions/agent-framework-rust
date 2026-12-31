//! The events for what an agent says.

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, ContentKind};
use serde_json::{Value, json};

use super::{Mapper, OpenMessage, message, short_id, text_part};
use crate::json::Json as _;

/// Who says a text inside a workflow.
pub(super) struct Place<'a> {
    pub executor: &'a str,
    /// The metadata for the messages and their parts.
    pub metadata: Value,
}

impl Mapper {
    /// A part of the answer of an agent.
    pub fn update(&mut self, update: &AgentResponseUpdate) -> Vec<Value> {
        self.push_contents(&update.contents, None);
        self.take()
    }

    /// The answer of an agent in one piece.
    pub fn answer(&mut self, answer: &AgentResponse) -> Vec<Value> {
        for message in &answer.messages {
            self.push_contents(&message.contents, None);
        }
        if let Some(usage) = &answer.usage_details {
            self.add_usage(usage);
        }
        self.take()
    }

    pub(super) fn push_contents(&mut self, contents: &[Content], place: Option<&Place<'_>>) {
        let is_text = |content: &&Content| matches!(content.kind, ContentKind::Text(_));
        if let Some(first) = contents.iter().find(is_text) {
            self.open_message(first.is_refusal(), place);
        }
        let metadata = place.map(|place| &place.metadata);
        for content in contents {
            if let ContentKind::Text(text) = &content.kind {
                self.push_text(&text.text, content.is_refusal(), metadata);
            } else {
                self.push_content(content);
                self.content += 1;
            }
        }
    }

    /// Finds the message for the next text, or begins one.
    fn open_message(&mut self, is_refusal: bool, place: Option<&Place<'_>>) {
        if let Some(place) = place
            && self.message_metadata.as_ref() != Some(&place.metadata)
        {
            // Another executor speaks.
            self.message = None;
            self.message_metadata = Some(place.metadata.clone());
        }
        let executor = place.and_then(|place| self.executors.get(place.executor));
        if let Some((id, place)) = executor {
            // The screen shows the text of an executor in the box of the executor.
            if self.message.as_ref().is_none_or(|open| open.id != *id) {
                self.message = Some(OpenMessage {
                    id: id.clone(),
                    place: *place,
                    is_refusal: Some(is_refusal),
                });
                self.content = 0;
            }
            return;
        }
        if self.message.is_some() {
            return;
        }
        let id = short_id("msg_", 8);
        let mut item = message(&id, "in_progress", &[]);
        if let Some(place) = place {
            item.set("metadata", place.metadata.clone());
        }
        let place = self.next_place();
        self.push(
            json!({ "type": "response.output_item.added", "output_index": place, "item": item }),
        );
        self.message = Some(OpenMessage {
            id: id.clone(),
            place,
            is_refusal: Some(is_refusal),
        });
        self.content = 0;
        self.push_part(&id, place, is_refusal);
    }

    fn push_part(&mut self, id: &str, place: u64, is_refusal: bool) {
        self.push(json!({
            "type": "response.content_part.added",
            "output_index": place,
            "content_index": self.content,
            "item_id": id,
            "part": text_part("", is_refusal),
        }));
    }

    fn push_text(&mut self, text: &str, is_refusal: bool, metadata: Option<&Value>) {
        let Some(open) = &mut self.message else {
            return;
        };
        let (id, place) = (open.id.clone(), open.place);
        if open.is_refusal != Some(is_refusal) {
            open.is_refusal = Some(is_refusal);
            self.content += 1;
            self.push_part(&id, place, is_refusal);
        }
        let mut event = json!({
            "type": if is_refusal { "response.refusal.delta" } else { "response.output_text.delta" },
            "output_index": place,
            "content_index": self.content,
            "item_id": id,
            "delta": text,
        });
        if !is_refusal {
            event.set("logprobs", json!([]));
        }
        if let Some(metadata) = metadata {
            event.set("metadata", metadata.clone());
        }
        self.push(event);
    }
}
