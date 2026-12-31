//! `output`: the answer of the agent.

use agent_framework_core::types::{AgentResponse, Error, Message, Raw};
use serde_json::Value;

use super::messages::{change, follow, steps};
use super::{contents_from_wire, message_to_wire, unusable};

/// One message with a plain text is this text. Everything else is a list of messages.
pub(crate) fn output_to_wire(messages: &[Message]) -> Value {
    if let [one] = messages {
        let mut message = message_to_wire(one);
        if let Some(text @ Value::String(_)) = message.get_mut("content") {
            return text.take();
        }
        return Value::Array(vec![message]);
    }
    messages.iter().map(message_to_wire).collect()
}

/// Writes what a hook made of the answer. After an error the answer is as it was.
pub(crate) fn write_output(
    response: &mut AgentResponse,
    before: &Value,
    after: &Value,
) -> Result<(), Error> {
    let Value::Object(after) = after else {
        return Err(unusable(
            "agent-hooks output transform must produce an output object target.",
        ));
    };
    let content = after.get("content").unwrap_or(&Value::Null);
    if Some(content) == before.get("content") {
        return Ok(());
    }
    match (content, response.messages.as_mut_slice()) {
        (Value::Null, _) => response.messages.clear(),
        (Value::String(_), [one]) => change(one, contents_from_wire(content, "output")?),
        (Value::String(text), _) => response.messages = vec![Message::assistant(text)],
        (_, several) => {
            let before: Vec<Value> = several.iter().map(message_to_wire).collect();
            let steps = steps(&before, content, "output")?;
            follow(&mut response.messages, steps);
        }
    }
    response.raw = Raw::default();
    Ok(())
}
