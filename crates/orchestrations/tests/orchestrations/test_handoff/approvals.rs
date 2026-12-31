//! A tool of an agent needs a person.

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, Message};
use agent_framework_orchestrations::{HandoffAgentUserRequest, HandoffBuilder};
use agent_framework_testkit::{FakeClient, Reply, answer, broken_pair, say, tool};
use agent_framework_workflows::{Workflow, WorkflowEvent};

use super::{agent, asked, built, handoff, received, user_question};
use crate::common::streamed;

fn call(name: &str, id: &str) -> Reply {
    Reply::from(answer(vec![Content::function_call(id, name, "{}")]))
}

/// Answers only when each call has its result, as a strict service.
fn strict(contents: Vec<Content>) -> Reply {
    Reply::decide(move |request| {
        assert_eq!(broken_pair(request.messages.visible()), None);
        answer(contents.clone())
    })
}

/// A team of one agent with this tool.
fn alone(client: &FakeClient, tool: &Tool) -> Workflow {
    let agent = built(client, "refund_agent").tools([tool.clone()]);
    let agent = agent.build().unwrap();
    let builder = HandoffBuilder::new([&agent]).start_agent(&agent);
    builder.build().unwrap()
}

/// Says yes to the one question about a tool.
async fn approve(workflow: &Workflow, events: &[WorkflowEvent]) -> Vec<WorkflowEvent> {
    let requests = asked(events);
    assert_eq!(requests.len(), 1);
    let question: Content = requests[0].data.get().unwrap();
    let yes = question.to_approval_response(true).unwrap();
    let id = requests[0].request_id.clone();
    streamed(workflow.resume().answer(id, yes)).await
}

#[tokio::test]
async fn test_tool_approval_responses_are_not_replayed_from_history() {
    let refund = tool("submit_refund_counted", &[], |_| "ok".to_owned()).needs_approval();
    let client = FakeClient::new([
        call("submit_refund_counted", "refund-call-1"),
        say("Refund approved and recorded.").into(),
        say("No additional tool work needed.").into(),
    ]);
    let workflow = alone(&client, &refund);
    let events = streamed(workflow.run("start".to_owned())).await;
    let events = approve(&workflow, &events).await;
    let (request, text) = user_question(&events);
    assert!(text.ends_with("Refund approved and recorded."), "{text}");
    let more = HandoffAgentUserRequest::create_response("Thanks, what's next?");
    streamed(workflow.resume().answer(request.request_id.clone(), more)).await;
    assert_eq!(refund.call_count(), 1);
    assert_eq!(client.calls(), 3);
}

#[tokio::test]
async fn test_handoff_resume_preserves_approval_function_call_for_stateless_runs() {
    let refund = tool("submit_refund", &[], |_| "ok".to_owned()).needs_approval();
    let client = FakeClient::new([
        call("submit_refund", "refund-call-1"),
        strict(vec![Content::text("Refund submitted.")]),
    ]);
    let workflow = alone(&client, &refund);
    let events = streamed(workflow.run("start".to_owned())).await;
    approve(&workflow, &events).await;
    assert_eq!((client.calls(), refund.call_count()), (2, 1));
}

#[tokio::test]
async fn test_handoff_resume_preserves_approved_tool_output_for_stateless_runs() {
    let submit = tool("submit_refund", &[], |_| "submitted".to_owned()).needs_approval();
    let refunds = FakeClient::new([
        call("submit_refund", "call_submit_refund_approved"),
        strict(vec![
            Content::text("refund_agent reply"),
            handoff("order_agent", "refund-order-handoff-1"),
        ]),
        strict(vec![Content::text("Refund agent resumed.")]),
    ]);
    let orders = FakeClient::new([
        say("Would you like a replacement or a refund?").into(),
        strict(vec![handoff("refund_agent", "order-refund-handoff-1")]),
    ]);
    let refund = built(&refunds, "refund_agent").tools([submit.clone()]);
    let refund = refund.build().unwrap();
    let builder = HandoffBuilder::new([&refund, &agent(&orders, "order_agent")]);
    let workflow = builder.start_agent(&refund).build().unwrap();
    let events = streamed(workflow.run("start".to_owned())).await;
    let events = approve(&workflow, &events).await;
    let (request, _) = user_question(&events);
    assert_eq!(&*request.source_executor_id, "order_agent");

    let more = HandoffAgentUserRequest::create_response("Please continue with refund.");
    let run = workflow.resume().answer(request.request_id.clone(), more);
    let events = streamed(run).await;
    assert_eq!(user_question(&events).1, "Refund agent resumed.");
    assert_eq!((refunds.calls(), submit.call_count()), (3, 1));
    let last = received(&refunds, 2);
    let texts: Vec<String> = last.iter().map(Message::text).collect();
    assert!(
        texts
            .iter()
            .any(|one| one == "Please continue with refund.")
    );
}
