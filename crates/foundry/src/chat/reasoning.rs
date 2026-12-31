//! Keeps the reasoning of a model so that it can go back to the service.
//!
//! Foundry wants the whole reasoning item back before the call that came out of it. Its text alone is not enough.

use std::collections::HashMap;

use agent_framework_core::types::{
    Content, JsonMap, Message, Raw, ReasoningContent, with_property,
};
use serde_json::Value;

const FIELDS: [&str; 7] = [
    "type",
    "id",
    "response_id",
    "status",
    "summary",
    "content",
    "encrypted_content",
];
const NAMESPACE: &str = "foundry";
const KEY: &str = "reasoning_item";
/// The name of older versions. New data has both, so an older program can read it too.
const OLD_KEY: &str = "__foundry_reasoning_replay_item__";

/// The item to send for the reasoning with this id. `None` when no part has a complete one.
pub(crate) fn replay(id: &str, parts: &[&Content]) -> Option<JsonMap> {
    parts.iter().rev().find_map(|part| {
        let properties = &part.additional_properties;
        let own = properties.get(NAMESPACE).and_then(|own| own.get(KEY));
        let item = checked(own.or_else(|| properties.get(OLD_KEY))?.as_object()?)?;
        (item.get("id")? == id).then_some(item)
    })
}

/// The part of an item that can go back, when the item is complete.
fn checked(item: &JsonMap) -> Option<JsonMap> {
    let is_filled = |key: &str| {
        let text = item.get(key).and_then(Value::as_str);
        text.is_some_and(|text| !text.is_empty())
    };
    let is_list = |key: &str| item.get(key).is_some_and(Value::is_array);
    let is_complete = item.get("type").is_some_and(|kind| kind == "reasoning")
        && is_filled("id")
        && is_filled("response_id")
        && is_list("summary")
        && is_list("content");
    if !is_complete {
        return None;
    }
    let field = |key: &str| Some((key.to_owned(), item.get(key)?.clone()));
    Some(FIELDS.into_iter().filter_map(field).collect())
}

/// An item of the service in the form that is kept. A `null` of the service says nothing.
fn kept(item: &Value) -> Option<(String, JsonMap)> {
    let mut item = checked(item.as_object()?)?;
    item.retain(|_, value| !value.is_null());
    item.values_mut().for_each(drop_nulls);
    let id = item.get("id")?.as_str()?.to_owned();
    Some((id, item))
}

fn drop_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, value| !value.is_null());
            map.values_mut().for_each(drop_nulls);
        }
        Value::Array(list) => list.iter_mut().for_each(drop_nulls),
        _ => {}
    }
}

/// Keeps each item at the last content with its reasoning. The messages can have many parts, so they are read one time for all items.
pub(super) fn keep(items: &[Value], messages: &mut [Message]) {
    let items: Vec<_> = items
        .iter()
        .filter_map(|item| Some((item, kept(item)?)))
        .collect();
    if items.is_empty() {
        return;
    }
    let mut places: HashMap<String, (usize, usize)> = HashMap::new();
    for (message_at, message) in messages.iter().enumerate() {
        for (content_at, content) in message.contents.iter().enumerate() {
            if let Some(id) = reasoning_id(content) {
                places.insert(id.to_owned(), (message_at, content_at));
            }
        }
    }
    for (raw, (id, item)) in items {
        let place = places.get(&id);
        let place = place
            .and_then(|(message, content)| messages.get_mut(*message)?.contents.get_mut(*content));
        if let Some(content) = place {
            attach(content, item);
        } else if let Some(last) = messages.last_mut() {
            last.contents.push(marker(raw, id, item));
        }
    }
}

/// The same for one item at its end in a stream. The earlier parts are with the reader already, so a new content can carry it.
pub(super) fn keep_one(raw: &Value, contents: &mut Vec<Content>) {
    let Some((id, item)) = kept(raw) else {
        return;
    };
    let mut own = contents.iter_mut().rev();
    match own.find(|content| reasoning_id(content) == Some(&id)) {
        Some(content) => attach(content, item),
        None => contents.push(marker(raw, id, item)),
    }
}

fn reasoning_id(content: &Content) -> Option<&str> {
    content.as_reasoning()?.id.as_deref()
}

fn attach(content: &mut Content, item: JsonMap) {
    let properties = &content.additional_properties;
    content.additional_properties = with_property(properties, NAMESPACE, KEY, item.clone());
    let old = (OLD_KEY.to_owned(), item.into());
    content.additional_properties.extend([old]);
}

/// A content without text that only carries the item.
fn marker(raw: &Value, id: String, item: JsonMap) -> Content {
    let mut content = Content::from(ReasoningContent {
        id: Some(id),
        text: Some(String::new()),
        ..ReasoningContent::default()
    });
    content.raw = Raw::new(raw.clone());
    attach(&mut content, item);
    content
}
