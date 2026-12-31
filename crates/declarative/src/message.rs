//! Messages as values of the state.
//!
//! A message has the JSON of the framework and its `text`, so a formula reads `Last(Conversation.messages).text`. An author can also
//! write a short form: a plain text, or a record with `role` and `text` or `content`.

use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result, Role};

use crate::formula::text_of_message;
use crate::value::{Record, Value};

/// The value of a message.
///
/// # Errors
///
/// A part of the message has no JSON form.
pub(crate) fn to_value(message: &Message) -> Result<Value> {
    let mut value = Record::new()
        .with("role", message.role.as_str())
        .with("text", message.text());
    let Value::Record(all) = Value::from(serde_json::to_value(message)?) else {
        return Ok(value.into());
    };
    for (name, field) in all {
        if !value.contains(&name) {
            value.insert(name, field);
        }
    }
    Ok(value.into())
}

/// The message of a value, in the form of [`to_value`] or in a short form.
///
/// # Errors
///
/// The value is no message.
pub(crate) fn from_value(value: &Value) -> Result<Message> {
    let has_parts = value.get("contents").and_then(Value::as_table);
    if has_parts.is_some_and(|parts| parts.iter().all(|part| part.get("type").is_some())) {
        let mut json = value.to_json();
        if let Some(fields) = json.as_object_mut() {
            fields.remove("text");
            fields.entry("role").or_insert_with(|| "user".into());
        }
        return Ok(serde_json::from_value(json)?);
    }
    let role = match value {
        Value::Text(_) => Role::USER,
        Value::Record(record) => match record.get("role").or_else(|| record.get("Role")) {
            Some(role) => Role::from(role.to_text().to_lowercase()),
            None => Role::USER,
        },
        other => {
            let text = format!(
                "A message must be a text or a record, but it is {}",
                other.kind()
            );
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
    };
    let parts = vec![Content::text(text_of_message(value))];
    Ok(Message::new(role, parts))
}
