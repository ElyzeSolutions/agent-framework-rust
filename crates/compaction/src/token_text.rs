//! The text of a message that a tokenizer counts.

use agent_framework_core::types::{Content, JsonMap, Letters, Message, spaced_json};
use serde_json::{Value, json};

/// Reasoning that only the service can read. The model does not see these letters as text.
const OPAQUE: &str = "encrypted_content";

/// The JSON text of a message that a tokenizer counts.
///
/// Python writes the same letters, so a count in a stored history is right in both languages.
#[must_use]
pub fn token_text(message: &Message) -> String {
    let contents: Vec<_> = message.contents.iter().map(counted).collect();
    let message = json!({
        "role": message.role.as_str(),
        "message_id": message.message_id,
        "contents": contents,
    });
    spaced_json(&message, Letters::Unicode, true)
}

fn counted(content: &Content) -> Value {
    let mut fields = content.to_json();
    // The items of a result say the same as the result.
    fields.remove("items");
    if let Some(data) = fields.remove("protected_data")
        && let Some(clear) = clear_reasoning(&data)
    {
        fields.insert("protected_data".to_owned(), Value::from(clear));
    }
    if let Some(Value::Object(properties)) = fields.get_mut("additional_properties")
        && !properties.is_empty()
    {
        let clear = without_opaque(Value::Object(std::mem::take(properties)));
        if let Some(Value::Object(clear)) = clear {
            *properties = clear;
        }
    }
    Value::Object(fields)
}

/// Some services send reasoning as JSON. The parts of it that are text go back to the model as text, so they count.
fn clear_reasoning(data: &Value) -> Option<String> {
    let data: Value = serde_json::from_str(data.as_str()?).ok()?;
    let is_structure = data.is_object() || data.is_array();
    let clear = without_opaque(is_structure.then_some(data)?)?;
    Some(spaced_json(&clear, Letters::Unicode, false))
}

fn without_opaque(value: Value) -> Option<Value> {
    match value {
        Value::Null => None,
        Value::Object(fields) => {
            let fields = fields.into_iter().filter(|(key, _)| key != OPAQUE);
            let clear: JsonMap = fields
                .filter_map(|(key, value)| Some((key, without_opaque(value)?)))
                .collect();
            (!clear.is_empty()).then_some(Value::Object(clear))
        }
        Value::Array(items) => {
            let clear: Vec<_> = items.into_iter().filter_map(without_opaque).collect();
            (!clear.is_empty()).then_some(Value::Array(clear))
        }
        other => Some(other),
    }
}
