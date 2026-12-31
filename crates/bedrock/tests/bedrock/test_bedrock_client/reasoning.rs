use agent_framework_core::types::{
    ChatResponse, Content, JsonMap, Message, ReasoningContent, get_property,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::service::{
    Service, assistant, client_of, conversation, hello, map, read, streamed, tool_result,
};

fn thought(text: &str, signature: Option<&str>) -> Content {
    Content::from(ReasoningContent {
        text: Some(text.into()),
        protected_data: signature.map(str::to_owned),
        ..ReasoningContent::default()
    })
}

fn paris() -> Content {
    let arguments = map(json!({"city": "Paris"}));
    Content::function_call("call-1", "get_weather", arguments)
}

fn signed(text: &str, signature: &str) -> Value {
    json!({"reasoningContent": {"reasoningText": {"text": text, "signature": signature}}})
}

fn delta(block: u64, delta: Value) -> Value {
    json!({"contentBlockDelta": {"delta": delta, "contentBlockIndex": block}})
}

fn thinks(block: u64, reasoning: Value) -> Value {
    delta(block, json!({"reasoningContent": reasoning}))
}

fn stop(block: u64) -> Value {
    json!({"contentBlockStop": {"contentBlockIndex": block}})
}

async fn answer(events: Vec<Value>) -> ChatResponse {
    let client = client_of(&Service::events(events), "anthropic.claude-sonnet-4");
    streamed(&client, hello()).await.unwrap().1
}

fn thoughts(response: &ChatResponse) -> Vec<(&str, Option<&str>)> {
    let contents = response.messages[0].contents.iter();
    let bodies = contents.filter_map(Content::as_reasoning);
    bodies
        .map(|body| {
            (
                body.text.as_deref().unwrap(),
                body.protected_data.as_deref(),
            )
        })
        .collect()
}

#[tokio::test]
async fn test_process_converse_response_parses_reasoning_content() {
    let response = read(json!({
        "output": {"message": {"role": "assistant", "content": [
            signed("Need the weather tool.", "sig-1"),
            {"toolUse": {"toolUseId": "call-1", "name": "get_weather", "input": {"city": "Paris"}}},
        ]}},
        "stopReason": "tool_use",
    }));
    let response = response.await.unwrap();
    let contents = &response.messages[0].contents;
    assert_eq!(contents.len(), 2);
    let expected = [("Need the weather tool.", Some("sig-1"))];
    assert_eq!(thoughts(&response), expected);
    assert!(contents[1].as_function_call().is_some());
}

#[tokio::test]
async fn test_stream_merges_reasoning_text_and_signature() {
    let response = answer(vec![
        thinks(0, json!({"text": "Let me "})),
        thinks(0, json!({"text": "think."})),
        thinks(0, json!({"signature": "sig-1"})),
        stop(0),
        delta(1, json!({"text": "Done."})),
        json!({"messageStop": {"stopReason": "end_turn"}}),
    ]);
    let response = response.await;
    assert_eq!(thoughts(&response), [("Let me think.", Some("sig-1"))]);
    assert_eq!(response.text(), "Done.");
}

#[test]
fn test_prepare_bedrock_messages_sends_reasoning_back_with_tool_use() {
    let messages = conversation(vec![
        Message::user("Weather in Paris?"),
        assistant(vec![
            thought("Need the weather tool.", Some("sig-1")),
            paris(),
        ]),
        tool_result("call-1", "88F"),
    ]);
    let content = &messages[1]["content"];
    assert_eq!(content[0], signed("Need the weather tool.", "sig-1"));
    assert!(content[1].get("toolUse").is_some());
}

#[test]
fn test_prepare_bedrock_messages_skips_reasoning_outside_assistant_messages() {
    let contents = vec![Content::text("hi"), thought("not from the model", None)];
    let message = Message::new(agent_framework_core::types::Role::USER, contents);
    let messages = conversation(vec![message]);
    assert_eq!(messages[0]["content"], json!([{"text": "hi"}]));
}

#[tokio::test]
async fn test_stream_keeps_consecutive_reasoning_blocks_separate() {
    let response = answer(vec![
        thinks(0, json!({"text": "First "})),
        thinks(0, json!({"text": "thought."})),
        thinks(0, json!({"signature": "sig-1"})),
        stop(0),
        thinks(1, json!({"text": "Second thought."})),
        thinks(1, json!({"signature": "sig-2"})),
        stop(1),
        json!({"contentBlockStart": {
            "start": {"toolUse": {"toolUseId": "call-1", "name": "get_weather"}},
            "contentBlockIndex": 2,
        }}),
        delta(2, json!({"toolUse": {"input": "{\"city\": \"Paris\"}"}})),
        json!({"messageStop": {"stopReason": "tool_use"}}),
    ]);
    let response = response.await;
    let expected = [
        ("First thought.", Some("sig-1")),
        ("Second thought.", Some("sig-2")),
    ];
    assert_eq!(thoughts(&response), expected);

    let messages = conversation(response.messages);
    let content = &messages[0]["content"];
    assert_eq!(content[0], signed("First thought.", "sig-1"));
    assert_eq!(content[1], signed("Second thought.", "sig-2"));
    assert!(content[2].get("toolUse").is_some());
}

#[tokio::test]
async fn test_redacted_reasoning_content_is_replayed_unchanged() {
    let redacted = STANDARD.encode(b"\x00\x01encrypted-reasoning\xff");
    let block = json!({"reasoningContent": {"redactedContent": redacted}});
    let response = read(json!({
        "output": {"message": {"role": "assistant", "content": [
            block,
            {"toolUse": {"toolUseId": "call-1", "name": "get_weather", "input": {"city": "Paris"}}},
        ]}},
        "stopReason": "tool_use",
    }));
    let response = response.await.unwrap();
    let first = &response.messages[0].contents[0];
    assert_eq!(first.as_reasoning().unwrap().text, None);
    let properties = &first.additional_properties;
    let mark = get_property(properties, "bedrock", "redacted_reasoning");
    assert_eq!(mark, Some(&Value::Bool(true)));
    assert_eq!(properties["bedrock.redacted_reasoning"], true);

    let messages = conversation(response.messages);
    assert_eq!(messages[0]["content"][0], block);
    assert!(messages[0]["content"][1].get("toolUse").is_some());
}

#[test]
fn test_redacted_reasoning_replay_accepts_canonical_and_legacy_metadata() {
    let redacted = STANDARD.encode(b"encrypted-reasoning");
    let marks: [JsonMap; 2] = [
        map(json!({"bedrock": {"redacted_reasoning": true}})),
        map(json!({"bedrock.redacted_reasoning": true})),
    ];
    for mark in marks {
        let mut content = Content::from(ReasoningContent {
            protected_data: Some(redacted.clone()),
            ..ReasoningContent::default()
        });
        content.additional_properties = mark;
        let messages = conversation(vec![assistant(vec![content])]);
        let block = json!({"reasoningContent": {"redactedContent": redacted}});
        assert_eq!(messages[0]["content"], json!([block]));
    }
}

#[tokio::test]
async fn test_stream_redacted_reasoning_content_is_replayed_unchanged() {
    let response = answer(vec![
        thinks(
            0,
            json!({"redactedContent": STANDARD.encode(b"\x00\x01part")}),
        ),
        thinks(0, json!({"redactedContent": STANDARD.encode(b"-two\xff")})),
        stop(0),
        thinks(1, json!({"text": "Visible."})),
        thinks(1, json!({"signature": "sig-1"})),
        stop(1),
        delta(2, json!({"text": "Done."})),
        json!({"messageStop": {"stopReason": "end_turn"}}),
    ]);
    let messages = conversation(response.await.messages);
    let all = STANDARD.encode(b"\x00\x01part-two\xff");
    let expected = json!([
        {"reasoningContent": {"redactedContent": all}},
        signed("Visible.", "sig-1"),
        {"text": "Done."},
    ]);
    assert_eq!(messages[0]["content"], expected);
}
