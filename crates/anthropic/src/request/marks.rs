//! Marks for the prompt cache: `cache_control` at a block says that the service can keep the request up to this block.

use agent_framework_core::types::{Content, JsonMap, get_property};
use serde_json::Value;

use super::item::{Item, kind};
use crate::NAMESPACE;

pub(super) const CACHE_CONTROL: &str = "cache_control";

/// The service refuses a request with more marks.
const MOST: usize = 4;

/// The place of a block: its message and its number there.
pub(super) type Place = (usize, usize);

/// Copies the mark that the program put on this content.
pub(super) fn copy(block: &mut JsonMap, content: &Content) {
    let properties = &content.additional_properties;
    let mark = get_property(properties, NAMESPACE, CACHE_CONTROL);
    let mark = mark.or_else(|| properties.get(CACHE_CONTROL));
    if let Some(mark) = mark.filter(|mark| mark.is_object()) {
        block.insert(CACHE_CONTROL.to_owned(), mark.clone());
    }
}

/// The last block of these messages that can have a mark. `first` is the number of the first message.
pub(super) fn last_place(messages: &[Value], first: usize) -> Option<Place> {
    let messages = messages.iter().enumerate().skip(first).rev();
    let mut places = messages.flat_map(|(number, message)| {
        let blocks = message.get("content").and_then(Value::as_array);
        let blocks = blocks.map_or(&[][..], Vec::as_slice);
        let blocks = blocks.iter().enumerate().rev();
        blocks.map(move |(place, block)| ((number, place), block))
    });
    // The service refuses a mark on a thinking block.
    let can_have = |block: &Value| !matches!(kind(block), "thinking" | "redacted_thinking");
    let place = places.find(|(_, block)| can_have(block))?;
    Some(place.0)
}

/// Marks the blocks at these places. The marks of the program count first, and of the others the last ones have the most use.
pub(super) fn add(messages: &mut [Value], places: &[Place], elsewhere: usize) {
    if places.is_empty() {
        return;
    }
    let own = elsewhere + messages.iter().map(count).sum::<usize>();
    let mut free = MOST.saturating_sub(own);
    for (message, place) in places.iter().rev() {
        let block = messages.get_mut(*message);
        let block = block.and_then(|message| message.get_mut("content")?.get_mut(*place));
        let Some(Value::Object(block)) = block else {
            continue;
        };
        if block.contains_key(CACHE_CONTROL) {
            continue;
        }
        if free == 0 {
            tracing::debug!("the service takes no more marks for the prompt cache");
            return;
        }
        free -= 1;
        let mark = Item::new("ephemeral");
        block.insert(CACHE_CONTROL.to_owned(), mark.into());
    }
}

/// How many marks this JSON has: a block, a tool, a list of them, or a message.
pub(super) fn count(json: &Value) -> usize {
    match json {
        Value::Array(items) => items.iter().map(count).sum(),
        Value::Object(fields) => {
            let own = usize::from(fields.get(CACHE_CONTROL).is_some_and(Value::is_object));
            own + fields.get("content").map_or(0, count)
        }
        _ => 0,
    }
}
