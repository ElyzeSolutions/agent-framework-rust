//! The next request brings each reasoning back one time, with its signature.

use agent_framework_core::Delivery;
use agent_framework_core::types::{ChatResponse, Content, Message, Role};
use serde_json::{Value, json};

use super::{replayed, stateless, talk, written};
use crate::answers::{
    added, answer, body, delta, done, props, stream, types, whole, whole_part, with,
};

fn reasoning(id: &str, signature: &str) -> Value {
    json!({"type": "reasoning", "id": id, "encrypted_content": signature})
}

fn question() -> Message {
    Message::user("What's the weather?")
}

fn asked() -> Value {
    let text = json!({"type": "input_text", "text": "What's the weather?"});
    json!({"type": "message", "role": "user", "content": [text]})
}

fn result(call_id: &str) -> Message {
    let result = Content::function_result(call_id, "Sunny");
    Message::new(Role::TOOL, vec![result])
}

/// A saved conversation continues after a restart. Python saves it for a session and for a workflow; both are JSON here.
#[test]
fn test_streamed_reasoning_function_group_survives_serialization_for_stateless_replay() {
    let call = json!({"type": "function_call", "call_id": "call_streamed", "name": "get_weather"});
    let mut call = added(&call);
    let arguments = r#"{"location":"Seattle"}"#;
    let mut arguments = delta("function_call_arguments", "fc_streamed", arguments);
    for event in [&mut call, &mut arguments] {
        event["output_index"] = json!(1);
    }
    let read = stream(&[
        delta(
            "reasoning_summary_text",
            "rs_streamed",
            "I should check the weather.",
        ),
        done(&reasoning("rs_streamed", "encrypted-streamed-reasoning")),
        call,
        arguments,
    ]);

    let saved = serde_json::to_string(&read.answer().messages[0]).unwrap();
    let restored: Message = serde_json::from_str(&saved).unwrap();
    let found = restored.contents[0].as_reasoning().unwrap();
    assert_eq!(found.id.as_deref(), Some("rs_streamed"));
    assert_eq!(found.text.as_deref(), Some("I should check the weather."));
    let signature = found.protected_data.as_deref();
    assert_eq!(signature, Some("encrypted-streamed-reasoning"));
    assert_eq!(
        types(&restored.contents),
        ["text_reasoning", "function_call"]
    );

    let input = replayed(&[question(), restored, result("call_streamed")]);
    let expected = json!([
        asked(),
        {
            "type": "reasoning",
            "id": "rs_streamed",
            "summary": [{"type": "summary_text", "text": "I should check the weather."}],
            "encrypted_content": "encrypted-streamed-reasoning",
        },
        {
            "call_id": "call_streamed",
            "id": "fc_streamed",
            "type": "function_call",
            "name": "get_weather",
            "arguments": r#"{"location":"Seattle"}"#,
        },
        {"call_id": "call_streamed", "type": "function_call_output", "output": "Sunny"},
    ]);
    assert_eq!(input, expected);
}

/// A reasoning item of the next request with this text.
fn reasoning_text(id: &str, text: &str, signature: &str) -> Value {
    json!({
        "type": "reasoning",
        "id": id,
        "summary": [],
        "content": [{"type": "reasoning_text", "text": text}],
        "encrypted_content": signature,
    })
}

#[test]
fn test_streamed_reasoning_text_replays_as_reasoning_content() {
    let (id, text, signature) = ("rs_1", "Private reasoning text", "encrypted-reasoning-text");
    let read = stream(&[
        delta("reasoning_text", id, text),
        done(&reasoning(id, signature)),
    ]);
    let input = replayed(&read.answer().messages);
    assert_eq!(input, json!([reasoning_text(id, text, signature)]));
}

/// Checks the reasoning of the first answer, and that the second request has it one time.
fn check_stored_once(first: String, delivery: Delivery, id: &str, text: &str, signature: &str) {
    let next = |answer: &ChatResponse| {
        let mut messages = vec![Message::user("Think about this")];
        messages.extend(answer.messages.clone());
        messages.push(Message::user("Continue"));
        messages
    };
    let (answer, request) = talk(first, delivery, stateless(), next);
    let reasoning = &answer.messages[0].contents[0];
    assert_eq!(
        reasoning.as_reasoning().unwrap().text.as_deref(),
        Some(text)
    );
    let expected = json!({
        "openai": {"reasoning_text": true, "item_id": id, "content_index": 0},
        "reasoning_text": true,
    });
    assert_eq!(props(reasoning), expected);

    let items = request["input"].as_array().unwrap().iter();
    let items: Vec<_> = items.filter(|item| item["type"] == "reasoning").collect();
    assert_eq!(items, [&reasoning_text(id, text, signature)]);
}

#[test]
fn test_streamed_reasoning_text_is_stored_once_and_replayed() {
    let (id, text, signature) = ("rs_1", "Private reasoning", "encrypted-reasoning");
    let mut snapshot = reasoning(id, signature);
    snapshot["content"] = json!([{"type": "reasoning_text", "text": text}]);
    snapshot["summary"] = json!([]);
    let end = done(&reasoning(id, signature));
    for events in [
        vec![delta("reasoning_text", id, text), end.clone()],
        vec![whole_part("reasoning_text", id, "text", text), end],
        vec![added(&snapshot)],
    ] {
        let mut events = events;
        let answer = with(json!({"id": "resp-1"}));
        events.push(json!({"type": "response.completed", "response": answer}));
        check_stored_once(body(&events), Delivery::Streamed, id, text, signature);
    }
}

#[test]
fn test_streamed_summary_and_reasoning_text_replay_as_one_provider_item() {
    let read = stream(&[
        delta("reasoning_summary_text", "rs_mixed", "Visible summary"),
        delta("reasoning_text", "rs_mixed", "Private reasoning"),
        done(&reasoning("rs_mixed", "encrypted-mixed")),
    ]);
    let contents = read.contents();
    let found: Vec<_> = contents
        .iter()
        .map(|content| {
            (
                content.as_reasoning().unwrap().text.as_deref(),
                props(content),
            )
        })
        .collect();
    let summary = json!({"openai": {"item_id": "rs_mixed", "summary_index": 0}});
    let text = json!({
        "openai": {"reasoning_text": true, "item_id": "rs_mixed", "content_index": 0},
        "reasoning_text": true,
    });
    let expected = [
        (Some("Visible summary"), summary),
        (Some("Private reasoning"), text),
    ];
    assert_eq!(found, expected);
    let last = contents[1].as_reasoning().unwrap();
    assert_eq!(last.protected_data.as_deref(), Some("encrypted-mixed"));

    let mut expected = reasoning_text("rs_mixed", "Private reasoning", "encrypted-mixed");
    expected["summary"] = json!([{"type": "summary_text", "text": "Visible summary"}]);
    assert_eq!(replayed(&read.answer().messages), json!([expected]));
}

#[test]
fn test_non_streaming_reasoning_function_group_round_trips_for_stateless_replay() {
    let mut item = reasoning("rs_123", "encrypted-reasoning");
    item["content"] = json!([{"type": "reasoning_text", "text": "Reasoning step"}]);
    item["summary"] = json!([{"type": "summary_text", "text": "Visible summary"}]);
    let call = json!({
        "type": "function_call",
        "id": "fc_123",
        "call_id": "call_123",
        "name": "get_weather",
        "arguments": r#"{"location":"Amsterdam"}"#,
        "status": "completed",
    });
    let answer = whole(json!([item, call]));
    let contents = &answer.messages[0].contents;
    let expected = ["text_reasoning", "text_reasoning", "function_call"];
    assert_eq!(types(contents), expected);
    let texts = ["Reasoning step", "Visible summary"];
    for (content, text) in contents.iter().zip(texts) {
        assert_eq!(content.as_reasoning().unwrap().text.as_deref(), Some(text));
    }
    let first = contents[0].as_reasoning().unwrap();
    assert_eq!(first.protected_data.as_deref(), Some("encrypted-reasoning"));

    let mut messages = vec![question()];
    messages.extend(answer.messages.clone());
    messages.push(result("call_123"));
    let mut options = stateless();
    let include = json!(["message.output_text.logprobs"]);
    options.extra.insert("include".into(), include);
    let request = written(messages, options);
    let include = json!([
        "message.output_text.logprobs",
        "reasoning.encrypted_content"
    ]);
    assert_eq!(request["include"], include);
    let output = json!({"call_id": "call_123", "type": "function_call_output", "output": "Sunny"});
    assert_eq!(request["input"], json!([asked(), item, call, output]));
}

#[test]
fn test_non_streaming_reasoning_text_is_stored_once_and_replayed() {
    let (id, text, signature) = ("rs_1", "Private reasoning text", "encrypted-reasoning");
    let mut item = reasoning(id, signature);
    item["content"] = json!([{"type": "reasoning_text", "text": text}]);
    item["summary"] = json!([]);
    let first = answer(json!([item])).to_string();
    check_stored_once(first, Delivery::Whole, id, text, signature);
}
