//! Writes server-sent events.

use serde::Serialize;

/// The end of a stream of the service of OpenAI.
pub const DONE: &str = "data: [DONE]\n\n";

/// An event with a name. The data is JSON in one line.
///
/// # Errors
///
/// The data has no JSON form.
pub fn event(name: &str, data: &impl Serialize) -> serde_json::Result<String> {
    let json = serde_json::to_string(data)?;
    Ok(format!("event: {name}\ndata: {json}\n\n"))
}

/// An event without a name.
///
/// # Errors
///
/// The data has no JSON form.
pub fn data(data: &impl Serialize) -> serde_json::Result<String> {
    let json = serde_json::to_string(data)?;
    Ok(format!("data: {json}\n\n"))
}
