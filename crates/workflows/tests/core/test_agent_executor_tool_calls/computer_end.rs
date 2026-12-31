//! Nobody makes a call for a computer, or the stream says that the operation is over.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponseUpdate, Content, ContinuationToken,
    FunctionCall, JsonMap, OperationState,
};
use agent_framework_testkit::{FakeClient, TestAgent, answer, say, tool, update};
use agent_framework_workflows::{WorkflowBuilder, WorkflowResult};
use serde_json::json;

use super::computer::{click, screen, two_clicks, workflow};
use super::{last_request, questions};
use crate::agents::LoopAgent;
use crate::helpers::{done, named, streamed};

/// All parts of all outputs.
fn parts(result: &WorkflowResult) -> Vec<Content> {
    let outputs = result.outputs::<AgentResponse>().into_iter();
    let messages = outputs.flat_map(|output| output.messages);
    messages.flat_map(|message| message.contents).collect()
}

fn no_result(number: usize) -> String {
    format!("Computer call computer-call-{number} was cancelled without a result.")
}

fn error_text(content: &Content) -> Option<&str> {
    content.as_error()?.message.as_deref()
}

#[tokio::test]
async fn test_agent_executor_keeps_trailing_metadata_with_computer_request_operation() {
    let part = |contents, state| ChatResponseUpdate {
        response_id: Some("computer-response".to_owned()),
        operation_state: Some(state),
        ..update(contents)
    };
    let mut progress = part(
        vec!["Checking the screen.".into()],
        OperationState::InProgress,
    );
    let token = json!({"resume": "foreground"}).as_object().unwrap().clone();
    progress.continuation_token = Some(ContinuationToken(token));
    let request = part(vec![click(1)], OperationState::InProgress);
    let end = part(Vec::new(), OperationState::Terminal);
    let client = FakeClient::new([vec![progress, request, end]]);
    let events = streamed(workflow(&client).run("Use the computer".to_owned())).await;
    let read = |name: &str| {
        let events = named(&events, name).into_iter();
        let updates = events.filter_map(|event| event.data()?.get::<AgentResponseUpdate>());
        updates.collect::<Vec<_>>()
    };
    let marks = read("intermediate");
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].operation_state, Some(OperationState::Terminal));
    assert_eq!(marks[0].response_id.as_deref(), Some("computer-response"));
    assert_eq!(questions(&events).len(), 1);
    assert!(
        read("output")
            .iter()
            .all(|update| !update.contents.is_empty())
    );
}

#[tokio::test]
async fn test_workflow_cancelling_one_computer_call_cancels_the_entire_batch_in_request_order() {
    let client = two_clicks();
    let workflow = workflow(&client);
    done(workflow.run("Use the computer".to_owned())).await;
    let result = done(workflow.resume().cancel(["computer-item-2"])).await;
    let parts = parts(&result);
    let errors: Vec<&str> = parts.iter().filter_map(error_text).collect();
    assert_eq!(errors, [no_result(1), no_result(2)]);
    assert_eq!(workflow.open_requests().len(), 0);
    assert_eq!(client.calls(), 1);
}

#[tokio::test]
async fn test_workflow_computer_cancellation_keeps_resolved_screenshot_and_starts_fresh() {
    let client = two_clicks();
    let workflow = workflow(&client);
    done(workflow.run("Use the computer".to_owned())).await;
    let run = workflow.resume().answer("computer-item-2", screen(2));
    assert_eq!(done(run).await.output_values().len(), 0);
    let result = done(workflow.resume().cancel(["computer-item-1"])).await;
    let parts = parts(&result);
    assert_eq!(error_text(&parts[0]), Some(&*no_result(1)));
    assert_eq!(parts[1..], [screen(2)]);
    assert_eq!(workflow.open_requests().len(), 0);
    assert_eq!(client.calls(), 1);

    let fresh = done(workflow.run("Start a new task".to_owned())).await;
    assert_eq!(fresh.output_values().len(), 1);
    assert_eq!(client.calls(), 2);
    let kinds = last_request(&client).into_iter();
    let mut kinds = kinds.map(|(_, content)| content.type_name().to_owned());
    assert!(!kinds.any(|kind| kind.starts_with("computer_tool")));
}

#[tokio::test]
async fn test_workflow_cancellation_does_not_fabricate_computer_result() {
    let client = FakeClient::new([answer(vec![click(1)])]);
    let workflow = workflow(&client);
    let paused = done(workflow.run("Use the computer".to_owned())).await;
    assert_eq!(paused.requests()[0].request_id, "computer-item-1");
    let result = done(workflow.resume().cancel(["computer-item-1"])).await;
    assert_eq!(client.calls(), 1);
    let [error] = &parts(&result)[..] else {
        panic!("one part");
    };
    assert_eq!(error_text(error), Some(&*no_result(1)));
    assert_eq!(error.additional_properties["cancelled_computer_call"], true);
}

#[tokio::test]
async fn test_workflow_cancelling_mixed_computer_batch_keeps_function_evidence_and_resets_service()
{
    let mut call = FunctionCall::new("function-call-1", "local_compute", "{}");
    call.id = Some("function-item-1".to_owned());
    let mut first = answer(vec![call.into(), click(1)]);
    first.conversation_id = Some("conversation-1".to_owned());
    let client = FakeClient::new([first, say("Mixed batch complete.")]);
    let local = tool("local_compute", &[], |_: &JsonMap| {
        "local result".to_owned()
    });
    let mut agent = TestAgent::new(&client, std::slice::from_ref(&local));
    agent.options.store = Some(true);
    let agent = LoopAgent::with("MixedAgent", agent);
    let workflow = WorkflowBuilder::new(&agent).build().unwrap();
    let paused = done(workflow.run("Use both".to_owned())).await;
    let requests = paused.requests();
    let [request] = requests[..] else {
        panic!("one question: {requests:?}");
    };
    let executor = workflow.graph().executor("MixedAgent").unwrap();
    let service_id = async || {
        let state = executor.save_state().await.unwrap().unwrap();
        state["agent_session"]["service_session_id"].clone()
    };
    assert_eq!(service_id().await, "conversation-1");
    let calls = client.calls();
    let result = done(workflow.resume().cancel([&request.request_id])).await;
    let parts = parts(&result);
    assert_eq!(
        parts[0].as_function_result().unwrap().call_id,
        "function-call-1"
    );
    assert_eq!(error_text(&parts[1]), Some(&*no_result(1)));
    assert_eq!(parts.len(), 2);
    assert_eq!(service_id().await, serde_json::Value::Null);
    assert_eq!((client.calls(), local.call_count()), (calls, 1));

    done(workflow.run("Start a new task".to_owned())).await;
    let kinds = last_request(&client).into_iter();
    let kinds: Vec<_> = kinds
        .map(|(_, content)| content.type_name().to_owned())
        .collect();
    assert_eq!(kinds, ["text"]);
}
