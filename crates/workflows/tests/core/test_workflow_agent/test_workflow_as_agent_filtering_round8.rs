//! Python: `TestWorkflowAsAgentFilteringRound8`.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, FunctionCall, Message, Role,
};

use super::{agent, live, update_texts, usage, whole, yielding};

#[tokio::test]
async fn test_workflow_as_agent_keeps_informational_only_call() {
    let call = FunctionCall {
        informational_only: true,
        ..FunctionCall::new("info-1", "mcp_server_status", "{}")
    };
    let content = Content::from(call);
    let message = Message::new(Role::ASSISTANT, vec![content.clone()]);
    let agent = agent(&yielding(vec![vec![message]]));
    let answer = whole(&agent, "test").await;
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].contents, std::slice::from_ref(&content));
    let (updates, _) = live(&agent, "test").await;
    assert_eq!(updates[0].contents, [content]);
}

#[tokio::test]
async fn test_workflow_as_agent_stream_role_gate_scoped_per_message() {
    let part = |text: &str, role: Option<Role>, id: &str| AgentResponseUpdate {
        role,
        message_id: Some(id.to_owned()),
        ..AgentResponseUpdate::text_part(text)
    };
    let sent = vec![
        part("user said hi", Some(Role::USER), "m-user"),
        part("assistant answer", None, "m-answer"),
        part(" and more user", None, "m-user"),
    ];
    let (updates, _) = live(&agent(&yielding(sent)), "test").await;
    assert_eq!(update_texts(&updates), ["assistant answer"]);
}

#[tokio::test]
async fn test_workflow_as_agent_keeps_usage_when_every_message_is_filtered() {
    let sent = AgentResponse {
        usage_details: Some(usage(11, 7, 18)),
        ..AgentResponse::from(Message::user("echoed user"))
    };
    let answer = whole(&agent(&yielding(vec![sent])), "test").await;
    assert_eq!(answer.messages, []);
    assert_eq!(answer.usage_details, Some(usage(11, 7, 18)));
}
