//! A long conversation that somebody stored before.

use serde_json::{Value, json};

/// The JSON of a session with `messages` messages. Four of them are one turn: a question, a call, its result and an answer.
#[must_use]
pub fn stored_conversation(messages: usize) -> Value {
    let words =
        "It is sunny in this city today, and the wind is weak. Take a hat with you. ".repeat(4);
    let result = "Sunny, 21 degrees, wind 4 km/h from the west. ".repeat(6);
    let text = |text: &str| json!([{"type": "text", "text": text, "additional_properties": {}}]);
    let message = |place: usize| {
        let turn = place / 4;
        let call = format!("call_before_{turn}");
        let (role, contents) = match place % 4 {
            0 => (
                "user",
                text(&format!("What is the weather in city {turn}?")),
            ),
            1 => (
                "assistant",
                json!([{
                    "type": "function_call", "call_id": call, "name": "get_weather",
                    "arguments": format!("{{\"city\":\"City {turn}\"}}"), "additional_properties": {}
                }]),
            ),
            2 => (
                "tool",
                json!([{
                    "type": "function_result", "call_id": call, "result": result,
                    "items": text(&result), "additional_properties": {}
                }]),
            ),
            _ => ("assistant", text(&words)),
        };
        json!({"type": "message", "role": role, "contents": contents, "additional_properties": {}})
    };
    let messages: Vec<Value> = (0..messages).map(message).collect();
    json!({
        "type": "session",
        "session_id": "a-long-conversation",
        "service_session_id": null,
        "state": {"in_memory": {"messages": messages}}
    })
}
