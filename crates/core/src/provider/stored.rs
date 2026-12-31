//! The form of a message in a store.

use agent_framework_types::{Error, ErrorKind, Message, Result};
use serde::Deserialize;
use serde_json::Value;

/// How many lists and maps can be inside each other in a stored message. `serde_json` reads 127, and a store or the answer of a
/// service puts some around the message.
const DEEPEST: usize = 120;

/// The JSON of a message, for a [`HistoryStore`](super::HistoryStore).
///
/// What a store accepts it must give back. One message that nobody can read again would make the whole conversation unreadable, so it
/// is an error here. Call this for all messages of a save before the first one is written.
///
/// # Errors
///
/// The message has more than 120 lists and maps inside each other, or a part of it has no valid JSON form.
pub fn stored_json(message: &Message) -> Result<Value> {
    let refused = |text: String| Error::new(ErrorKind::Storage, text);
    let json = serde_json::to_value(message)?;
    if is_deeper(&json, DEEPEST) {
        return Err(refused(format!(
            "A message has more than {DEEPEST} lists and maps inside each other. Nobody could read it again, so it is not saved."
        )));
    }
    match Message::deserialize(&json) {
        Ok(_) => Ok(json),
        Err(error) => {
            let text = "A message cannot be read again from its JSON, so it is not saved.";
            Err(refused(text.to_owned()).with_source(error))
        }
    }
}

fn is_deeper(value: &Value, left: usize) -> bool {
    let is_deeper = |part: &Value| left == 0 || is_deeper(part, left - 1);
    match value {
        Value::Array(list) => left == 0 || list.iter().any(is_deeper),
        Value::Object(map) => left == 0 || map.values().any(is_deeper),
        _ => false,
    }
}
