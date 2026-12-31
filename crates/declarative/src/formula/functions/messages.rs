//! Messages of a conversation. `PowerFx` does not have these functions; the framework adds them.

use super::Function;
use super::call::{Call, give};
use crate::formula::eval::Evaluated;
use crate::value::{Record, Value};

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("AgentMessage", 1, 1, |call| message(call, "assistant")),
    Function::new("AssistantMessage", 1, 1, |call| message(call, "assistant")),
    Function::new("MessageText", 1, 1, |call| {
        let value = call.value(0)?;
        let text = match &*value {
            Value::Table(messages) => messages.last().map(text_of_message),
            message => Some(text_of_message(message)),
        };
        let text = text.unwrap_or_default();
        call.spend(text.len())?;
        give(text)
    }),
    Function::new("SystemMessage", 1, 1, |call| message(call, "system")),
    Function::new("UserMessage", 1, 1, |call| message(call, "user")),
];

fn message<'v>(call: Call<'v>, role: &str) -> Evaluated<'v> {
    let value = call.value(0)?;
    let text = value.to_text().into_owned();
    call.spend(text.len())?;
    give(Record::new().with("role", role).with("text", text))
}

/// The text of one message: of a plain text, of a short form with `text` or `content`, or of a message of the framework, where
/// `contents` holds the parts.
pub(crate) fn text_of_message(message: &Value) -> String {
    let Value::Record(record) = message else {
        return match message {
            Value::Table(_) => String::new(),
            value => value.to_text().into_owned(),
        };
    };
    let short = ["text", "Text", "content"]
        .into_iter()
        .find_map(|name| record.get(name));
    if let Some(value) = short {
        return match value.get("text") {
            Some(text) => text.to_text().into_owned(),
            None => value.to_text().into_owned(),
        };
    }
    let parts = record.get("contents").and_then(Value::as_table);
    let texts = parts.unwrap_or_default().iter().filter_map(|part| {
        let text = part.get("text")?;
        Some(text.to_text())
    });
    texts.collect::<Vec<_>>().join(" ")
}
