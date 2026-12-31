//! Parts of a request that Responses, Conversations and Chat Completions share: a file with its data, and a text that must not be empty.

use agent_framework_core::types::{Content, ContentKind, Error};
use agent_framework_hosting::{HostError, HostResult};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use crate::media::type_of_name;

/// A request that has a mistake in its input.
pub(crate) fn wrong(text: impl Into<String>) -> HostError {
    HostError::invalid(text.into())
}

/// The text of a value that must be one and must not be empty.
pub(crate) fn filled(value: Option<&Value>, text: impl FnOnce() -> String) -> HostResult<&str> {
    let value = value.and_then(Value::as_str);
    value
        .filter(|value| !value.is_empty())
        .ok_or_else(|| wrong(text()))
}

/// A file whose data is in the request: a `data:` address, or plain base64. Then the name says the type.
pub(crate) fn file_with_data(field: &str, data: &str, name: Option<&str>) -> HostResult<Content> {
    let (head, payload) = if data.starts_with("data:") {
        let parts = data.split_once(',');
        let parts = parts.filter(|(head, _)| head.ends_with(";base64"));
        let (head, payload) = parts
            .ok_or_else(|| wrong(format!("{field} must be a base64 data URI or plain base64")))?;
        (head.to_owned(), payload)
    } else {
        let guessed = name.and_then(type_of_name);
        let kind = guessed.unwrap_or("application/octet-stream");
        (format!("data:{kind};base64"), data)
    };
    let invalid = |reason: String| wrong(format!("{field} is not valid base64 data: {reason}"));
    // The data stays as text, so the check needs no copy of it.
    check_base64(payload).map_err(|error| invalid(error.to_string()))?;
    Content::uri(format!("{head},{payload}"), None).map_err(|error| invalid(reason(&error)))
}

/// The same as [`file_with_data`], when another field says the type. `data:;base64,` is an address without a type.
pub(crate) fn file_of_type(field: &str, data: &str, kind: &str) -> HostResult<Content> {
    let payload = data.strip_prefix("data:;base64,");
    let payload = payload.or_else(|| (!data.starts_with("data:")).then_some(data));
    match payload {
        Some(payload) => file_with_data(field, &format!("data:{kind};base64,{payload}"), None),
        None => file_with_data(field, data, None),
    }
}

/// Reads the text in steps, so a large file needs no second place in the memory.
fn check_base64(text: &str) -> Result<(), base64::DecodeError> {
    const STEP: usize = 4096;
    let mut room = [0_u8; STEP];
    let mut rest = text.as_bytes();
    loop {
        // Only the last step can have the signs at the end.
        let (step, later) = rest.split_at(rest.len().min(STEP));
        match STANDARD.decode_slice(step, &mut room) {
            Ok(_) => {}
            Err(base64::DecodeSliceError::DecodeError(error)) => return Err(error),
            Err(base64::DecodeSliceError::OutputSliceTooSmall) => {
                return Err(base64::DecodeError::InvalidLength(step.len()));
            }
        }
        if later.is_empty() {
            return Ok(());
        }
        if step.ends_with(b"=") {
            return Err(base64::DecodeError::InvalidByte(STEP - 1, b'='));
        }
        rest = later;
    }
}

/// Gives a file its name.
pub(crate) fn set_name(content: &mut Content, name: Option<&str>) {
    let name = name.map(str::to_owned);
    if let Some(media) = content.as_media_mut() {
        media.name = name;
    } else if let ContentKind::HostedFile(file) = &mut content.kind {
        file.name = name;
    }
}

/// The text of an error about the input of the caller. It has nothing of the server.
pub(crate) fn reason(error: &Error) -> String {
    error.message().to_owned()
}
