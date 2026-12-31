//! `OpenAIChatClientTests.cs`

mod answers;
mod requests;
mod streams;
mod telemetry;

use agent_framework_core::types::{Content, Message, Role};
use serde_json::json;

use crate::requests::stateless;

#[test]
fn multi_part_system_message_non_streaming() {
    let texts = ["You are a really nice friend.", "Really nice."];
    let system = Message::new(Role::SYSTEM, texts.map(Content::text).to_vec());
    assert_eq!(
        json!(stateless(&[system, Message::user("hello!")])),
        json!([
            {
                "type": "message",
                "role": "system",
                "content": [
                    {"type": "input_text", "text": texts[0]},
                    {"type": "input_text", "text": texts[1]},
                ],
            },
            {
                "type": "message",
                "role": "user",
                "content": [{"type": "input_text", "text": "hello!"}],
            },
        ])
    );
}
