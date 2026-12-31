//! The name of a message by its content.

use agent_framework_core::types::{Error, JsonMap, Message, Result};
use serde_json::{Value, json};

use super::canonical::snapshot_digest;
use crate::invalid;

/// What the SDK of a provider gave. It belongs to one program and does not travel.
const RAW: &str = "raw_representation";

/// Names a message by its content: the same message has the same name after a restart and in Python.
///
/// # Errors
///
/// The message has no JSON form.
pub fn message_identity(message: &Message) -> Result<String> {
    let Value::Object(message) = serde_json::to_value(message).map_err(Error::other)? else {
        return Err(invalid("A message must be a JSON object."));
    };
    Ok(raw_identity(&message))
}

/// [`message_identity`] for a message in its JSON form. A sender can leave out a field with its usual value, and fields that this
/// version does not know count too.
pub(super) fn raw_identity(message: &JsonMap) -> String {
    let mut message = without_raw(message);
    // Python writes these fields also when they are empty.
    message.insert("type".to_owned(), "message".into());
    message.entry("contents").or_insert_with(|| json!([]));
    with_properties(&mut message);
    each_content(&mut message, &mut |content| {
        with_properties(content);
        // Older senders do not know the field, so its usual value must not change the name.
        if content.get("hosted") == Some(&Value::Bool(false)) {
            content.remove("hosted");
        }
    });
    snapshot_digest(&message)
}

fn with_properties(owner: &mut JsonMap) {
    let properties = owner.entry("additional_properties");
    let properties = properties.or_insert(Value::Null);
    if properties.is_null() {
        *properties = json!({});
    }
}

/// The message without the objects of a provider.
pub(super) fn without_raw(message: &JsonMap) -> JsonMap {
    let mut message = message.clone();
    message.remove(RAW);
    each_content(&mut message, &mut |content| {
        content.remove(RAW);
    });
    message
}

/// Whether each content says what it is.
pub(crate) fn has_types(message: &mut JsonMap) -> bool {
    let mut has_types = true;
    each_content(message, &mut |content| {
        let kind = content.get("type").and_then(Value::as_str);
        has_types &= kind.is_some_and(|kind| !kind.is_empty());
    });
    has_types
}

/// Goes through the contents of a message, and through the contents in them.
fn each_content(message: &mut JsonMap, visit: &mut dyn FnMut(&mut JsonMap)) {
    each_in(message, "contents", visit);
}

fn each_in(owner: &mut JsonMap, name: &str, visit: &mut dyn FnMut(&mut JsonMap)) {
    let contents = owner.get_mut(name).and_then(Value::as_array_mut);
    for content in contents.into_iter().flatten() {
        if let Value::Object(content) = content {
            inside(content, visit);
        }
    }
}

fn inside(content: &mut JsonMap, visit: &mut dyn FnMut(&mut JsonMap)) {
    visit(content);
    if let Some(Value::Object(call)) = content.get_mut("function_call") {
        inside(call, visit);
    }
    each_in(content, "items", visit);
    each_in(content, "inputs", visit);
    let kind = content.get("type").and_then(Value::as_str);
    // Other tools give data of their own under this name.
    if let Some("code_interpreter_tool_result" | "shell_tool_result") = kind {
        each_in(content, "outputs", visit);
    }
}
