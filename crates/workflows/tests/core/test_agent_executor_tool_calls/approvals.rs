//! A person allows a call.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponseUpdate, Content, FunctionResult, Role};
use agent_framework_testkit::{FakeClient, answer, say};
use agent_framework_workflows::{SubWorkflow, WorkflowBuilder, WorkflowEvent};

use super::{DONE, call, events, guarded, outputs, questions, texts, with_text};
use crate::agents::{Answer, FakeAgent, LoopAgent, update, update_as};
use crate::helpers::{done, streamed};

#[tokio::test]
async fn test_agent_executor_emits_tool_calls_in_streaming_mode() {
    let agent = FakeAgent::new("tool_agent", "ToolAgent", |_, _| {
        let result = FunctionResult::new("call_123", vec!["sunny".into()]);
        Answer::Updates(vec![
            update(vec!["Let me search for that...".into()]),
            update(vec![call("call_123", "search", "weather")]),
            update_as(Role::TOOL, vec![result.into()]),
            update(vec!["The weather is sunny, 72°F.".into()]),
        ])
    });
    let workflow = WorkflowBuilder::new(&agent).build().unwrap();
    let events = streamed(workflow.run("What's the weather?".to_owned())).await;
    let updates = events
        .iter()
        .filter_map(WorkflowEvent::output::<AgentResponseUpdate>);
    let contents: Vec<Content> = updates.flat_map(|update| update.contents).collect();
    let kinds: Vec<&str> = contents.iter().map(Content::type_name).collect();
    assert_eq!(kinds, ["text", "function_call", "function_result", "text"]);
    assert_eq!(contents[1].as_function_call().unwrap().name, "search");
    assert_eq!(
        contents[2].as_function_result().unwrap().call_id,
        "call_123"
    );
}

/// A model that calls the guarded tool, one or two times, and is done then.
fn model(calls: usize) -> FakeClient {
    let ids = ["1", "2"].iter().take(calls);
    let calls = ids.map(|id| call(id, "mock_tool_requiring_approval", "test"));
    FakeClient::new([answer(calls.collect()), say(DONE)])
}

fn yes(question: &Content) -> Content {
    question.to_approval_response(true).unwrap()
}

/// Asks for `calls` approvals, gives them, and reads the end.
async fn approve_all(calls: usize, is_streamed: bool) {
    let agent = LoopAgent::new("ApprovalAgent", &model(calls), &[guarded()]);
    let workflow = with_text(&agent);
    let run = workflow.run("Invoke tool requiring approval".to_owned());
    let paused = questions(&events(run, is_streamed).await);
    assert_eq!(paused.len(), calls);
    let mut run = workflow.resume();
    for (request, question) in &paused {
        let asked = &question.as_approval_request().unwrap().function_call;
        let asked = asked.as_function_call().unwrap();
        assert_eq!(asked.name, "mock_tool_requiring_approval");
        assert_eq!(asked.arguments, Some(r#"{"query": "test"}"#.into()));
        run = run.answer(&request.request_id, yes(question));
    }
    assert_eq!(texts(&events(run, is_streamed).await), DONE);
}

#[tokio::test]
async fn test_agent_executor_tool_call_with_approval() {
    approve_all(1, false).await;
}

#[tokio::test]
async fn test_agent_executor_tool_call_with_approval_streaming() {
    approve_all(1, true).await;
}

#[tokio::test]
async fn test_agent_executor_parallel_tool_call_with_approval() {
    approve_all(2, false).await;
}

#[tokio::test]
async fn test_agent_executor_parallel_tool_call_with_approval_streaming() {
    approve_all(2, true).await;
}

#[tokio::test]
async fn test_workflow_cancels_nested_pending_request_without_blocking_sibling() {
    let agent = LoopAgent::new("ApprovalAgent", &model(2), &[guarded()]);
    let nested = SubWorkflow::new("nested-workflow", &with_text(&agent));
    let nested = nested.propagate_requests().direct_output().build().unwrap();
    let parent = WorkflowBuilder::new(&nested).build().unwrap();
    let run = parent.run("Invoke tool requiring approval".to_owned());
    let paused = questions(done(run).await.events());
    let [(first, _), (second, question)] = &paused[..] else {
        panic!("two questions: {paused:?}");
    };
    done(parent.resume().cancel([&first.request_id])).await;
    let run = parent.resume().answer(&second.request_id, yes(question));
    assert_eq!(outputs(&done(run).await), [DONE]);
}

#[tokio::test]
async fn test_workflow_final_cancellation_resumes_accumulated_sibling_response() {
    let agent = LoopAgent::new("ApprovalAgent", &model(2), &[guarded()]);
    let workflow = with_text(&agent);
    let run = workflow.run("Invoke tool requiring approval".to_owned());
    let paused = questions(done(run).await.events());
    let run = workflow.resume();
    let run = run.answer(&paused[0].0.request_id, yes(&paused[0].1));
    assert_eq!(outputs(&done(run).await), [""; 0]);
    let run = workflow.resume().cancel([&paused[1].0.request_id]);
    assert_eq!(outputs(&done(run).await), [DONE]);
}

#[tokio::test]
#[ignore = "passes as soon as the tool loop runs allowed calls (branch engine-approvals)"]
async fn test_workflow_final_cancellation_preserves_runtime_tool_for_approved_sibling() {
    // Only the runs know the tool, not the agent.
    let tool = guarded();
    let agent = LoopAgent::new("ApprovalAgent", &model(2), &[]);
    let agent: Arc<LoopAgent> = agent;
    let workflow = with_text(&agent);
    let run = workflow.run("Invoke tool requiring approval".to_owned());
    let paused = questions(done(run.tools([tool.clone()])).await.events());
    let run = workflow.resume().tools([tool.clone()]);
    let run = run.answer(&paused[0].0.request_id, yes(&paused[0].1));
    assert_eq!(outputs(&done(run).await), [""; 0]);
    let run = workflow.resume().tools([tool.clone()]);
    let run = run.cancel([&paused[1].0.request_id]);
    assert_eq!(outputs(&done(run).await), [DONE]);
    assert_eq!(tool.call_count(), 1);
}
