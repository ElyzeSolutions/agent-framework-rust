//! Texts, refusals, and which message they belong to.

use agent_framework_core::types::{ChatResponse, MergeMode, Message};
use serde_json::{Value, json};

use crate::answers::{
    added, answer, context, delta, done, only, props, read, stream, to_json, types, update, whole,
    whole_part,
};

#[test]
fn test_response_content_creation_with_refusal() {
    let part = json!({"type": "refusal", "refusal": "I cannot provide that information."});
    let answer = whole(json!([{"type": "message", "content": [part]}]));
    let content = only(&answer.messages[0].contents);
    assert_eq!(
        to_json(content),
        json!({
            "type": "text",
            "text": "I cannot provide that information.",
            "additional_properties": {
                "core": {"model_output_kind": "refusal"},
                "model_output_kind": "refusal",
            },
        })
    );
}

#[test]
fn test_streaming_refusal_delta_creates_marked_text() {
    let event = json!({"type": "response.refusal.delta", "delta": "I cannot help with that."});
    let update = update(event);
    let content = only(&update.contents);
    assert_eq!(content.as_text(), Some("I cannot help with that."));
    assert_eq!(
        Value::Object(content.additional_properties.clone()),
        json!({
            "core": {"model_output_kind": "refusal"},
            "model_output_kind": "refusal",
        })
    );
}

#[test]
fn test_streaming_text_done_events_replace_deltas() {
    let logprobs = |mut event: Value| {
        event["logprobs"] = json!([]);
        event
    };
    let text = json!({
        "openai": {"item_id": "message_1", "content_index": 0, "logprobs": []},
        "logprobs": [],
    });
    let refusal = json!({
        "model_output_kind": "refusal",
        "openai": {"item_id": "message_2", "content_index": 0},
    });
    let cases = [
        (
            logprobs(delta("output_text", "message_1", "Hello ")),
            logprobs(whole_part(
                "output_text",
                "message_1",
                "text",
                "Hello world",
            )),
            "Hello world",
            text,
        ),
        (
            delta("refusal", "message_2", "I cannot "),
            whole_part("refusal", "message_2", "refusal", "I cannot help."),
            "I cannot help.",
            refusal,
        ),
    ];
    for (first, last, expected, expected_props) in cases {
        let read = stream(&[first, last]);
        let [first, last] = [0, 1].map(|index| only(&read.updates[index].contents));
        assert_eq!(first.merge_mode, Some(MergeMode::Append));
        assert_eq!(last.merge_mode, Some(MergeMode::Replace));
        let core = &last.additional_properties["core"];
        assert!(core["stream_part_id"].is_string());
        assert_eq!(
            first.additional_properties["core"]["stream_part_id"],
            core["stream_part_id"]
        );
        assert_eq!(
            core.get("model_output_kind"),
            expected_props.get("model_output_kind")
        );
        assert_eq!(props(last), expected_props);
        assert_eq!(read.contents()[0].as_text(), Some(expected));
    }
}

#[test]
fn test_streaming_text_snapshots_preserve_separate_output_messages() {
    let texts = [
        "Checking the refund policy.",
        "The refund requires approval.",
    ];
    for (kind, field) in [("output_text", "text"), ("refusal", "refusal")] {
        let events: Vec<_> = (0..)
            .zip(texts)
            .flat_map(|(index, text)| {
                let id = format!("message_{index}");
                [delta(kind, &id, text), whole_part(kind, &id, field, text)]
            })
            .collect();
        let read = stream(&events);
        let messages = &read.answer().messages;
        let found: Vec<_> = messages.iter().map(|message| message.text()).collect();
        assert_eq!(found, texts);
    }
}

#[test]
fn test_streaming_and_non_streaming_preserve_output_message_boundaries() {
    let message = |id: &str, text: &str| {
        json!({
            "type": "message",
            "id": id,
            "role": "assistant",
            "status": "completed",
            "content": [{"type": "output_text", "text": text, "annotations": [], "logprobs": []}],
        })
    };
    let first = "Checking the refund policy.";
    let second = "The refund requires approval.";
    let reasoning = json!({
        "type": "reasoning",
        "id": "reasoning_0",
        "content": [{
            "type": "reasoning_text",
            "text": "The amount exceeds the automatic refund threshold.",
        }],
        "summary": [],
        "status": "completed",
    });
    let call = json!({
        "type": "function_call",
        "id": "function_0",
        "call_id": "call_0",
        "name": "refund",
        "arguments": r#"{"amount": 125}"#,
        "status": "completed",
    });
    let mut context = context();
    context.store = Some(false);
    let output = json!([
        message("message_0", first),
        reasoning,
        call,
        message("message_1", second),
    ]);
    let whole = read(&answer(output), &context).unwrap();
    let streamed = stream(&[
        added(&message("message_0", "")),
        whole_part("output_text", "message_0", "text", first),
        done(&message("message_0", first)),
        added(&reasoning),
        done(&reasoning),
        added(&call),
        whole_part(
            "function_call_arguments",
            "function_0",
            "arguments",
            r#"{"amount": 125}"#,
        ),
        done(&call),
        whole_part("output_text", "message_1", "text", second),
        done(&message("message_1", second)),
    ]);
    let restored: ChatResponse =
        serde_json::from_value(serde_json::to_value(&whole).unwrap()).unwrap();

    for answer in [&whole, streamed.answer(), &restored] {
        let [message_0, message_1] = answer.messages.as_slice() else {
            panic!("{answer:?}")
        };
        assert_eq!(message_0.message_id.as_deref(), Some("message_0"));
        assert_eq!(
            types(&message_0.contents),
            ["text", "text_reasoning", "function_call"]
        );
        assert_eq!(message_0.text(), first);
        assert_eq!(message_1.message_id.as_deref(), Some("message_1"));
        assert_eq!(types(&message_1.contents), ["text"]);
        assert_eq!(message_1.text(), second);
    }
}
