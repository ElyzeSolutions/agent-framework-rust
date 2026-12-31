//! The strict form of a `data:` address that may leave this program.

use agent_framework_core::types::{Error, ErrorKind, Result};

/// How much of a wrong address an error shows. The rest can be a whole file.
const SHOWN: usize = 60;

/// The base64 text of a `data:` address.
///
/// The address needs a media type, only parameters with a value, and the mark `;base64`. White space is not allowed. This is stricter
/// than [`DataUri`](agent_framework_core::types::DataUri): another agent gets the bytes, so nothing is guessed.
///
/// # Errors
///
/// The address has another form.
pub fn base64_of(uri: &str) -> Result<&str> {
    parse(uri).ok_or_else(|| {
        let start: String = uri.chars().take(SHOWN).collect();
        let rest = if start.len() < uri.len() { "..." } else { "" };
        let message = format!("Invalid data URI format: {start}{rest}");
        Error::new(ErrorKind::AgentInvalidRequest, message)
    })
}

fn parse(uri: &str) -> Option<&str> {
    let (head, data) = uri.strip_prefix("data:")?.split_once(',')?;
    let mut parts = head.strip_suffix(";base64")?.split(';');
    let has_type = parts.next().is_some_and(|name| !name.is_empty());
    let is_parameter = |part: &str| {
        part.split_once('=')
            .is_some_and(|(name, value)| !name.is_empty() && !value.is_empty())
    };
    let is_base64 = |letter: u8| letter.is_ascii_alphanumeric() || b"+/=".contains(&letter);
    (has_type && parts.all(is_parameter) && data.bytes().all(is_base64)).then_some(data)
}
