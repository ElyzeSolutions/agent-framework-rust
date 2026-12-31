//! The answer as JSON of a type.

use agent_framework_core::types::{Content, FinishReason};
use agent_framework_core::{ChatOptions, MiddlewareSet, ResponseFormat};
use agent_framework_harness::ToolApproval;
use agent_framework_testkit::{tool, update};
use serde::Deserialize;
use serde_json::json;

use crate::talk::{Talk, call};

const TEXT: &str = r#"{"answer": "42"}"#;

#[derive(Debug, Deserialize)]
struct Answer {
    answer: String,
}

/// Options that ask for an [`Answer`].
fn format() -> ChatOptions {
    let schema = json!({
        "type": "object", "properties": {"answer": {"type": "string"}}, "required": ["answer"],
    });
    ChatOptions {
        response_format: Some(ResponseFormat::schema("Answer", schema)),
        ..ChatOptions::default()
    }
}

/// An agent with the tool `echo`.
fn echo(
    approval: ToolApproval,
    options: Option<&ChatOptions>,
) -> (Talk, agent_framework_core::Tool) {
    let echo = tool("echo", &["text"], |arguments| {
        arguments["text"].as_str().unwrap().to_owned()
    });
    let echo = echo.needs_approval();
    let talk = Talk::build(|agent| {
        let agent = agent.tools(echo.clone());
        let agent = agent.middleware(MiddlewareSet::new().with_agent(approval));
        match options {
            Some(options) => agent.options(options),
            None => agent,
        }
    });
    (talk, echo)
}

fn answer(played: &agent_framework_testkit::AgentPlayed) -> String {
    let value: Option<Answer> = played.response().parse().unwrap();
    value.unwrap().answer
}

/// The last update of the model, with this text.
fn last(text: &str) -> agent_framework_core::types::ChatResponseUpdate {
    let mut update = update(vec![Content::text(text)]);
    update.finish_reason = Some(FinishReason::STOP);
    update
}

#[tokio::test]
async fn test_streaming_tool_approval_preserves_structured_value() {
    let format = format();
    for is_of_run in [true, false] {
        let (talk, _) = echo(ToolApproval::new(), (!is_of_run).then_some(&format));
        let talk = talk.streamed(true);
        talk.then(vec![last(TEXT)]);
        let options = if is_of_run {
            format.clone()
        } else {
            ChatOptions::default()
        };
        let played = talk
            .run_with("return an Answer", |request| request.options = options)
            .await;
        assert_eq!(played.response().text(), TEXT);
        assert_eq!(answer(&played), "42");
    }
}

#[tokio::test]
async fn test_streaming_auto_approved_tool_preserves_structured_value() {
    let (talk, echo) = echo(ToolApproval::new().approve_if(|_| true), None);
    let talk = talk.streamed(true);
    let call = call("call_echo", "echo", json!({"text": "hi"}));
    talk.then(vec![update(vec![call])]).then(vec![last(TEXT)]);
    let played = talk
        .run_with("Call echo and return an Answer.", |request| {
            request.options = format();
        })
        .await;
    assert_eq!(echo.call_count(), 1);
    assert_eq!(answer(&played), "42");
}

#[tokio::test]
async fn test_streaming_auto_approved_tool_preserves_value_when_preamble_text_coalesces() {
    let (talk, echo) = echo(ToolApproval::new().approve_if(|_| true), None);
    let talk = talk.streamed(true);
    let call = call("call_echo", "echo", json!({"text": "hi"}));
    let preamble = update(vec![Content::text("Calling echo…")]);
    talk.then(vec![preamble, update(vec![call])])
        .then(vec![last(TEXT)]);
    let played = talk
        .run_with("Call echo and return an Answer.", |request| {
            request.options = format();
        })
        .await;
    let mut updates = played.updates.iter();
    assert!(updates.any(|update| update.text().contains("Calling echo")));
    assert_eq!(echo.call_count(), 1);
    assert_eq!(answer(&played), "42");
}

#[tokio::test]
async fn test_non_streaming_tool_approval_preserves_structured_value() {
    let (talk, _) = echo(ToolApproval::new(), None);
    talk.says(TEXT);
    let played = talk
        .run_with("return an Answer", |request| request.options = format())
        .await;
    assert_eq!(answer(&played), "42");
}

#[tokio::test]
async fn test_streaming_tool_approval_defers_structured_parse_error_to_value_access() {
    let talk = Talk::new(None::<agent_framework_core::Tool>, ToolApproval::new()).streamed(true);
    talk.then(vec![last("not json")]);
    let played = talk
        .run_with("return an Answer", |request| request.options = format())
        .await;
    assert_eq!(played.response().text(), "not json");
    played.response().parse::<Answer>().unwrap_err();
}
