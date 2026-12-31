//! The whole response, collected event by event.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};

use super::{message, text_part};
use crate::json::Json as _;

/// The calls and messages of a response.
#[derive(Debug, Default)]
pub(super) struct Summary {
    calls: Vec<Call>,
    call_places: HashMap<String, usize>,
    messages: Vec<Message>,
    message_places: HashMap<String, usize>,
}

#[derive(Debug)]
struct Call {
    item: Value,
    arguments: String,
}

#[derive(Debug)]
struct Message {
    id: String,
    /// The message when it came in one piece.
    whole: Option<Value>,
    parts: BTreeMap<u64, (bool, String)>,
}

impl Summary {
    /// Takes what the whole response needs from an event.
    pub(super) fn see(&mut self, event: &Value) {
        let text = |name: &str| event.at(name).as_str().unwrap_or_default();
        match text("type") {
            kind @ ("response.output_text.delta" | "response.refusal.delta") => {
                let is_refusal = kind == "response.refusal.delta";
                let place = event.at("content_index").as_u64().unwrap_or_default();
                let message = self.message(text("item_id"));
                let part = message.parts.entry(place);
                let part = part.or_insert_with(|| (is_refusal, String::new()));
                part.1.push_str(text("delta"));
            }
            "response.output_item.added" => self.see_item(event.at("item")),
            "response.function_call_arguments.delta" => {
                let place = self.call_places.get(text("item_id"));
                if let Some(call) = place.and_then(|place| self.calls.get_mut(*place)) {
                    call.arguments.push_str(text("delta"));
                }
            }
            _ => {}
        }
    }

    fn see_item(&mut self, item: &Value) {
        let Some(id) = item.at("id").as_str() else {
            return;
        };
        if item.at("type") == "function_call" {
            self.call_places.insert(id.to_owned(), self.calls.len());
            self.calls.push(Call {
                item: item.clone(),
                arguments: String::new(),
            });
        } else if item.at("type") == "message" {
            let is_whole = item
                .at("content")
                .as_array()
                .is_some_and(|parts| !parts.is_empty());
            self.message(id).whole = is_whole.then(|| item.clone());
        }
    }

    /// The message with this id. It keeps the place where it came first.
    fn message(&mut self, id: &str) -> &mut Message {
        let next = self.messages.len();
        let place = *self.message_places.entry(id.to_owned()).or_insert(next);
        if place == next {
            self.messages.push(Message {
                id: id.to_owned(),
                whole: None,
                parts: BTreeMap::new(),
            });
        }
        #[expect(
            clippy::indexing_slicing,
            reason = "the place is in the list, or the lines above just added it"
        )]
        &mut self.messages[place]
    }

    /// A call with this id came already.
    pub(super) fn has_call(&self, id: &str) -> bool {
        self.call_places.contains_key(id)
    }

    /// All calls, then all messages that have a text.
    pub(super) fn items(&self) -> Vec<Value> {
        let calls = self.calls.iter().map(|call| {
            let mut item = call.item.clone();
            item.set("arguments", json!(call.arguments));
            item.set("status", "completed".into());
            item
        });
        let messages = self.messages.iter().filter_map(|known| {
            if let Some(whole) = &known.whole {
                return Some(whole.clone());
            }
            let parts = known.parts.values().filter(|(_, text)| !text.is_empty());
            let parts: Vec<Value> = parts
                .map(|(is_refusal, text)| text_part(text, *is_refusal))
                .collect();
            (!parts.is_empty()).then(|| message(&known.id, "completed", &parts))
        });
        calls.chain(messages).collect()
    }
}
