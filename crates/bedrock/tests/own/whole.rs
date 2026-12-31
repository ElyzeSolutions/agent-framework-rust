//! Answers and what is in them.

use agent_framework_core::types::{ChatResponse, ErrorKind, FinishReason, Role};
use serde_json::{Value, json};

use crate::service::{Service, client_of, hello, read, read_blocks, streamed};

fn source() -> Value {
    json!({
        "title": "Report",
        "location": {"web": {"url": "https://example.com/a", "domain": "example.com"}},
        "sourceContent": [{"text": "It is "}, {"text": "sunny."}],
    })
}

fn check(response: &ChatResponse) {
    assert_eq!(response.text(), "Sunny today.");
    let contents = response.messages[0].contents.iter();
    let mut annotations = contents.flat_map(|it| it.annotations.iter().flatten());
    let found = serde_json::to_value(annotations.next().unwrap()).unwrap();
    assert_eq!(found["type"], "citation");
    assert_eq!(found["title"], "Report");
    assert_eq!(found["url"], "https://example.com/a");
    assert_eq!(found["snippet"], "It is sunny.");
    assert!(annotations.next().is_none());
}

#[tokio::test]
async fn sources_stay_with_their_text() {
    let cited = json!({"citationsContent": {
        "content": [{"text": "Sunny "}, {"text": "today."}],
        "citations": [source()],
    }});
    let message = json!({"role": "assistant", "content": [cited]});
    let answer = read(json!({"output": {"message": message}, "stopReason": "end_turn"}));
    check(&answer.await.unwrap());

    let delta =
        |delta: Value| json!({"contentBlockDelta": {"delta": delta, "contentBlockIndex": 0}});
    let service = Service::events(vec![
        delta(json!({"text": "Sunny "})),
        delta(json!({"citation": source()})),
        delta(json!({"text": "today."})),
        json!({"messageStop": {"stopReason": "end_turn"}}),
    ]);
    let (_, response) = streamed(&client_of(&service, "test-model"), hello())
        .await
        .unwrap();
    check(&response);
}

#[tokio::test]
async fn each_reason_for_the_end_is_known() {
    for (reason, expected) in [
        ("end_turn", FinishReason::STOP),
        ("stop_sequence", FinishReason::STOP),
        ("max_tokens", FinishReason::LENGTH),
        ("model_context_window_exceeded", FinishReason::LENGTH),
        ("content_filtered", FinishReason::CONTENT_FILTER),
        ("tool_use", FinishReason::TOOL_CALLS),
        (
            "Something_New",
            FinishReason::from("Something_New".to_owned()),
        ),
    ] {
        let answer = read(json!({"output": {}, "stopReason": reason})).await;
        assert_eq!(answer.unwrap().finish_reason, Some(expected));
    }
}

#[tokio::test]
async fn an_answer_without_content_is_an_empty_message() {
    let response = read(json!({"output": {}})).await.unwrap();
    assert_eq!(response.messages.len(), 1);
    assert_eq!(response.messages[0].role, Role::ASSISTANT);
    assert_eq!(response.messages[0].contents.len(), 0);
}

#[tokio::test]
async fn a_body_that_is_no_answer_is_an_error() {
    for body in [
        json!({}),
        json!({"error": "gone"}),
        json!({"output": null}),
        json!(5),
    ] {
        let error = read(body).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
    }
}

/// The arguments of a call can be anything that a model writes.
#[tokio::test]
async fn odd_blocks_do_not_break_the_answer() {
    let call = |input: Value| json!({"toolUse": {"toolUseId": "c", "name": "a", "input": input}});
    let blocks = json!([
        call(json!({"a": 1})),
        call(json!("{cut")),
        call(json!([1])),
        call(Value::Null),
        {"text": ""},
        {"text": null},
        5,
        null,
        {"reasoningContent": {}},
        {"new": {}},
    ]);
    let contents = read_blocks(blocks).await.unwrap();
    assert_eq!(contents.len(), 4);
}
