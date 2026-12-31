//! The same workflows behind an agent.

use agent_framework_core::AgentExt as _;
use agent_framework_core::types::{
    AgentResponseUpdate, Content, ErrorKind, FunctionResult, Message, Role, SafetyCheck,
};
use agent_framework_testkit::{FakeClient, answer, say};
use agent_framework_workflows::{WorkflowAgent, WorkflowBuilder};
use serde_json::json;

use super::computer::{COMPLETE, click, screen, two_clicks, workflow};
use super::host::declared;
use super::{DONE, last_request, results};
use crate::agents::LoopAgent;
use crate::helpers::soon;
use crate::test_workflow_agent::{agent, live, whole};

fn one_click() -> FakeClient {
    FakeClient::new([answer(vec![click(1)]), say(COMPLETE)])
}

/// The contents of the tool messages in the last request to the model.
fn screens(client: &FakeClient) -> Vec<Content> {
    let parts = last_request(client).into_iter();
    let parts = parts.filter(|(message, _)| message.role == Role::TOOL);
    parts.map(|(_, content)| content).collect()
}

/// The model wants a click, and the caller sees exactly this request.
async fn paused(client: &FakeClient) -> WorkflowAgent {
    let agent = agent(&workflow(client));
    let paused = whole(&agent, "Use the computer").await;
    let asked: Vec<_> = paused.user_input_requests().collect();
    assert_eq!(asked, [&click(1)]);
    assert_eq!(client.calls(), 1);
    agent
}

#[tokio::test]
async fn test_workflow_agent_computer_call_resumes_with_explicit_safety_acknowledgment() {
    let client = one_click();
    let agent = paused(&client).await;
    let resumed = whole(&agent, Message::tool(vec![screen(1)])).await;
    assert_eq!(resumed.text(), COMPLETE);
    assert_eq!(screens(&client), [screen(1)]);
}

#[tokio::test]
async fn test_workflow_agent_computer_call_resumes_without_screenshot() {
    let client = one_click();
    let agent = paused(&client).await;
    let mut result = screen(1);
    result.as_computer_result_mut().unwrap().screenshot = None;
    let resumed = whole(&agent, Message::tool(vec![result.clone()])).await;
    assert_eq!(resumed.text(), COMPLETE);
    assert_eq!(screens(&client), [result]);
}

#[tokio::test]
async fn test_workflow_agent_computer_call_rejects_unmatched_safety_or_call_id() {
    let with_checks = |ids: Option<&str>| {
        let mut result = screen(1);
        let checks = ids.map(|id| SafetyCheck {
            id: id.to_owned(),
            ..SafetyCheck::default()
        });
        let own = result.as_computer_result_mut().unwrap();
        own.acknowledged_safety_checks = checks.map(|one| vec![one]);
        result
    };
    let cases = [
        (with_checks(None), "explicitly acknowledge exactly"),
        (
            with_checks(Some("not-pending")),
            "explicitly acknowledge exactly",
        ),
        (screen(7), "must match exactly one pending request"),
    ];
    for (wrong, text) in cases {
        for is_live in [false, true] {
            let client = one_click();
            let agent = paused(&client).await;
            let run = agent.run(Message::tool(vec![wrong.clone()]));
            let end = if is_live {
                soon(run.stream().finish()).await
            } else {
                soon(run.into_future()).await
            };
            let error = end.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::AgentInvalidResponse);
            assert!(error.message().contains(text), "{error}");
            assert_eq!(client.calls(), 1);
            let right = Message::tool(vec![screen(1)]);
            assert_eq!(whole(&agent, right).await.text(), COMPLETE);
        }
    }
}

#[tokio::test]
async fn test_workflow_agent_streams_computer_request_and_resume() {
    let client = one_click();
    let agent = agent(&workflow(&client));
    let (updates, _) = live(&agent, "Use the computer").await;
    let asked = updates
        .iter()
        .flat_map(AgentResponseUpdate::user_input_requests);
    assert_eq!(asked.collect::<Vec<_>>(), [&click(1)]);
    let mut result = screen(1);
    let image = Content::uri("https://example.com/screenshot.png", Some("image/png"));
    let own = result.as_computer_result_mut().unwrap();
    own.screenshot = Some(Box::new(image.unwrap()));
    let (_, resumed) = live(&agent, Message::tool(vec![result.clone()])).await;
    assert_eq!(resumed.text(), COMPLETE);
    assert_eq!(screens(&client), [result]);
}

#[tokio::test]
async fn test_workflow_agent_parallel_computer_results_follow_call_order() {
    let client = two_clicks();
    let agent = agent(&workflow(&client));
    let paused = whole(&agent, "Use the computer").await;
    assert_eq!(paused.user_input_requests().count(), 2);
    let answers = Message::tool(vec![screen(2), screen(1)]);
    assert_eq!(whole(&agent, answers).await.text(), COMPLETE);
    assert_eq!(screens(&client), [screen(1), screen(2)]);
}

#[tokio::test]
async fn test_workflow_agent_preserves_structured_declaration_only_tool_result() {
    let call = super::call("1", "client_side_tool", "test");
    let client = FakeClient::new([answer(vec![call]), say(DONE)]);
    let inner = LoopAgent::new("HostAgent", &client, &[declared()]);
    let agent = agent(&WorkflowBuilder::new(&inner).build().unwrap());
    let paused = whole(&agent, "Use the client side tool").await;
    let asked: Vec<_> = paused.user_input_requests().collect();
    let call_id = &asked[0].as_function_call().unwrap().call_id;
    let result = FunctionResult {
        call_id: call_id.clone(),
        result: Some(json!({"answer": 42})),
        ..FunctionResult::default()
    };
    let answer = whole(&agent, Message::tool(vec![result.into()])).await;
    assert_eq!(answer.text(), DONE);
    let results = results(&client);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].result, Some(json!({"answer": 42})));
}
