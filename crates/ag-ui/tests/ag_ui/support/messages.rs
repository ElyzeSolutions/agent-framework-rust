//! The conversions of messages, from JSON to JSON.

use std::collections::BTreeSet;

use agent_framework_ag_ui as ag_ui;
use agent_framework_ag_ui::{Event, EventKind, MAX_HOST_HISTORY_BYTES, MODEL_CONTENT, Sourced};
use agent_framework_core::types::{Content, JsonMap, Message, Result};
use serde_json::{Value, json};

use super::values::{items, object, objects};

pub fn message(value: &Value) -> Message {
    serde_json::from_value(value.clone()).expect("a message")
}

pub fn messages(value: &Value) -> Vec<Message> {
    items(value).map(message).collect()
}

/// These messages with all fields that the framework writes.
pub fn complete(value: &Value) -> Value {
    as_json(messages(value))
}

pub fn as_json(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("JSON")
}

fn sourced(value: &Value) -> Vec<Sourced<Message>> {
    messages(value).into_iter().map(Sourced::sent).collect()
}

fn without_source(messages: Vec<Sourced<Message>>) -> Value {
    as_json(
        messages
            .into_iter()
            .map(|read| read.message)
            .collect::<Vec<_>>(),
    )
}

/// `agui_messages_to_agent_framework`
pub fn read(messages: &Value) -> Value {
    try_read(messages).expect("messages")
}

pub fn try_read(messages: &Value) -> Result<Value> {
    ag_ui::messages_from_json(objects(messages)).map(as_json)
}

/// The same for messages that the server had stored.
pub fn read_stored(messages: &Value) -> Value {
    let stored = objects(messages).into_iter().map(Sourced::stored);
    let read = ag_ui::read_messages(&mut stored.collect::<Vec<_>>());
    without_source(read.expect("messages"))
}

/// The same, and the messages of the protocol after it.
pub fn read_and_change(messages: &mut Value) -> Value {
    let mut raw: Vec<_> = objects(messages).into_iter().map(Sourced::sent).collect();
    let read = ag_ui::read_messages(&mut raw).expect("messages");
    *messages = as_json(raw.into_iter().map(|raw| raw.message).collect::<Vec<_>>());
    without_source(read)
}

/// `normalize_agui_input_messages`
pub fn read_repaired(messages: &Value) -> Value {
    let mut raw: Vec<_> = objects(messages).into_iter().map(Sourced::sent).collect();
    let read = ag_ui::read_messages(&mut raw).expect("messages");
    let repaired = ag_ui::repair_history(read, &BTreeSet::new());
    without_source(ag_ui::remove_duplicates(repaired))
}

fn is_protocol(messages: &Value) -> bool {
    items(messages).all(|message| message.get("contents").is_none())
}

/// `agent_framework_messages_to_agui`
pub fn write(list: &Value) -> Value {
    as_json(if is_protocol(list) {
        ag_ui::clean_messages(objects(list))
    } else {
        ag_ui::messages_to_json(&messages(list))
    })
}

/// `agent_framework_messages_to_agui_host_history`
pub fn write_for_screen(messages: &Value) -> Value {
    write_for_screen_within(messages, MAX_HOST_HISTORY_BYTES)
}

pub fn write_for_screen_within(list: &Value, max_bytes: usize) -> Value {
    let written = if is_protocol(list) {
        ag_ui::host_history(objects(list), max_bytes)
    } else {
        ag_ui::messages_to_host_history(&messages(list), max_bytes)
    };
    as_json(written.expect("messages"))
}

/// `_project_host_payload_history`
pub fn for_screen(messages: &Value) -> Value {
    as_json(ag_ui::screen_form(objects(messages)).expect("messages"))
}

/// `_host_payload_history_size`
pub fn payload_size(message: &Value) -> usize {
    ag_ui::host_payload_size(&object(message))
}

/// `agui_messages_to_snapshot_format`
pub fn store(messages: &Value) -> Value {
    as_json(ag_ui::messages_to_snapshot(objects(messages)).expect("messages"))
}

/// `_sanitize_tool_history`
pub fn repair(messages: &Value) -> Value {
    repair_except(messages, &[])
}

pub fn repair_except(messages: &Value, protected: &[&str]) -> Value {
    let protected = protected.iter().map(|id| (*id).to_owned()).collect();
    without_source(ag_ui::repair_history(sourced(messages), &protected))
}

/// `_deduplicate_messages`
pub fn without_repeats(messages: &Value) -> Value {
    without_source(ag_ui::remove_duplicates(sourced(messages)))
}

/// `_parse_multimodal_media_part`
pub fn medium(part: &Value) -> Value {
    try_medium(part).expect("a medium")
}

pub fn try_medium(part: &Value) -> Result<Value> {
    let content = ag_ui::read_medium(&object(part))?;
    Ok(content.map_or(Value::Null, |content| content.to_json().into()))
}

/// `_convert_agui_content_to_framework`
pub fn contents(content: &Value) -> Value {
    as_json(ag_ui::read_content(content).expect("contents"))
}

/// `extract_text_from_contents`
pub fn text_in(contents: &Value) -> String {
    let contents = Content::list_from_json(contents.clone()).expect("contents");
    ag_ui::text_of_contents(&contents)
}

/// `merge_state`
pub fn merge_state(current: &Value, update: &Value) -> Value {
    let state: JsonMap = ag_ui::merge_state(&object(current), &object(update));
    state.into()
}

/// `_model_items_for_agui_replay`
pub fn items_for_replay(result: &Value) -> Value {
    let message = json!({"role": "tool", "contents": [result]});
    write_for_screen(&json!([message]))[0][MODEL_CONTENT].clone()
}

/// The messages as the JSON of an event, read again and in the form of the store.
pub fn through_event(messages: &Value) -> Value {
    let event = Event::from(EventKind::MessagesSnapshot {
        messages: objects(messages),
    });
    let read = Event::from_json(event.to_json()).expect("an event");
    match read.kind {
        EventKind::MessagesSnapshot { messages } => store(&as_json(messages)),
        other => panic!("another event: {other:?}"),
    }
}
