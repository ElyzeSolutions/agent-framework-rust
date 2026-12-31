//! `AgentHooksCodecTests.cs`: from the values of the framework to the JSON of the contract, and back.
//!
//! .NET calls its codecs directly. They are private here, so these tests go through a run.

mod input;
mod model;
mod output;
mod tools;

use agent_framework_core::types::{Content, Message, Role};
use serde_json::{Value, json};

/// The library of the contract itself refuses a whole value that is no object.
const NO_OBJECT: &str = "host_error:context_invalid";

/// A small picture.
fn image() -> Content {
    Content::uri("data:image/png;base64,AQID", Some("image/png")).unwrap()
}

/// The same picture as a hook writes it.
fn image_wire() -> Value {
    Value::Object(image().to_json())
}

/// A message with an id, so nobody joins it with its neighbor.
fn message(role: Role, id: &str, contents: Vec<Content>) -> Message {
    let mut message = Message::new(role, contents);
    message.message_id = Some(id.to_owned());
    message
}

/// The role, the id and the text of each message.
fn brief(messages: &[Message]) -> Value {
    let one = |one: &Message| json!([one.role.as_str(), one.message_id, one.text()]);
    messages.iter().map(one).collect()
}
