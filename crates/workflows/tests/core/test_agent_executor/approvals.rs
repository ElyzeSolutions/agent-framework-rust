//! An approval is a request to the outside, and never also an output.

use std::sync::Arc;

use agent_framework_core::types::{Content, FunctionCall, Role};
use agent_framework_workflows::{AgentExecutor, Workflow, WorkflowBuilder, WorkflowEvent};

use crate::agents::{Answer, FakeAgent, answer};
use crate::helpers::{done, named, streamed};

fn approving(id: &'static str) -> (Arc<FakeAgent>, Workflow) {
    let agent = FakeAgent::new("approve_agent", "ApproveAgent", move |_, _| {
        let call = FunctionCall::new(id, "delete_file", r#"{"path": "/tmp/secret.txt"}"#);
        Answer::Whole(answer(vec![Content::approval_request(id, call)]))
    });
    let shared: Arc<FakeAgent> = Arc::clone(&agent);
    let executor = AgentExecutor::new(shared).id("approve_exec").build();
    let workflow = WorkflowBuilder::new(executor.unwrap()).build();
    (agent, workflow.unwrap())
}

/// One request with the approval, and no output.
fn check(events: &[WorkflowEvent], id: &str) {
    let [WorkflowEvent::Request(request)] = named(events, "request_info")[..] else {
        panic!("one request: {events:?}");
    };
    assert_eq!(request.request_id, id);
    let content = request.data.get::<Content>().unwrap();
    assert_eq!(content.as_approval_request().unwrap().id, id);
    assert_eq!(named(events, "output").len(), 0);
}

#[tokio::test]
async fn test_agent_executor_does_not_double_emit_approval_non_streaming() {
    let (agent, workflow) = approving("apr_ns_1");
    let run = workflow.run("please delete it".to_owned());
    let result = done(run).await;
    check(result.events(), "apr_ns_1");
    assert_eq!(agent.runs(), 1);
}

#[tokio::test]
async fn test_agent_executor_does_not_double_emit_approval_streaming() {
    let (agent, workflow) = approving("apr_st_1");
    let run = workflow.run("please delete it".to_owned());
    let events = streamed(run).await;
    check(&events, "apr_st_1");
    assert_eq!(agent.runs(), 1);
}

#[tokio::test]
async fn test_agent_executor_request_info_uses_user_input_request_id() {
    let (agent, workflow) = approving("apr_match");
    let run = workflow.run("please delete it".to_owned());
    let result = done(run).await;
    assert_eq!(result.requests()[0].request_id, "apr_match");
    // The answer goes back to the agent with the role of a person.
    let request = result.requests()[0].data.get::<Content>().unwrap();
    let yes = request.to_approval_response(true).unwrap();
    let run = workflow.resume().answer("apr_match", yes.clone());
    done(run).await;
    let input = agent.last_input();
    assert_eq!(
        (input[0].role.clone(), input[0].contents.clone()),
        (Role::USER, vec![yes])
    );
}
