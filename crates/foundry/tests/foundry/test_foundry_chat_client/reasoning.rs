use agent_framework_core::ChatOptions;
use agent_framework_core::types::{Content, ErrorKind, FunctionCall, Message, ReasoningContent};
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{added, body, done, with};
use crate::foundry::{client_of, input_of, read, send};
use crate::requests::{Service, assistant, hello, map, whole};

const OLD_KEY: &str = "__foundry_reasoning_replay_item__";

fn item(id: &str, response_id: &str) -> Value {
    json!({
        "type": "reasoning",
        "id": id,
        "response_id": response_id,
        "summary": [],
        "content": [],
    })
}

fn thought(id: &str, properties: Value) -> Content {
    let mut content = Content::from(ReasoningContent {
        id: Some(id.into()),
        text: Some(String::new()),
        ..ReasoningContent::default()
    });
    content.additional_properties = map(properties);
    content
}

/// What goes to the service for a thought, its call and the result.
fn replayed(thought: Content) -> agent_framework_core::types::Result<Vec<Value>> {
    let call = FunctionCall::new("call_1", "lookup_probe", r#"{"step":1}"#).into();
    let result = Content::function_result("call_1", "probe-result-step-1");
    input_of(vec![
        assistant(vec![thought, call]),
        Message::tool(vec![result]),
    ])
}

fn is_refused(id: &str, properties: Value) {
    let error = replayed(thought(id, properties)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    let text = "required reasoning replay data is missing or invalid";
    let parts = error.message().split_once(id);
    assert!(parts.unwrap().1.contains(text), "{error}");
}

#[test]
fn test_stateless_replay_uses_foundry_reasoning_item_without_encrypted_content() {
    let call = json!({
        "type": "function_call",
        "id": "fc_foundry",
        "call_id": "call_foundry",
        "name": "lookup_probe",
        "arguments": r#"{"step":1}"#,
        "status": "completed",
    });
    let thought = item("rs_foundry", "resp_background");
    let answer = with(json!({"id": "resp_background", "output": [thought, call]}));
    let service = Service::with(StatusCode::OK, &answer);
    let options = ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    };
    let answer = send(&client_of(&service), whole(hello(options))).unwrap();
    let mut messages = vec![Message::user("Run the probe.")];
    messages.extend(answer.messages);
    let result = Content::function_result("call_foundry", "probe-result-step-1");
    messages.push(Message::tool(vec![result]));
    let expected = json!([
        {
            "type": "message",
            "role": "user",
            "content": [{"type": "input_text", "text": "Run the probe."}],
        },
        item("rs_foundry", "resp_background"),
        {
            "call_id": "call_foundry",
            "id": "fc_foundry",
            "type": "function_call",
            "name": "lookup_probe",
            "arguments": r#"{"step":1}"#,
            "status": "completed",
        },
        {
            "call_id": "call_foundry",
            "type": "function_call_output",
            "output": "probe-result-step-1",
        },
    ]);
    assert_eq!(Value::Array(input_of(messages).unwrap()), expected);
}

#[test]
fn test_streaming_stateless_replay_prefers_completed_foundry_reasoning_item() {
    let events = [
        added(&item("rs_foundry", "resp_incomplete")),
        done(&item("rs_foundry", "resp_complete")),
        json!({"type": "response.completed", "response": {"id": "r", "status": "completed"}}),
    ];
    let service = Service::with(StatusCode::OK, &json!(body(&events)));
    let read = read(&client_of(&service), hello(ChatOptions::default()));
    let contents = read.contents();
    let [thought] = contents.as_slice() else {
        panic!("{contents:?}")
    };
    let input = replayed(thought.clone()).unwrap();
    assert_eq!(input[0], item("rs_foundry", "resp_complete"));
}

#[test]
fn test_stateless_replay_accepts_canonical_foundry_reasoning_metadata() {
    let item = item("rs_canonical", "resp_canonical");
    let properties = json!({"foundry": {"reasoning_item": item}});
    let input = replayed(thought("rs_canonical", properties)).unwrap();
    assert_eq!(input[0], item);
}

#[test]
fn test_stateless_replay_rejects_incomplete_foundry_reasoning_item() {
    is_refused("rs_incomplete", json!({}));
}

#[test]
fn test_stateless_replay_rejects_malformed_stored_foundry_reasoning_item() {
    is_refused("rs_malformed", json!({ OLD_KEY: {"id": "rs_malformed"} }));
}

#[test]
fn test_multi_message_response_attaches_reasoning_replay_to_owning_message() {
    let message = |id: &str, text: &str| {
        json!({
            "type": "message",
            "id": id,
            "role": "assistant",
            "status": "completed",
            "content": [{"type": "output_text", "text": text, "annotations": []}],
        })
    };
    let output = json!([
        message("message_0", "A"),
        message("message_1", "B"),
        item("rs_trailing", "response_123"),
    ]);
    let answer = with(json!({"id": "response_123", "output": output}));
    let service = Service::with(StatusCode::OK, &answer);
    let answer = send(&client_of(&service), whole(hello(ChatOptions::default()))).unwrap();
    let texts: Vec<_> = answer.messages.iter().map(Message::text).collect();
    assert_eq!(texts, ["A", "B"]);
    let thoughts: Vec<_> = answer
        .messages
        .iter()
        .flat_map(|message| message.contents.iter().map(move |it| (message, it)))
        .filter(|(_, content)| content.type_name() == "text_reasoning")
        .collect();
    let [(owner, thought)] = thoughts.as_slice() else {
        panic!("{thoughts:?}")
    };
    assert_eq!(owner.message_id.as_deref(), Some("message_1"));
    assert_eq!(
        thought.as_reasoning().unwrap().id.as_deref(),
        Some("rs_trailing")
    );
    let expected = item("rs_trailing", "response_123");
    assert_eq!(thought.additional_properties[OLD_KEY], expected);
    assert_eq!(
        thought.additional_properties["foundry"]["reasoning_item"],
        expected
    );
}
