//! Texts and calls of an answer, and its probabilities.

use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::types;
use crate::completions::{choice, client_of, completion, delta, message, send, stream};
use crate::requests::{Service, hello, open, whole};

#[test]
fn test_chat_response_content_order_text_before_tool_calls() {
    let text = "I'll help you with that calculation.";
    let function = json!({"name": "calculate", "arguments": "{\"x\": 5, \"y\": 3}"});
    let message = message(json!({
        "role": "assistant",
        "content": text,
        "tool_calls": [{"id": "call-123", "type": "function", "function": function}],
    }));
    assert_eq!(types(&message.contents), ["text", "function_call"]);
    assert_eq!(message.contents[0].as_text(), Some(text));
    let call = message.contents[1].as_function_call().unwrap();
    assert_eq!(call.name, "calculate");
}

fn probabilities(token: &str, logprob: f64) -> Value {
    let bytes = token.as_bytes();
    json!({"content": [{"token": token, "bytes": bytes, "logprob": logprob, "top_logprobs": []}]})
}

#[test]
fn test_streaming_final_response_preserves_latest_logprobs_across_null_chunks() {
    let piece = |delta: Value, logprobs: Value, reason: Value| {
        choice(json!({"delta": delta, "logprobs": logprobs, "finish_reason": reason}))
    };
    let latest = probabilities("lo", -0.2);
    let read = stream(&[
        piece(json!({"role": "assistant"}), Value::Null, Value::Null),
        piece(
            json!({"content": "hel"}),
            probabilities("hel", -0.1),
            Value::Null,
        ),
        piece(json!({}), Value::Null, Value::Null),
        piece(json!({"content": "lo"}), latest.clone(), Value::Null),
        piece(json!({}), Value::Null, json!("stop")),
    ]);
    assert_eq!(read.answer().text(), "hello");
    assert_eq!(read.answer().additional_properties["logprobs"], latest);
}

#[test]
fn test_streaming_final_response_without_logprobs_has_no_logprobs_metadata() {
    let read = stream(&[
        delta(json!({"role": "assistant", "content": "ordinary "})),
        delta(json!({"role": "assistant", "content": "text"})),
        choice(json!({"delta": {}, "finish_reason": "stop", "logprobs": null})),
    ]);
    assert_eq!(read.answer().text(), "ordinary text");
    let properties = &read.answer().additional_properties;
    assert!(!properties.contains_key("logprobs"));
}

#[test]
fn test_parse_response_with_dict_response_format() {
    let text = json!({"role": "assistant", "content": r#"{"answer": "Hello"}"#});
    let service = Service::with(StatusCode::OK, &completion(text));
    let schema = json!({"type": "object", "properties": {"answer": {"type": "string"}}});
    let request = whole(hello(open(json!({"response_format": schema}))));
    let answer = send(&client_of(&service), request).unwrap();
    let value: Value = answer.parse().unwrap().unwrap();
    assert_eq!(value, json!({"answer": "Hello"}));
}
