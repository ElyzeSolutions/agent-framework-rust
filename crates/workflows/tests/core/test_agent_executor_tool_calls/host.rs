//! The host runs a tool that the framework only knows by name.

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, FunctionResult, Role};
use agent_framework_testkit::{FakeClient, answer, say};
use agent_framework_workflows::WorkflowBuilder;
use serde_json::json;

use super::{
    DONE, call, events, guarded, last_request, outputs, questions, results, texts, with_text,
};
use crate::agents::LoopAgent;
use crate::helpers::done;

const HOST: &str = "client_side_tool";
const GUARDED: &str = "mock_tool_requiring_approval";

fn declared() -> Tool {
    let schema = json!({"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]});
    let about = "A client-side tool that the framework cannot execute.";
    Tool::declaration(HOST, about, schema)
}

fn result(call: &Content, text: &str) -> Content {
    let call = call.as_function_call().unwrap();
    let mut result = FunctionResult::new(&call.call_id, vec![text.into()]);
    result.id.clone_from(&call.id);
    result.into()
}

async fn answer_host(calls: &[&str], is_streamed: bool) {
    let made = calls.iter().map(|id| call(id, HOST, "test")).collect();
    let client = FakeClient::new([answer(made), say(DONE)]);
    let workflow = with_text(&LoopAgent::new(
        "DeclarationOnlyAgent",
        &client,
        &[declared()],
    ));
    let run = workflow.run("Use the client side tool".to_owned());
    let paused = questions(&events(run, is_streamed).await);
    let asked: Vec<_> = paused
        .iter()
        .map(|(_, content)| {
            let call = content.as_function_call().unwrap();
            (call.name.as_str(), call.call_id.as_str())
        })
        .collect();
    let expected: Vec<_> = calls.iter().map(|id| (HOST, *id)).collect();
    assert_eq!(asked, expected);
    let mut run = workflow.resume();
    for (request, call) in &paused {
        run = run.answer(&request.request_id, result(call, "client result"));
    }
    assert_eq!(texts(&events(run, is_streamed).await), DONE);
}

#[tokio::test]
async fn test_agent_executor_declaration_only_tool_emits_request_info() {
    answer_host(&["1"], false).await;
}

#[tokio::test]
async fn test_agent_executor_declaration_only_tool_emits_request_info_streaming() {
    answer_host(&["1"], true).await;
}

#[tokio::test]
async fn test_agent_executor_parallel_declaration_only_tool_emits_request_info() {
    answer_host(&["1", "2"], false).await;
}

#[tokio::test]
#[ignore = "passes as soon as the tool loop runs allowed calls (branch engine-approvals)"]
async fn test_agent_executor_mixed_resume_executes_once_and_preserves_host_result() {
    for (approved, is_streamed) in [(false, false), (false, true), (true, false), (true, true)] {
        let made = vec![
            call("approval-call", GUARDED, "approved"),
            call("host-call", HOST, "hosted"),
        ];
        let client = FakeClient::new([answer(made), say(DONE), say(DONE)]);
        let guarded = guarded();
        let tools = [guarded.clone(), declared()];
        let agent = LoopAgent::new("MixedApprovalAgent", &client, &tools);
        let workflow = WorkflowBuilder::new(&agent).build().unwrap();
        let run = workflow.run("Run both tools".to_owned());
        let paused = questions(&events(run, is_streamed).await);
        let [(approval, question), (host, host_call)] = &paused[..] else {
            panic!("two questions: {paused:?}");
        };
        assert_eq!(guarded.call_count(), 0);

        let host_result = result(host_call, "42");
        let run = workflow.resume().answer(&host.request_id, host_result);
        assert_eq!(done(run).await.output_values().len(), 0);
        assert_eq!((guarded.call_count(), client.calls()), (0, 1));

        let decision = question.to_approval_response(approved).unwrap();
        let run = workflow.resume().answer(&approval.request_id, decision);
        events(run, is_streamed).await;
        assert_eq!(guarded.call_count(), u32::from(approved));
        assert_eq!(client.calls(), 2);
        let count = |id: &str| {
            let parts = last_request(&client).into_iter();
            let results = parts.filter(|(message, content)| {
                let result = content.as_function_result();
                message.role == Role::TOOL && result.is_some_and(|one| one.call_id == id)
            });
            results.count()
        };
        assert_eq!((count("host-call"), count("approval-call")), (1, 1));

        done(workflow.run("Continue without another tool call".to_owned())).await;
        assert_eq!(guarded.call_count(), u32::from(approved));
        assert_eq!((count("host-call"), count("approval-call")), (1, 1));
        let kinds = last_request(&client).into_iter();
        let mut kinds = kinds.map(|(_, content)| content.type_name().to_owned());
        assert!(!kinds.any(|kind| kind.starts_with("function_approval")));
    }
}

#[tokio::test]
async fn test_workflow_cancels_host_member_of_mixed_batch_with_terminal_result() {
    let made = vec![
        call("approval-call", GUARDED, "approved"),
        call("host-call", HOST, "hosted"),
    ];
    let client = FakeClient::new([answer(made), say(DONE)]);
    let tools = [guarded(), declared()];
    let workflow = with_text(&LoopAgent::new("MixedApprovalAgent", &client, &tools));
    let run = workflow.run("Run both tools".to_owned());
    let paused = questions(done(run).await.events());
    let run = workflow.resume().cancel([&paused[1].0.request_id]);
    assert_eq!(outputs(&done(run).await), [""; 0]);
    let decision = paused[0].1.to_approval_response(true).unwrap();
    let run = workflow.resume().answer(&paused[0].0.request_id, decision);
    assert_eq!(outputs(&done(run).await), [DONE]);
    let parts = last_request(&client);
    let cancelled = parts.iter().find(|(_, content)| {
        let result = content.as_function_result();
        result.is_some_and(|result| result.call_id == "host-call")
    });
    let (_, cancelled) = cancelled.unwrap();
    assert_eq!(cancelled.additional_properties["cancelled"], true);
}

#[tokio::test]
async fn test_workflow_host_cancellation_preserves_occurrence_with_reused_call_id() {
    let made = vec![
        call("approval-call", GUARDED, "approved"),
        call("host-call", HOST, "hosted"),
        call("host-call", HOST, "also-hosted"),
    ];
    let client = FakeClient::new([answer(made), say(DONE)]);
    let tools = [guarded(), declared()];
    let workflow = with_text(&LoopAgent::new("MixedApprovalAgent", &client, &tools));
    let run = workflow.run("Run all tools".to_owned());
    let paused = questions(done(run).await.events());
    assert_eq!(paused.len(), 3);
    let id = |index: usize| paused[index].1.as_function_call().unwrap().id.clone();
    assert_ne!(id(1), id(2));
    let run = workflow.resume().cancel([&paused[1].0.request_id]);
    assert_eq!(outputs(&done(run).await), [""; 0]);
    let decision = paused[0].1.to_approval_response(true).unwrap();
    let sibling = result(&paused[2].1, "Host sibling completed.");
    let run = workflow.resume().answer(&paused[0].0.request_id, decision);
    let run = run.answer(&paused[2].0.request_id, sibling);
    assert_eq!(outputs(&done(run).await), [DONE]);
    let mut found: Vec<_> = results(&client)
        .into_iter()
        .filter(|result| result.call_id == "host-call")
        .map(|result| result.id)
        .collect();
    let mut expected = vec![id(1), id(2)];
    found.sort_unstable();
    expected.sort_unstable();
    assert_eq!(found, expected);
}
