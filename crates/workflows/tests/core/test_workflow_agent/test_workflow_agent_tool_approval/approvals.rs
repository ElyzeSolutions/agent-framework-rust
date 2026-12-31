//! An agent in the workflow asks for the approval of a tool.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponseUpdate, Arguments, Content, FunctionCall, JsonMap, Message,
};
use agent_framework_workflows::{
    AgentExecutorRequest, Context, Executor, Workflow, WorkflowBuilder,
};
use serde_json::json;

use super::super::{agent, live, whole};
use crate::agents::{Answer, FakeAgent, answer};

/// The request that the agent makes.
fn request(id: &str) -> Content {
    let arguments = JsonMap::from_iter([("path".to_owned(), json!("/tmp/secret.txt"))]);
    let call = FunctionCall::new(id, "delete_file", Arguments::Map(arguments));
    Content::approval_request(id, call)
}

/// All decisions in these messages.
fn decisions(messages: &[Message]) -> Vec<String> {
    let contents = messages.iter().flat_map(|one| &one.contents);
    let decisions = contents.filter_map(Content::as_approval_response);
    decisions
        .map(|one| format!("approved={} id={}", one.approved, one.id))
        .collect()
}

/// An agent that wants an approval first, and then tells the decision.
fn approving(id: &str) -> (Arc<FakeAgent>, Workflow) {
    let asked = request(id);
    let mock = FakeAgent::new("mock", "approval-agent", move |_, request| {
        let seen = decisions(&request.input);
        let content = if seen.is_empty() {
            asked.clone()
        } else {
            Content::text(format!("done ({})", seen.join("; ")))
        };
        Answer::Whole(answer(vec![content]))
    });
    let handler = |messages: Vec<Message>, ctx: Context<AgentExecutorRequest>| async move {
        ctx.send(AgentExecutorRequest::new(messages));
        Ok(())
    };
    let start = Executor::function("start", handler).unwrap();
    let build = WorkflowBuilder::new(&start).edge(&start, &mock);
    (mock, build.build().unwrap())
}

#[tokio::test]
async fn test_tool_approval_request_forwarded_unchanged() {
    let (_, workflow) = approving("approval-abc-123");
    let answer = whole(&agent(&workflow), "please delete the file").await;
    let asked: Vec<_> = answer.user_input_requests().collect();
    assert_eq!(asked, [&request("approval-abc-123")]);
    assert_eq!(workflow.open_requests()[0].request_id, "approval-abc-123");
}

#[tokio::test]
async fn test_tool_approval_request_forwarded_unchanged_streaming() {
    let (_, workflow) = approving("approval-stream-1");
    let (updates, _) = live(&agent(&workflow), "hi").await;
    let asked = updates
        .iter()
        .flat_map(AgentResponseUpdate::user_input_requests);
    let asked: Vec<_> = asked.collect();
    assert_eq!(asked, [&request("approval-stream-1")]);
}

async fn decide(id: &str, approved: bool) {
    let (mock, workflow) = approving(id);
    let agent = agent(&workflow);
    let answer = whole(&agent, "delete it").await;
    assert_eq!(mock.runs(), 1);
    let asked = answer.user_input_requests().next().unwrap();
    let response = asked.to_approval_response(approved).unwrap();
    let answer = whole(&agent, response).await;
    assert_eq!(mock.runs(), 2);
    let expected = format!("approved={approved} id={id}");
    assert_eq!(decisions(&mock.last_input()), [&*expected]);
    assert_eq!(workflow.open_requests(), []);
    assert_eq!(answer.text(), format!("done ({expected})"));
}

#[tokio::test]
async fn test_tool_approval_response_resumes_agent() {
    decide("approval-resume-1", true).await;
}

#[tokio::test]
async fn test_tool_approval_response_rejected_resumes_agent() {
    decide("approval-reject-1", false).await;
}

#[tokio::test]
async fn test_tool_approval_request_id_matches_pending_request() {
    let (_, workflow) = approving("approval-id-match-1");
    whole(&agent(&workflow), "go").await;
    let open = workflow.open_requests();
    let ids: Vec<_> = open.iter().map(|one| &*one.request_id).collect();
    assert_eq!(ids, ["approval-id-match-1"]);
}
