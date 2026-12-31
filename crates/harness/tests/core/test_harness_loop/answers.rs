//! The answer of the whole run.

use agent_framework_core::ResponseFormat;
use agent_framework_core::types::{ChatResponse, JsonMap, Role};
use agent_framework_harness::looping::{AgentLoop, GO_ON};
use agent_framework_testkit::say;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{alone, always, looping};

#[tokio::test]
async fn test_non_streaming_returns_aggregated_transcript_by_default() {
    let agent_loop = AgentLoop::new(always).max_rounds(2).hide_progress();
    let talk = looping(agent_loop, &["first answer", "second answer"]);
    let played = alone(&talk, "start").await;
    let messages = &played.response().messages;
    let found: Vec<_> = messages
        .iter()
        .map(|message| (message.role.clone(), message.text()))
        .collect();
    let expected = [
        (Role::ASSISTANT, "first answer".to_owned()),
        (Role::USER, GO_ON.to_owned()),
        (Role::ASSISTANT, "second answer".to_owned()),
    ];
    assert_eq!(found, expected);
}

#[tokio::test]
async fn test_non_streaming_return_final_only_returns_last_response() {
    let agent_loop = AgentLoop::new(always).max_rounds(2).only_last_answer();
    let talk = looping(agent_loop, &["first answer", "second answer"]);
    let played = alone(&talk, "start").await;
    assert_eq!(played.response().text(), "second answer");
}

fn with_properties(text: &str, properties: Value) -> ChatResponse {
    let mut answer = say(text);
    answer.additional_properties = serde_json::from_value::<JsonMap>(properties).unwrap();
    answer
}

/// The answers of the model cannot change, because the loop owns its copies.
#[tokio::test]
async fn test_non_streaming_loop_preserves_namespaced_metadata() {
    for is_only_last in [false, true] {
        let mut agent_loop = AgentLoop::new(always).max_rounds(2);
        if is_only_last {
            agent_loop = agent_loop.only_last_answer();
        }
        let talk = looping(agent_loop, &[]);
        let first = json!({"custom": {"first": 1, "shared": {"old": true}}, "status": "first"});
        let last = json!({"custom": {"last": 2, "shared": {"new": true}}, "status": "last"});
        talk.then(with_properties("First", first))
            .then(with_properties("Last", last));
        let played = alone(&talk, "Test").await;
        let properties = &played.response().additional_properties;
        let mut expected = json!({"last": 2, "shared": {"new": true}});
        if !is_only_last {
            expected["first"] = json!(1);
        }
        assert_eq!(properties["custom"], expected);
        assert_eq!(properties["status"], "last");
    }
}

#[derive(Debug, PartialEq, Deserialize)]
struct Named {
    name: String,
}

/// The joined text of two rounds is no JSON. The value is the one of the last round.
#[tokio::test]
async fn test_response_format_parsed_across_loop() {
    let schema = json!({"type": "object", "properties": {"name": {"type": "string"}}});
    let format = ResponseFormat::schema("Named", schema);
    for case in 0..8 {
        let [is_streamed, is_only_last, is_fresh] = [1, 2, 4].map(|bit| case & bit != 0);
        let mut agent_loop = AgentLoop::new(always).max_rounds(2);
        if is_only_last {
            agent_loop = agent_loop.only_last_answer();
        }
        if is_fresh {
            agent_loop = agent_loop.fresh_context();
        }
        let answers = [r#"{"name": "first"}"#, r#"{"name": "final"}"#];
        let talk = looping(agent_loop, &answers).streamed(is_streamed);
        let played = talk
            .run_with("question", |request| {
                request.session = None;
                request.options.response_format = Some(format.clone());
            })
            .await;
        for request in talk.client.requests() {
            assert_eq!(request.options.response_format, Some(format.clone()));
        }
        assert_eq!(talk.client.calls(), 2);
        let value: Option<Named> = played.response().parse().unwrap();
        let name = "final".to_owned();
        assert_eq!(value, Some(Named { name }), "case {case}");
    }
}
