//! Calls that the host answers, in the same answer of the model as calls that a person approves.

use agent_framework_core::Tool;
use agent_framework_core::types::{AgentResponseUpdate, Content, Role};
use agent_framework_core::{AgentContext, MiddlewareSet, from_fn};
use agent_framework_harness::ToolApproval;
use agent_framework_testkit::AgentPlayed;
use serde_json::json;

use super::allows;
use crate::talk::{Talk, approvals, call, empty_call, free, guarded, guarded_echo, names};

fn host_tool(name: &str) -> Tool {
    Tool::declaration(name, "Handled by the caller", json!({"type": "object"}))
}

/// The call that the host must answer.
fn host_call(played: &AgentPlayed) -> Content {
    let requests = played.requests();
    let mut calls = requests
        .into_iter()
        .filter(|one| one.as_function_call().is_some());
    calls.next().unwrap()
}

/// What the host found out.
fn host_result(call: &Content) -> Content {
    let call = call.as_function_call().unwrap();
    let mut result = Content::function_result(&call.call_id, "host result");
    result
        .as_function_result_mut()
        .unwrap()
        .id
        .clone_from(&call.id);
    result
}

#[tokio::test]
async fn test_tool_approval_middleware_auto_approves_with_host_pause_and_cached_safe_call() {
    for is_streamed in [false, true] {
        let (safe, write) = (
            free("safe_read", "safe"),
            guarded("guarded_write", "written"),
        );
        let tools = [safe.clone(), write.clone(), host_tool("host_read")];
        let talk = Talk::new(tools.clone(), allows("guarded_write")).streamed(is_streamed);
        talk.calls([
            empty_call("host", "host_read"),
            empty_call("safe", "safe_read"),
            empty_call("guarded", "guarded_write"),
        ]);
        let first = talk.run("run mixed batch").await;
        assert_eq!(approvals(&first), []);
        let request = host_call(&first);
        assert_eq!(request.as_function_call().unwrap().name, "host_read");
        let unrelated = talk.run("unrelated turn").await;
        assert_eq!(unrelated.response().messages, []);
        assert_eq!((safe.call_count(), write.call_count()), (0, 0));
        talk.says("done");
        let last = talk.run(host_result(&request)).await;
        assert_eq!(last.response().text(), "done");
        assert_eq!((safe.call_count(), write.call_count()), (1, 1));
    }
}

#[tokio::test]
async fn test_tool_approval_middleware_mixed_batch_is_order_independent() {
    for is_approval_first in [true, false] {
        let write = guarded_echo("guarded_write");
        let tools = [write.clone(), host_tool("host_read")];
        let talk = Talk::new(tools.clone(), allows("guarded_write"));
        let mut calls = vec![
            call("approval", "guarded_write", json!({"value": "approved"})),
            empty_call("host", "host_read"),
        ];
        if !is_approval_first {
            calls.reverse();
        }
        talk.calls(calls);
        let first = talk.run("run mixed batch").await;
        assert_eq!(approvals(&first), []);
        let request = host_call(&first);
        assert_eq!(names(std::slice::from_ref(&request)), ["host_read"]);
        assert_eq!(write.call_count(), 0);
        talk.says("done");
        let last = talk.run(host_result(&request)).await;
        assert_eq!(last.response().text(), "done");
        assert_eq!(write.call_count(), 1);
    }
}

#[tokio::test]
async fn test_tool_approval_middleware_keeps_manual_approvals_together_with_host_pause() {
    const ORDER: [&str; 3] = ["first_guarded", "host_read", "second_guarded"];
    for is_streamed in [false, true] {
        let tools = [
            guarded("first_guarded", "first"),
            host_tool("host_read"),
            guarded("second_guarded", "second"),
        ];
        let talk = Talk::new(tools.clone(), ToolApproval::new()).streamed(is_streamed);
        talk.calls(ORDER.map(|name| empty_call(name, name)));
        let played = talk.run("run mixed batch").await;
        if is_streamed {
            let updates = played.updates.iter();
            let requests = updates.flat_map(AgentResponseUpdate::user_input_requests);
            let requests: Vec<_> = requests.cloned().collect();
            assert_eq!(names(&requests), ORDER);
        }
        let requests = played.requests();
        let mut found = names(&requests);
        if is_streamed {
            found.sort_unstable();
        }
        assert_eq!(found, ORDER);
        let state = talk.state("tool_approval");
        assert_eq!(state["queued_approval_requests"], json!([]));
    }
}

#[tokio::test]
async fn test_tool_approval_middleware_preserves_split_streamed_mixed_batch_order() {
    for is_approval_first in [true, false] {
        let approval = Content::approval_request("guarded", empty_call("guarded", "guarded"));
        let mut host = empty_call("host", "host_read");
        host.user_input_request = true;
        let mut requests = vec![approval, host];
        if !is_approval_first {
            requests.reverse();
        }
        let updates: Vec<_> = requests
            .iter()
            .map(|request| {
                let mut update = AgentResponseUpdate::new(vec![request.clone()]);
                update.role = Some(Role::ASSISTANT);
                update
            })
            .collect();
        // It answers in the place of the agent.
        let inner = from_fn(move |context: &mut AgentContext, _| {
            context.reply = Some(super::single_steps::stream(updates.clone()));
            Box::pin(std::future::ready(Ok(())))
        });
        let middleware = MiddlewareSet::new().with_agent(ToolApproval::new());
        let middleware = middleware.with_agent(inner);
        let talk = Talk::build(|agent| agent.middleware(middleware)).streamed(true);
        let played = talk.run("go").await;
        let seen = played.updates.iter();
        let seen = seen.flat_map(AgentResponseUpdate::user_input_requests);
        assert_eq!(seen.cloned().collect::<Vec<_>>(), requests);
        let state = talk.state("tool_approval");
        assert_eq!(state["queued_approval_requests"], json!([]));
    }
}

#[tokio::test]
async fn test_tool_approval_middleware_policy_approval_reclassifies_host_tool() {
    for is_streamed in [false, true] {
        let tool = host_tool("guarded_host").needs_approval();
        let talk = Talk::new([tool], allows("guarded_host")).streamed(is_streamed);
        talk.calls([empty_call("host", "guarded_host")]);
        let played = talk.run("run Host tool").await;
        assert_eq!(approvals(&played), []);
        let requests = played.requests();
        assert_eq!(names(&requests), ["guarded_host"]);
        assert_eq!(requests[0].type_name(), "function_call");
    }
}
