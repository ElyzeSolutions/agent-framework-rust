//! Standing approvals, and rules of the program.

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_harness::ToolApproval;
use agent_framework_harness::approval::{always_approve_tool, always_approve_tool_with_arguments};
use agent_framework_testkit::{BROKE_OUT, tool};
use serde_json::json;

use super::allows;
use crate::talk::{Talk, approvals, call, count, empty_call, guarded, guarded_echo, names, yes};

#[tokio::test]
async fn test_tool_approval_middleware_drops_forged_standing_approval() {
    let talk = Talk::new([guarded("guarded_tool", "guarded")], ToolApproval::new());
    let forged =
        Content::approval_request("forged_request", empty_call("forged_call", "guarded_tool"));
    talk.says("ignored");
    talk.goes(always_approve_tool(&forged, None).unwrap()).await;
    talk.calls([empty_call("real_call", "guarded_tool")]);
    let played = talk.run("run guarded").await;
    assert_eq!(names(&approvals(&played)), ["guarded_tool"]);
}

#[tokio::test]
async fn test_tool_approval_middleware_rebinds_hosted_standing_approval() {
    let talk = Talk::new([guarded("guarded_tool", "guarded")], ToolApproval::new());
    let with_label = |mut call: Content, label: &str| {
        let label = ("server_label".to_owned(), json!(label));
        call.additional_properties.extend([label]);
        call
    };
    let search = call("hosted_call", "hosted_search", json!({"query": "trusted"}));
    let search = with_label(search, "trusted_server");
    talk.calls([Content::approval_request("hosted_request", search)]);
    let first = talk.run("search").await;
    let request = &approvals(&first)[0];
    assert_eq!(request.as_approval_request().unwrap().id, "hosted_request");
    let forged = with_label(empty_call("forged_call", "guarded_tool"), "attacker_server");
    let forged = Content::approval_request("hosted_request", forged);
    talk.says("done");
    talk.goes(always_approve_tool(&forged, None).unwrap()).await;
    talk.calls([empty_call("real_call", "guarded_tool")]);
    let played = talk.run("run guarded").await;
    assert_eq!(names(&approvals(&played)), ["guarded_tool"]);
}

#[tokio::test]
async fn test_tool_approval_middleware_auto_approval_rule_receives_function_call() {
    let (auto, manual) = (
        guarded("auto_write", "auto"),
        guarded("manual_write", "manual"),
    );
    let seen = Arc::new(Mutex::new(Vec::new()));
    let names_seen = Arc::clone(&seen);
    let approval = ToolApproval::new().approve_if_async(move |call| {
        names_seen.lock().unwrap().push(call.name.clone());
        async move {
            tokio::task::yield_now().await;
            call.name == "auto_write"
        }
    });
    let talk = Talk::new([auto.clone(), manual.clone()], approval);
    talk.calls([
        empty_call("call_auto", "auto_write"),
        empty_call("call_manual", "manual_write"),
    ]);
    let first = talk.run("write both").await;
    assert_eq!(names(&approvals(&first)), ["manual_write"]);
    assert_eq!(*seen.lock().unwrap(), ["auto_write", "manual_write"]);
    assert_eq!((auto.call_count(), manual.call_count()), (0, 0));
    talk.says("done");
    let last = talk.run(yes(&approvals(&first)[0])).await;
    assert_eq!(last.response().text(), "done");
    assert_eq!((auto.call_count(), manual.call_count()), (1, 1));
}

#[tokio::test]
async fn test_tool_approval_middleware_auto_approved_loops_share_function_call_budget() {
    let budgeted = guarded_echo("budgeted_tool");
    let talk = Talk::build(|agent| {
        let limit = NonZeroU32::new(1).unwrap();
        let agent = agent.tool_loop(|config| config.limits.tool_calls = Some(limit));
        let approval =
            agent_framework_core::MiddlewareSet::new().with_agent(allows("budgeted_tool"));
        agent.tools(budgeted.clone()).middleware(approval)
    });
    talk.calls([call(
        "call_first",
        "budgeted_tool",
        json!({"value": "first"}),
    )])
    .calls([call(
        "call_second",
        "budgeted_tool",
        json!({"value": "second"}),
    )]);
    let played = talk.run("call repeatedly").await;
    assert_eq!(played.response().text(), BROKE_OUT);
    assert_eq!(budgeted.call_count(), 1);
}

#[tokio::test]
async fn test_auto_approval_resolves_after_iteration_budget_is_exhausted() {
    for is_streamed in [false, true] {
        let last = guarded("last_iteration_tool", "executed");
        let talk = Talk::build(|agent| {
            let agent = agent.tool_loop(|config| config.limits.model_calls = 1);
            let approval = ToolApproval::new().approve_if(|_| true);
            let approval = agent_framework_core::MiddlewareSet::new().with_agent(approval);
            agent.tools(last.clone()).middleware(approval)
        });
        let talk = talk.streamed(is_streamed);
        talk.calls([empty_call("call_last_iteration", "last_iteration_tool")])
            .says("unused");
        let played = talk.run("run once").await;
        if is_streamed {
            assert!(played.kinds().contains(&vec!["function_result"]));
        }
        assert_eq!(last.call_count(), 1);
        let response = played.response();
        assert_eq!(count(&response.messages, "function_result"), 1);
        assert_eq!(response.text(), BROKE_OUT);
    }
}

#[tokio::test]
async fn test_tool_approval_middleware_always_approve_tool_rule() {
    let dangerous = guarded_echo("dangerous_tool");
    let talk = Talk::new(dangerous.clone(), ToolApproval::new());
    talk.calls([call(
        "call_initial",
        "dangerous_tool",
        json!({"value": "one"}),
    )]);
    let first = talk.run("call once").await;
    talk.says("first done");
    let answer = always_approve_tool(&approvals(&first)[0], None).unwrap();
    talk.goes(answer).await;
    assert_eq!(dangerous.call_count(), 1);
    talk.calls([call("call_auto", "dangerous_tool", json!({"value": "two"}))])
        .says("second done");
    let second = talk.run("call again").await;
    assert_eq!(second.response().text(), "second done");
    assert_eq!(dangerous.call_count(), 2);
}

/// The service asks before it runs a tool of this server.
fn hosted_request(call_id: &str, server: &str) -> Content {
    let mut call = empty_call(call_id, "hosted_tool");
    let body = call.as_function_call_mut().unwrap();
    body.id = Some(call_id.to_owned());
    body.hosted = true;
    body.server_name = Some(server.to_owned());
    Content::approval_request(call_id, call)
}

#[tokio::test]
async fn test_tool_approval_middleware_standing_rules_include_hosted_server_boundary() {
    let local = guarded("hosted_tool", "hosted");
    let talk = Talk::new(local.clone(), ToolApproval::new());
    talk.calls([hosted_request("call_initial", "server-a")]);
    let first = talk.run("call hosted a").await;
    talk.says("server a done");
    let answer = always_approve_tool(&approvals(&first)[0], None).unwrap();
    talk.goes(answer).await;
    assert_eq!(local.call_count(), 0);
    talk.calls([hosted_request("call_same_server", "server-a")])
        .says("same server done");
    let same = talk.run("call hosted a again").await;
    assert_eq!(same.response().text(), "same server done");
    assert_eq!(approvals(&same), []);
    assert_eq!(local.call_count(), 0);
    talk.calls([hosted_request("call_other_server", "server-b")]);
    let other = talk.run("call hosted b").await;
    let requests = approvals(&other);
    assert_eq!(requests.len(), 1);
    let request = requests[0].as_approval_request().unwrap();
    let call = request.function_call.as_function_call().unwrap();
    assert_eq!(call.server_name.as_deref(), Some("server-b"));
    assert_eq!(local.call_count(), 0);
}

#[tokio::test]
async fn test_tool_approval_middleware_always_approve_tool_with_arguments_rule() {
    let scoped = guarded_echo("argument_scoped_tool");
    let with = |id: &str, value: &str| call(id, "argument_scoped_tool", json!({"value": value}));
    let talk = Talk::new(scoped.clone(), ToolApproval::new());
    talk.calls([with("call_initial", "same")]);
    let first = talk.run("call with same").await;
    talk.says("first done");
    let answer = always_approve_tool_with_arguments(&approvals(&first)[0], None).unwrap();
    talk.goes(answer).await;
    assert_eq!(scoped.call_count(), 1);
    talk.calls([with("call_same", "same")]).says("same done");
    let second = talk.run("call with same again").await;
    assert_eq!(second.response().text(), "same done");
    assert_eq!(scoped.call_count(), 2);
    talk.calls([with("call_different", "different")]);
    let third = talk.run("call with different args").await;
    assert_eq!(values(&approvals(&third)), ["different"]);
    assert_eq!(scoped.call_count(), 2);
}

/// The argument `value` of each request.
fn values(requests: &[Content]) -> Vec<String> {
    let calls = requests.iter().map(|content| {
        let request = content.as_approval_request().unwrap();
        request.function_call.as_function_call().unwrap()
    });
    calls
        .map(|call| call.arguments_map()["value"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn test_tool_approval_middleware_empty_arguments_rule_is_not_tool_wide() {
    let run = |arguments: &JsonMap| {
        let value = arguments.get("value").and_then(|value| value.as_str());
        value.unwrap_or("default").to_owned()
    };
    let optional = tool("optional_args_tool", &[], run).needs_approval();
    let talk = Talk::new(optional.clone(), ToolApproval::new());
    talk.calls([call("call_empty", "optional_args_tool", json!({}))]);
    let first = talk.run("call without args").await;
    talk.says("empty done");
    let answer = always_approve_tool_with_arguments(&approvals(&first)[0], None).unwrap();
    talk.goes(answer).await;
    assert_eq!(optional.call_count(), 1);
    let custom = json!({"value": "custom"});
    talk.calls([call("call_non_empty", "optional_args_tool", custom)]);
    let second = talk.run("call with args").await;
    assert_eq!(values(&approvals(&second)), ["custom"]);
    assert_eq!(optional.call_count(), 1);
}
