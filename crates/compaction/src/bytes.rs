//! How many bytes the parts of a message have, for a budget that does not depend on a tokenizer.

use agent_framework_core::types::{
    Arguments, Content, ContentKind, FunctionResult, MediaContent, Message,
};
use serde_json::Value;

/// The bytes of all parts of a message: texts in UTF-8, and files with their real size.
///
/// Token counts do not count here, because a service never gets them. The role, the ids of the message and its properties do not
/// count either.
#[must_use]
pub fn message_bytes(message: &Message) -> u64 {
    all_bytes(&message.contents)
}

fn all_bytes(contents: &[Content]) -> u64 {
    contents
        .iter()
        .map(content_bytes)
        .fold(0, u64::saturating_add)
}

fn content_bytes(content: &Content) -> u64 {
    let texts = |texts: &[Option<&str>]| texts.iter().flatten().map(|text| size(text)).sum();
    match &content.kind {
        ContentKind::Text(text) => size(&text.text),
        ContentKind::Reasoning(reasoning) => texts(&[
            reasoning.text.as_deref(),
            reasoning.protected_data.as_deref(),
        ]),
        ContentKind::Data(media) | ContentKind::Uri(media) => media_bytes(content, media),
        ContentKind::HostedFile(file) => texts(&[
            Some(&file.file_id),
            file.media_type.as_deref(),
            file.name.as_deref(),
        ]),
        ContentKind::Error(error) => texts(&[
            error.message.as_deref(),
            error.error_code.as_deref(),
            error.error_details.as_deref(),
        ]),
        ContentKind::FunctionCall(call) => {
            let arguments = call.arguments.as_ref().map_or(0, arguments_bytes);
            size(&call.call_id) + size(&call.name) + arguments
        }
        ContentKind::FunctionResult(result) => size(&result.call_id) + result_bytes(result),
        ContentKind::Usage(_) => 0,
        // .NET counts nothing here. Then a large result of a tool of the service has no size.
        _ => size(&Value::Object(content.to_json()).to_string()),
    }
}

/// A file inside of the message has the size of its bytes, not the size of its base64 text.
fn media_bytes(content: &Content, media: &MediaContent) -> u64 {
    let data = match content.base64_data() {
        Ok(Some(data)) => base64_bytes(data),
        _ => size(&media.uri),
    };
    let names = [&media.media_type, &media.name, &media.file_id];
    data + names
        .into_iter()
        .flatten()
        .map(|name| size(name))
        .sum::<u64>()
}

/// Without decoding: a file can be large, and only its size counts.
fn base64_bytes(data: &str) -> u64 {
    let letters = data
        .bytes()
        .filter(|letter| !letter.is_ascii_whitespace() && *letter != b'=')
        .count();
    let letters = u64::try_from(letters).unwrap_or(u64::MAX);
    letters / 4 * 3 + (letters % 4) * 3 / 4
}

/// The names and the values, without the signs of JSON. A text that is not a JSON object counts as it is.
fn arguments_bytes(arguments: &Arguments) -> u64 {
    let parsed;
    let map = match arguments {
        Arguments::Map(map) => map,
        Arguments::Text(text) => match serde_json::from_str(text) {
            Ok(Value::Object(map)) => {
                parsed = map;
                &parsed
            }
            _ => return size(text),
        },
    };
    map.iter()
        .map(|(name, value)| size(name) + value_bytes(value))
        .sum()
}

/// The parts of a result can have files, which its text does not have.
fn result_bytes(result: &FunctionResult) -> u64 {
    match (&result.items, &result.result) {
        (Some(items), _) if !items.is_empty() => all_bytes(items),
        (_, Some(value)) => value_bytes(value),
        _ => 0,
    }
}

fn value_bytes(value: &Value) -> u64 {
    match value {
        Value::Null => 0,
        Value::String(text) => size(text),
        other => size(&other.to_string()),
    }
}

fn size(text: &str) -> u64 {
    u64::try_from(text.len()).unwrap_or(u64::MAX)
}
