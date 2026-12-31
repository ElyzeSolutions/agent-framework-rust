//! What an answer has beside its messages.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContinuationToken, FinishReason, FunctionCall,
    JsonMap, Message, OperationState, UsageDetails,
};
use agent_framework_workflows::DataValue;
use serde_json::json;

use super::super::{agent, live, says, update_texts, usage, whole, yielding};

fn token(value: &str) -> ContinuationToken {
    ContinuationToken(properties("token", value))
}

fn properties(name: &str, value: &str) -> JsonMap {
    JsonMap::from_iter([(name.to_owned(), json!(value))])
}

fn payload() -> AgentResponseUpdate {
    AgentResponseUpdate {
        agent_id: Some("source-agent".into()),
        response_id: Some("source-response".into()),
        message_id: Some("source-message".into()),
        ..AgentResponseUpdate::text_part("payload")
    }
}

#[tokio::test]
async fn test_workflow_as_agent_stream_preserves_response_update_metadata() {
    let sent = AgentResponseUpdate {
        finish_reason: Some(FinishReason::STOP),
        continuation_token: Some(token("resume-token")),
        operation_state: Some(OperationState::InProgress),
        additional_properties: Some(properties("provider_marker", "preserve-me")),
        ..payload()
    };
    let (updates, _) = live(&agent(&yielding(vec![sent.clone()])), "hello").await;
    let expected = AgentResponseUpdate {
        author_name: Some("yields".into()),
        ..sent
    };
    assert_eq!(updates, [expected]);
}

#[tokio::test]
async fn test_workflow_as_agent_stream_preserves_response_metadata() {
    let sent = AgentResponse {
        agent_id: Some("source-agent".into()),
        response_id: Some("source-response".into()),
        finish_reason: Some(FinishReason::LENGTH),
        continuation_token: Some(token("response-resume-token")),
        operation_state: Some(OperationState::InProgress),
        additional_properties: properties("provider_marker", "preserve-response"),
        ..AgentResponse::new(vec![says("first"), says("second")])
    };
    let agent = agent(&yielding(vec![sent.clone()]));
    let (updates, joined) = live(&agent, "hello").await;
    assert_eq!(update_texts(&updates), ["first", "second"]);
    let [first, last] = &*updates else {
        panic!("two updates");
    };
    assert_eq!(first.agent_id, None);
    assert_eq!(first.finish_reason, None);
    assert_eq!(first.continuation_token, None);
    assert_eq!(first.additional_properties, None);
    assert_eq!(last.agent_id, sent.agent_id);
    assert_eq!(last.finish_reason, sent.finish_reason);
    assert_eq!(last.continuation_token, sent.continuation_token);
    assert_eq!(last.operation_state, sent.operation_state);
    let own = Some(sent.additional_properties.clone());
    assert_eq!(last.additional_properties, own);
    // The answer without a stream has the same facts here. In Python it loses them.
    for answer in [joined, whole(&agent, "hello").await] {
        assert_eq!(answer.agent_id, sent.agent_id);
        assert_eq!(answer.finish_reason, sent.finish_reason);
        assert_eq!(answer.continuation_token, sent.continuation_token);
        assert_eq!(answer.additional_properties, sent.additional_properties);
    }
}

fn counted(messages: Vec<Message>, usage: UsageDetails) -> AgentResponse {
    AgentResponse {
        usage_details: Some(usage),
        ..AgentResponse::new(messages)
    }
}

fn usage_of(update: &AgentResponseUpdate) -> Vec<&UsageDetails> {
    let contents = update.contents.iter();
    contents.filter_map(Content::as_usage).collect()
}

#[tokio::test]
async fn test_workflow_as_agent_stream_preserves_agent_response_usage() {
    let used = usage(10, 5, 15);
    let sent = counted(vec![says("first"), says("second")], used.clone());
    let agent = agent(&yielding(vec![sent]));
    let answer = whole(&agent, "hello").await;
    let (updates, joined) = live(&agent, "hello").await;
    assert_eq!(update_texts(&updates), ["first", "second"]);
    assert_eq!(usage_of(&updates[0]).len(), 0);
    assert_eq!(usage_of(&updates[1]), [&used]);
    assert_eq!(answer.usage_details, Some(used.clone()));
    assert_eq!(joined.usage_details, Some(used));
    assert_eq!(joined.text(), answer.text());
}

#[tokio::test]
async fn test_workflow_as_agent_stream_sums_usage_of_multiple_agent_responses() {
    let answers = vec![
        counted(vec![says("one")], usage(3, 2, 5)),
        counted(vec![says("two")], usage(7, 1, 8)),
    ];
    let agent = agent(&yielding(answers));
    let expected = Some(usage(10, 3, 13));
    assert_eq!(whole(&agent, "hello").await.usage_details, expected);
    assert_eq!(live(&agent, "hello").await.1.usage_details, expected);
}

#[tokio::test]
async fn test_workflow_as_agent_stream_keeps_usage_without_caller_facing_messages() {
    let call = Content::from(FunctionCall::new("c1", "t", "{}"));
    let only_call = vec![Message::new(
        agent_framework_core::types::Role::ASSISTANT,
        vec![call],
    )];
    for messages in [only_call, Vec::new()] {
        let used = usage(10, 5, 15);
        let agent = agent(&yielding(vec![counted(messages, used.clone())]));
        let answer = whole(&agent, "hello").await;
        let (updates, joined) = live(&agent, "hello").await;
        assert_eq!(answer.usage_details, Some(used.clone()));
        assert_eq!(joined.usage_details, Some(used));
        assert_eq!(joined.text(), answer.text());
        assert_eq!(joined.messages.len(), answer.messages.len());
        assert!(updates.iter().all(|update| update.raw.is_empty()));
        assert!(joined.raw.is_empty());
    }
}

#[tokio::test]
async fn test_workflow_as_agent_stream_usage_only_update_does_not_split_a_message() {
    let part = |text: &str| AgentResponseUpdate {
        role: None,
        message_id: Some("m1".into()),
        author_name: Some("writer".into()),
        ..AgentResponseUpdate::text_part(text)
    };
    let used = usage(2, 1, 3);
    let outputs = vec![
        DataValue::new(part("x")),
        DataValue::new(counted(Vec::new(), used.clone())),
        DataValue::new(part("y")),
    ];
    let (_, joined) = live(&agent(&yielding(outputs)), "hello").await;
    assert_eq!(super::super::texts(&joined.messages), ["xy"]);
    assert_eq!(joined.usage_details, Some(used));
}

#[tokio::test]
async fn test_workflow_as_agent_stream_usage_only_update_keeps_continuation_token() {
    let used = usage(4, 0, 4);
    let sent = AgentResponse {
        continuation_token: Some(token("still-running")),
        ..counted(Vec::new(), used.clone())
    };
    let (updates, joined) = live(&agent(&yielding(vec![sent])), "hello").await;
    let [update] = &*updates else {
        panic!("one update");
    };
    assert_eq!(update.contents.len(), 1);
    assert_eq!(usage_of(update), [&used]);
    assert_eq!(update.continuation_token, Some(token("still-running")));
    assert_eq!(joined.usage_details, Some(used));
}

#[tokio::test]
async fn test_workflow_as_agent_stream_preserves_custom_finish_reason() {
    let sent = AgentResponseUpdate {
        finish_reason: Some(FinishReason::from("custom_reason")),
        ..payload()
    };
    let (updates, _) = live(&agent(&yielding(vec![sent.clone()])), "hello").await;
    assert_eq!(update_texts(&updates), ["payload"]);
    assert_eq!(updates[0].agent_id, sent.agent_id);
    assert_eq!(updates[0].finish_reason, sent.finish_reason);
}

#[tokio::test]
async fn test_workflow_as_agent_stream_preserves_empty_additional_properties() {
    let sent = AgentResponseUpdate {
        additional_properties: Some(JsonMap::new()),
        ..payload()
    };
    let (updates, _) = live(&agent(&yielding(vec![sent])), "hello").await;
    assert_eq!(updates[0].additional_properties, Some(JsonMap::new()));
}
