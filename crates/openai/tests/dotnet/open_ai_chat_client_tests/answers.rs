//! Whole answers.

use agent_framework_core::types::{ChatResponse, FinishReason, UsageDetails};
use agent_framework_openai::completions::ReasoningField;
use serde_json::{Value, json};

use crate::completions::{read, read_with};

fn usage() -> Value {
    json!({
        "prompt_tokens": 8,
        "completion_tokens": 9,
        "total_tokens": 17,
        "prompt_tokens_details": {"cached_tokens": 13},
        "completion_tokens_details": {"reasoning_tokens": 90},
    })
}

fn answer(message: Value, reason: &str) -> ChatResponse {
    let answer = read(&json!({
        "id": "chatcmpl-1",
        "object": "chat.completion",
        "created": 1_727_888_631,
        "model": "gpt-4o-mini-2024-07-18",
        "choices": [{"index": 0, "message": message, "logprobs": null, "finish_reason": reason}],
        "usage": usage(),
        "system_fingerprint": "fp_f85bea6784",
    }))
    .unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("chatcmpl-1"));
    assert_eq!(answer.messages[0].message_id.as_deref(), Some("chatcmpl-1"));
    assert_eq!(answer.model.as_deref(), Some("gpt-4o-mini-2024-07-18"));
    let created = "2024-10-02T17:03:51.000000Z";
    assert_eq!(answer.created_at.as_deref(), Some(created));
    let fingerprint = &answer.additional_properties["system_fingerprint"];
    assert_eq!(fingerprint, "fp_f85bea6784");
    let counts = answer.usage_details.as_ref().unwrap();
    let count = |name| counts.get(name);
    assert_eq!(count(UsageDetails::INPUT), Some(8));
    assert_eq!(count(UsageDetails::OUTPUT), Some(9));
    assert_eq!(count(UsageDetails::TOTAL), Some(17));
    assert_eq!(count(UsageDetails::CACHE_READ), Some(13));
    assert_eq!(count(UsageDetails::REASONING), Some(90));
    // .NET says 0 for a count that the service did not send.
    assert_eq!(count("prompt/audio_tokens"), None);
    answer
}

#[test]
fn basic_request_response_non_streaming() {
    let text = "Hello! How can I assist you today?";
    let message = json!({"role": "assistant", "content": text, "refusal": null});
    let answer = answer(message, "stop");
    assert_eq!(answer.text(), text);
    assert_eq!(answer.messages[0].contents.len(), 1);
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
}

#[test]
fn function_call_content_non_streaming() {
    let function = json!({"name": "GetPersonAge", "arguments": "{\"personName\":\"Alice\"}"});
    let answer = answer(
        json!({
            "role": "assistant",
            "content": null,
            "tool_calls": [{"id": "call_8qb", "type": "function", "function": function}],
            "refusal": null,
        }),
        "tool_calls",
    );
    assert_eq!(answer.text(), "");
    assert_eq!(answer.finish_reason, Some(FinishReason::TOOL_CALLS));
    let [content] = answer.messages[0].contents.as_slice() else {
        panic!("{answer:?}")
    };
    let call = content.as_function_call().unwrap();
    assert_eq!((&*call.call_id, &*call.name), ("call_8qb", "GetPersonAge"));
    let arguments = Value::Object(call.arguments_map());
    assert_eq!(arguments, json!({"personName": "Alice"}));
}

/// .NET always looks for this field. Here the client of the service says that it has one.
#[test]
fn reasoning_content_non_streaming_surfaced_as_text_reasoning_content() {
    let thought = "We just compare decimals: 9.11 vs 9.8. 9.8 > 9.11. Answer briefly.";
    let body = json!({
        "id": "c48a440c7dd64389b7fbe908e006ba3d",
        "object": "chat.completion",
        "created": 1_770_959_477,
        "model": "gpt-oss-120b",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": "9.8 is larger.",
                "reasoning_content": thought,
            },
            "finish_reason": "stop",
        }],
    });
    let answer = read_with(ReasoningField("reasoning_content"), &body).unwrap();
    let [reasoning, text] = answer.messages[0].contents.as_slice() else {
        panic!("{answer:?}")
    };
    let reasoning = reasoning.as_reasoning().unwrap();
    assert_eq!(reasoning.text.as_deref(), Some(thought));
    assert_eq!(text.as_text(), Some("9.8 is larger."));
}
