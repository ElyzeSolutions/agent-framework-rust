//! `input`: the messages of the caller.

use agent_framework_core::types::{Error, JsonMap, Message, Role};
use serde_json::{Value, json};

use super::messages::{are_messages, change, follow, steps};
use super::{contents_from_wire, contents_to_wire, role_or, unusable};

/// The contract knows three writers of an input.
fn input_role(role: &Role) -> &str {
    match role_or(role.as_str(), "user") {
        known @ ("user" | "system") => known,
        _ => "external",
    }
}

fn input_message(message: &Message) -> Value {
    json!({
        "role": input_role(&message.role),
        "content": contents_to_wire(&message.contents),
    })
}

/// The content and the role. One message is its content; several are a list with a role each.
pub(crate) fn input_to_wire(messages: &[Message]) -> (Value, &str) {
    match messages {
        [one] => (contents_to_wire(&one.contents), input_role(&one.role)),
        several => (several.iter().map(input_message).collect(), "user"),
    }
}

/// Writes what a hook made of the input. After an error the messages are as they were.
pub(crate) fn write_input(
    messages: &mut Vec<Message>,
    before: &Value,
    after: &Value,
) -> Result<(), Error> {
    let Value::Object(after) = after else {
        return Err(unusable(
            "agent-hooks input transform must produce an input object target.",
        ));
    };
    let role = changed_role(messages, before, after)?;
    let content = after.get("content").unwrap_or(&Value::Null);
    if Some(content) != before.get("content") {
        match messages.as_mut_slice() {
            [one] if !are_messages(content) => change(one, contents_from_wire(content, "input")?),
            several => {
                let before: Vec<Value> = several.iter().map(input_message).collect();
                let steps = steps(&before, content, "input")?;
                follow(messages, steps);
            }
        }
    }
    if let (Some(role), Some(first)) = (role, messages.first_mut()) {
        first.role = role;
    }
    Ok(())
}

/// The role belongs to the message only when there is one. Else it says nothing about one of them.
fn changed_role(
    messages: &[Message],
    before: &Value,
    after: &JsonMap,
) -> Result<Option<Role>, Error> {
    let role = after.get("role");
    if role == before.get("role") {
        return Ok(None);
    }
    match role.and_then(Value::as_str) {
        Some(role) if messages.len() == 1 && !role.is_empty() => Ok(Some(role.to_owned().into())),
        _ => Err(unusable(
            "agent-hooks input transform changed the input role in a way that cannot be written back.",
        )),
    }
}
