//! `packages/hosting-a2a/tests/hosting_a2a/test_conversion.py`.

use agent_framework_a2a::Modes;
use agent_framework_a2a::protocol::{Message as WireMessage, Part, Role};
use agent_framework_core::types::{Content, Message, Role as OwnRole};
use serde_json::{Value, json};

mod from_run;
mod labels;
mod to_run;
mod values;
mod workflows;

fn modes<const N: usize>(names: [&str; N]) -> Modes {
    Modes::new(names).unwrap()
}

fn message(parts: Vec<Part>) -> WireMessage {
    WireMessage {
        message_id: "message-1".to_owned(),
        ..WireMessage::new(Role::User, parts)
    }
}

fn assistant(contents: Vec<Content>) -> Message {
    Message::new(OwnRole::ASSISTANT, contents)
}

fn user(contents: Vec<Content>) -> Message {
    Message::new(OwnRole::USER, contents)
}

/// The metadata of a part as JSON.
fn metadata(part: &Part) -> Value {
    json!(part.metadata)
}
