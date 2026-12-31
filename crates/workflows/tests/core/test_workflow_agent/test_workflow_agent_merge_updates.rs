//! Python: `TestWorkflowAgentMergeUpdates`.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, FunctionCall, FunctionResult, JsonMap, Role,
};
use agent_framework_workflows::WorkflowAgent;
use serde_json::{Value, json};

use super::{texts, usage};

/// A part of the message `msg-<number>` at this time.
fn part(
    role: Role,
    response_id: &str,
    number: usize,
    time: &str,
    contents: Vec<Content>,
) -> AgentResponseUpdate {
    AgentResponseUpdate {
        role: Some(role),
        response_id: (!response_id.is_empty()).then(|| response_id.to_owned()),
        message_id: Some(format!("msg-{number}")),
        created_at: Some(format!("2024-01-01T{time}Z")),
        ..AgentResponseUpdate::new(contents)
    }
}

fn said(
    role: Role,
    response_id: &str,
    number: usize,
    time: &str,
    text: &str,
) -> AgentResponseUpdate {
    part(role, response_id, number, time, vec![Content::text(text)])
}

fn called(number: usize, time: &str, call_id: &str) -> AgentResponseUpdate {
    let call = FunctionCall::new(call_id, "get_weather", "{}").into();
    part(Role::ASSISTANT, "resp-1", number, time, vec![call])
}

fn answered(number: usize, time: &str, call_id: &str) -> AgentResponseUpdate {
    let result = FunctionResult::new(call_id, vec![Content::text("Sunny, 72F")]).into();
    part(Role::TOOL, "", number, time, vec![result])
}

/// The type of each content, with the id of its call.
fn sequence(answer: &AgentResponse) -> Vec<String> {
    let contents = answer.messages.iter().flat_map(|one| &one.contents);
    contents
        .map(|content| {
            let call = content.as_function_call().map(|call| &call.call_id);
            let result = content.as_function_result().map(|result| &result.call_id);
            let id = call.or(result).cloned().unwrap_or_default();
            format!("{} {id}", content.kind.type_name())
        })
        .collect()
}

#[test]
fn test_merge_updates_ordering_by_response_and_message_id() {
    let updates = vec![
        said(Role::ASSISTANT, "resp-b", 2, "12:02:00", "RespB-Msg2"),
        said(Role::ASSISTANT, "resp-a", 1, "12:00:00", "RespA-Msg1"),
        said(Role::ASSISTANT, "resp-b", 1, "12:01:00", "RespB-Msg1"),
        said(Role::ASSISTANT, "resp-a", 2, "12:00:30", "RespA-Msg2"),
        said(Role::ASSISTANT, "", 9, "11:59:00", "Global-Dangling"),
    ];
    let answer = WorkflowAgent::merge_updates(updates, "final-response-id").unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("final-response-id"));
    let expected = [
        "RespB-Msg1",
        "RespB-Msg2",
        "RespA-Msg1",
        "RespA-Msg2",
        "Global-Dangling",
    ];
    assert_eq!(texts(&answer.messages), expected);
}

fn properties(json: Value) -> JsonMap {
    serde_json::from_value(json).unwrap()
}

#[test]
fn test_merge_updates_metadata_aggregation() {
    let counted = |id: &str, number, time: &str, text: &str, used, json| {
        let contents = vec![Content::text(text), Content::usage(used)];
        AgentResponseUpdate {
            additional_properties: Some(properties(json)),
            ..part(Role::ASSISTANT, id, number, time, contents)
        }
    };
    let first = json!({"source": "executor1", "priority": "high"});
    let second = json!({"source": "executor2", "category": "analysis"});
    let third = json!({"details": "merged", "priority": "low"});
    let updates = vec![
        counted("resp-1", 1, "12:00:00", "First", usage(10, 5, 15), first),
        counted("resp-2", 2, "12:01:00", "Second", usage(20, 8, 28), second),
        counted("resp-1", 3, "11:59:00", "Third", usage(5, 3, 8), third),
    ];
    let answer = WorkflowAgent::merge_updates(updates, "aggregated-response").unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("aggregated-response"));
    assert_eq!(answer.created_at.as_deref(), Some("2024-01-01T12:01:00Z"));
    assert_eq!(answer.messages.len(), 3);
    assert_eq!(answer.usage_details, Some(usage(35, 16, 51)));
    let expected = json!({
        "source": "executor2",
        "priority": "high",
        "category": "analysis",
        "details": "merged",
    });
    assert_eq!(answer.additional_properties, properties(expected));
}

#[test]
fn test_merge_updates_function_result_ordering_github_2977() {
    let updates = vec![
        said(Role::USER, "resp-1", 1, "12:00:00", "What is the weather?"),
        called(2, "12:00:01", "call_1"),
        answered(3, "12:00:02", "call_1"),
        said(Role::ASSISTANT, "resp-1", 4, "12:00:03", "It is sunny."),
    ];
    let answer = WorkflowAgent::merge_updates(updates, "final-response").unwrap();
    let roles: Vec<_> = answer.messages.iter().map(|one| one.role.clone()).collect();
    let expected = [Role::USER, Role::ASSISTANT, Role::TOOL, Role::ASSISTANT];
    assert_eq!(roles, expected);
    let expected = [
        "text ",
        "function_call call_1",
        "function_result call_1",
        "text ",
    ];
    assert_eq!(sequence(&answer), expected);
}

#[test]
fn test_merge_updates_multiple_function_results_ordering_github_2977() {
    let updates = vec![
        said(Role::USER, "resp-1", 1, "12:00:00", "Weather and time?"),
        called(2, "12:00:01", "call_weather"),
        called(3, "12:00:02", "call_time"),
        answered(4, "12:00:03", "call_time"),
        answered(5, "12:00:04", "call_weather"),
        said(Role::ASSISTANT, "resp-1", 6, "12:00:05", "Sunny, 3 PM."),
    ];
    let answer = WorkflowAgent::merge_updates(updates, "final-response").unwrap();
    let expected = [
        "text ",
        "function_call call_weather",
        "function_call call_time",
        "function_result call_time",
        "function_result call_weather",
        "text ",
    ];
    assert_eq!(sequence(&answer), expected);
}

#[test]
fn test_merge_updates_function_result_no_matching_call() {
    let updates = vec![
        said(Role::USER, "resp-1", 1, "12:00:00", "Hello"),
        answered(2, "12:00:01", "orphan_call_id"),
        said(Role::ASSISTANT, "resp-1", 3, "12:00:02", "Goodbye"),
    ];
    let answer = WorkflowAgent::merge_updates(updates, "final-response").unwrap();
    let expected = ["text ", "text ", "function_result orphan_call_id"];
    assert_eq!(sequence(&answer), expected);
}
