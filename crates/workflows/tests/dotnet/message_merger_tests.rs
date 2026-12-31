//! .NET: `MessageMergerTests.cs`.

use agent_framework_core::types::{AgentResponseUpdate, Content, FinishReason, Role};
use agent_framework_workflows::WorkflowAgent;

#[test]
fn test_message_merger_propagates_finish_reason_from_updates() {
    let mut text = AgentResponseUpdate::default();
    text.contents = vec![Content::text("Hello")];
    text.role = Some(Role::ASSISTANT);
    text.response_id = Some("response".to_owned());
    text.message_id = Some("message".to_owned());
    let mut last = text.clone();
    last.contents.clear();
    last.finish_reason = Some(FinishReason::CONTENT_FILTER);
    let answer = WorkflowAgent::merge_updates(vec![text, last], "merged").unwrap();
    assert_eq!(answer.text(), "Hello");
    assert_eq!(answer.finish_reason, Some(FinishReason::CONTENT_FILTER));
}
