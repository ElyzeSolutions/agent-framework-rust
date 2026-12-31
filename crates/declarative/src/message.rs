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
    // A formula turns a table of values into rows with the one field `Value`.
    if let Value::Record(row) = value
        && let (1, Some(value)) = (row.len(), row.get("Value"))
    {
        return from_value(value);
    }
    let has_parts = value.get("contents").and_then(Value::as_table);
    if has_parts.is_some_and(|parts| parts.iter().all(|part| part.get("type").is_some())) {
        let mut json = value.to_json();
        if let Some(fields) = json.as_object_mut() {
            fields.remove("text");
            fields.entry("role").or_insert_with(|| "user".into());
        }
        // The reason of the JSON reader can show a text of the message, so it is not in the error.
        return serde_json::from_value(json).map_err(|_| {
            Error::new(
                ErrorKind::InvalidValue,
                "A message has a part that is not valid",
            )
        });
    }
    let role = match value {
        Value::Text(_) => Role::USER,
        Value::Record(record) => match record.get("role").or_else(|| record.get("Role")) {
            Some(role) if role.is_truthy() => Role::from(role.to_text().to_lowercase()),
            _ => Role::USER,
        },
        other => {
            let text = format!(
                "A message must be a text or a record, but it is {}",
                other.kind()
            );
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
    };
    let parts = match value.get("content").and_then(Value::as_table) {
        Some(parts) if parts.iter().all(|part| part.get("value").is_some()) => {
            parts.iter().map(part).collect::<Result<_>>()?
        }
        _ => vec![Content::text(text_of_message(value))],
    };
    Ok(Message::new(role, parts))
}

/// A part in the form of an author: `type` and `value`.
fn part(part: &Value) -> Result<Content> {
    let field = |name: &str| part.get(name).map(|value| value.to_text().into_owned());
    let value = field("value").unwrap_or_default();
    let kind = field("type").unwrap_or_default();
    match kind.to_lowercase().as_str() {
        "" | "text" => Ok(Content::text(value)),
        "imageurl" => image(value, field("mediaType").as_deref()),
        "imagefile" => Ok(Content::hosted_file(value)),
        _ => {
            let text = format!("The content type '{kind}' of a message is not supported");
            Err(Error::new(ErrorKind::InvalidValue, text))
        }
    }
}

/// An image at an address, or in a data URI, which has its type in itself.
///
/// # Errors
///
/// The address is not valid.
pub(crate) fn image(address: String, media_type: Option<&str>) -> Result<Content> {
    let is_data = address
        .get(..5)
        .is_some_and(|start| start.eq_ignore_ascii_case("data:"));
    let kind = match media_type {
        None if is_data => None,
        None => Some(kind_of_image(&address)),
        given => given,
    };
    let kind = kind.map(str::to_owned);
    Content::uri(address, kind.as_deref())
}

/// The type of an image from the end of its address.
fn kind_of_image(address: &str) -> &'static str {
    let path = address.split(['?', '#']).next().unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or_default();
    let end = name.rsplit_once('.').map_or("", |(_, end)| end);
    match end.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => "image/*",
    }
}
