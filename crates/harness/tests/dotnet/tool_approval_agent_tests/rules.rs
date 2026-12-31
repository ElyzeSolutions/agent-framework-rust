//! Which rule says yes, and in which order.

use std::sync::{Arc, Mutex};

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, FunctionCall, JsonMap};
use agent_framework_harness::ToolApproval;
use agent_framework_harness::approval::ToolApprovalRule;
use agent_framework_testkit::{answer, tool};
use serde_json::json;

use super::{always, asks};
use crate::talk::{Talk, approvals, call, empty_call, guarded, guarded_echo, message_kinds};

/// Approves the calls of these tools.
pub fn allows(names: &'static [&str]) -> ToolApproval {
    ToolApproval::new().approve_if(|call| names.contains(&call.name.as_str()))
}

fn with(name: &str, arguments: &str) -> FunctionCall {
    let call = Content::function_call("call", name, arguments);
    call.as_function_call().unwrap().clone()
}

#[test]
fn matches_rule_tool_level_rule_does_not_match_different_tool() {
    let rule = ToolApprovalRule::new("read").unwrap();
    assert!(rule.matches(&with("read", "{}")));
    for name in ["write", "Read", "read ", "read_all"] {
        assert!(!rule.matches(&with(name, "{}")), "{name}");
    }
}

#[test]
fn matches_rule_tool_with_args_rule_does_not_match_different_arg_count() {
    let arguments = json!({"path": "a"});
    let rule = ToolApprovalRule::new("read").unwrap();
    let rule = rule.with_arguments(arguments.as_object().unwrap());
    assert!(rule.matches(&with("read", r#"{"path": "a"}"#)));
    let others = [
        "{}",
        r#"{"path": "a", "more": 1}"#,
        r#"{"path": "b"}"#,
        r#"{"path": ["a"]}"#,
    ];
    for arguments in others {
        assert!(!rule.matches(&with("read", arguments)), "{arguments}");
    }
}

#[tokio::test]
async fn run_async_multiple_auto_approval_rules_first_match_wins_async() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let rule = |number: u32, says: bool| {
        let asked = Arc::clone(&asked);
        move |_: &FunctionCall| {
            asked.lock().unwrap().push(number);
            says
        }
    };
    let approval = ToolApproval::new();
    let approval = approval
        .approve_if(rule(1, false))
        .approve_if(rule(2, true));
    let approval = approval.approve_if(rule(3, true));
    let tool = guarded("read", "text");
    let talk = Talk::new(tool.clone(), approval);
    talk.calls([empty_call("call1", "read")]).says("done");
    assert_eq!(talk.run("go").await.response().text(), "done");
    assert_eq!(*asked.lock().unwrap(), [1, 2]);
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn run_async_standing_rule_takes_precedence_over_auto_approval_rule_async() {
    let asked = Arc::new(Mutex::new(0));
    let count = Arc::clone(&asked);
    let approval = ToolApproval::new().approve_if(move |_| {
        *count.lock().unwrap() += 1;
        false
    });
    let tool = guarded("read", "text");
    let talk = Talk::new(tool.clone(), approval);
    let request = asks(&talk, "call1").await;
    assert_eq!(*asked.lock().unwrap(), 1);
    talk.says("ok");
    talk.goes(always(&request)).await;
    talk.calls([empty_call("call2", "read")]).says("done");
    talk.goes("again").await;
    assert_eq!(tool.call_count(), 2);
    assert_eq!(*asked.lock().unwrap(), 1);
}

#[tokio::test]
async fn run_async_mixed_auto_approvals_preserve_original_order_async() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let writes = |name: &'static str| -> Tool {
        let order = Arc::clone(&order);
        let run = move |_: &JsonMap| {
            order.lock().unwrap().push(name);
            name.to_owned()
        };
        tool(name, &[], run).needs_approval()
    };
    let tools = [writes("heuristic"), writes("read")];
    let talk = Talk::build(|agent| {
        let approval = allows(&["heuristic"]);
        let middleware = agent_framework_core::MiddlewareSet::new().with_agent(approval);
        let agent = agent.tools(tools.to_vec()).middleware(middleware);
        agent.tool_loop(|config| config.is_parallel = false)
    });
    let request = asks(&talk, "call0").await;
    talk.says("ok");
    talk.goes(always(&request)).await;
    order.lock().unwrap().clear();
    let calls = [
        empty_call("call1", "heuristic"),
        empty_call("call2", "read"),
    ];
    talk.calls(calls).says("done");
    let played = talk.run("both").await;
    assert!(approvals(&played).is_empty(), "each call has a yes");
    assert_eq!(*order.lock().unwrap(), ["heuristic", "read"]);
    let messages = talk.last_request();
    let results = agent_framework_testkit::results(&messages);
    let last = &results[results.len() - 2..];
    assert_eq!(last, [("call1", "heuristic"), ("call2", "read")]);
}

#[tokio::test]
async fn run_async_message_with_only_auto_approved_content_removed_entirely_async() {
    let talk = Talk::new(guarded("tool", "ran"), allows(&["tool"]));
    let contents = vec![Content::text("Final text"), empty_call("call1", "tool")];
    talk.then(answer(contents)).says("Tools executed");
    let played = talk.run("go").await;
    let response = played.response();
    assert_eq!(response.text(), "Tools executed");
    assert_eq!(message_kinds(&played), [["function_result"], ["text"]]);
}

#[tokio::test]
async fn run_async_all_tools_auto_approval_rule_approves_any_tool_async() {
    let tools = [guarded("dangerous_tool", "ran"), guarded_echo("other")];
    let talk = Talk::new(tools.clone(), ToolApproval::new().approve_all());
    let other = call("2", "other", json!({"value": "x"}));
    talk.calls([empty_call("1", "dangerous_tool"), other]);
    talk.says("done");
    let played = talk.run("go").await;
    assert_eq!(approvals(&played), []);
    assert_eq!(played.response().text(), "done");
    assert_eq!(tools.map(|tool| tool.call_count()), [1, 1]);
}
