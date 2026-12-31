use agent_framework_core::types::{ErrorKind, FinishReason, UsageDetails};
use agent_framework_core::{ChatOptions, ChatRequest, ResponseFormat};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::service::{Answer, Server, answer, ask, client_of, send, test_answer};

fn text(more: Value) -> Server {
    Server::whole(answer(json!({"content": "test"}), more))
}

fn format(format: ResponseFormat) -> ChatOptions {
    ChatOptions {
        response_format: Some(format),
        ..ChatOptions::default()
    }
}

#[test]
fn test_empty_messages() {
    let server = Server::default();
    let request = ChatRequest::new(vec![], ChatOptions::default());
    let error = send(&client_of(&server), request).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert_eq!(server.requests().len(), 0);
}

#[test]
fn test_cmc() {
    let answer = ask(&Server::whole(test_answer()), ChatOptions::default()).unwrap();
    assert_eq!(answer.text(), "test");
    assert_eq!(answer.model.as_deref(), Some("test"));
    assert_eq!(answer.created_at.as_deref(), Some("2024-01-01T00:00:00Z"));
}

#[test]
fn test_cmc_maps_done_reason_to_finish_reason() {
    let server = text(json!({"eval_count": 2, "prompt_eval_count": 3, "done_reason": "length"}));
    let answer = ask(&server, ChatOptions::default()).unwrap();
    assert_eq!(answer.finish_reason, Some(FinishReason::LENGTH));
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 3);
    let usage = usage
        .with(UsageDetails::OUTPUT, 2)
        .with(UsageDetails::TOTAL, 5);
    assert_eq!(answer.usage_details, Some(usage));
}

#[test]
fn test_cmc_preserves_unknown_done_reason() {
    let answer = ask(
        &text(json!({"done_reason": "load"})),
        ChatOptions::default(),
    )
    .unwrap();
    assert_eq!(answer.finish_reason, Some("load".into()));
}

#[test]
fn test_cmc_omits_usage_when_token_counts_are_missing() {
    let answer = ask(
        &text(json!({"done_reason": "stop"})),
        ChatOptions::default(),
    )
    .unwrap();
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
    assert_eq!(answer.usage_details, None);
}

/// An answer in the form that a program asks for.
#[derive(Debug, Deserialize, schemars::JsonSchema, PartialEq)]
struct Answered {
    answer: String,
}

fn json_answer() -> Server {
    Server::whole(answer(
        json!({"content": r#"{"answer": "test"}"#}),
        json!({}),
    ))
}

#[test]
fn test_cmc_response_format_dict() {
    let schema = json!({"type": "object", "properties": {"answer": {"type": "string"}}});
    let server = json_answer();
    let map = schema.as_object().unwrap().clone();
    let answer = ask(&server, format(ResponseFormat::Other(map))).unwrap();
    assert_eq!(answer.parse().unwrap(), Some(json!({"answer": "test"})));
    assert_eq!(server.bodies()[0]["format"], schema);
}

#[test]
fn test_cmc_response_format_pydantic_model() {
    let server = json_answer();
    let wanted = ResponseFormat::of::<Answered>();
    let ResponseFormat::JsonSchema(schema) = &wanted else {
        panic!("a type has a schema");
    };
    let schema = Value::clone(&schema.schema);
    let answer = ask(&server, format(wanted)).unwrap();
    assert_eq!(server.bodies()[0]["format"], schema);
    assert_eq!(schema["properties"]["answer"]["type"], "string");
    let expected = Answered {
        answer: "test".into(),
    };
    assert_eq!(answer.parse().unwrap(), Some(expected));
}

#[test]
fn test_cmc_reasoning() {
    let server = Server::whole(answer(json!({"thinking": "test"}), json!({})));
    let answer = ask(&server, ChatOptions::default()).unwrap();
    let reasoning = answer.messages[0].contents[0].as_reasoning().unwrap();
    assert_eq!(reasoning.text.as_deref(), Some("test"));
}

#[test]
fn test_cmc_chat_failure() {
    let server = Server::new([Answer::Lost("Connection error")]);
    let error = ask(&server, ChatOptions::default()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(error.message().contains("Ollama chat request failed"));
    assert!(error.message().contains("Connection error"));
}
