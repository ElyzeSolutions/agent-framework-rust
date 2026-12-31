//! Several calls in one answer of the model. Nothing runs before each one has a decision.

use std::sync::{Arc, Mutex};

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, JsonMap};
use agent_framework_testkit::tool;
use serde_json::json;

use crate::talk::{Talk, approvals, call, empty_call, free, guarded, names, no, user, yes};

/// The names of the tools in the order in which they ran.
#[derive(Clone, Default)]
struct Order(Arc<Mutex<Vec<String>>>);

impl Order {
    /// A tool that writes its name.
    fn tool(&self, name: &str, arguments: &[&str]) -> Tool {
        let (order, own) = (self.clone(), name.to_owned());
        tool(name, arguments, move |_: &JsonMap| {
            order.0.lock().unwrap().push(own.clone());
            format!("{own} result")
        })
    }

    fn names(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

/// An agent that runs one tool after the other.
fn one_by_one(tools: &[Tool]) -> Talk {
    Talk::build(|agent| {
        let agent = agent.tools(tools.to_vec());
        agent.tool_loop(|config| config.is_parallel = false)
    })
}

/// Two calls that a person must approve, and their requests.
async fn two_writes(order: &Order, second: &str) -> (Talk, Vec<Content>) {
    let tools = [
        order.tool("first_write", &[]).needs_approval(),
        order.tool(second, &[]).needs_approval(),
    ];
    let talk = one_by_one(&tools);
    talk.calls([
        empty_call("call_first", "first_write"),
        empty_call("call_second", second),
    ]);
    let first = talk.run("write twice").await;
    let requests = approvals(&first);
    assert_eq!(names(&requests), ["first_write", second]);
    (talk, requests)
}

#[tokio::test]
async fn test_mixed_batch_hides_already_approved_request_until_approval_replay() {
    let order = Order::default();
    let lookup = order.tool("lookup_work_items", &["query"]);
    let comment = order.tool("add_comment", &["comment"]).needs_approval();
    let talk = one_by_one(&[lookup, comment]);
    talk.calls([
        call("call_lookup", "lookup_work_items", json!({"query": "mine"})),
        call("call_comment", "add_comment", json!({"comment": "done"})),
    ]);
    let first = talk.run("update work item").await;
    let requests = approvals(&first);
    assert_eq!(names(&requests), ["add_comment"]);
    assert_eq!(order.names(), Vec::<String>::new());
    talk.says("complete");
    let second = talk.run(yes(&requests[0])).await;
    assert_eq!(second.response().text(), "complete");
    assert_eq!(order.names(), ["lookup_work_items", "add_comment"]);
}

#[tokio::test]
async fn test_sequential_approval_replay_preserves_model_order_when_responses_are_reversed() {
    let order = Order::default();
    let (talk, requests) = two_writes(&order, "second_write").await;
    talk.says("complete");
    let answers = user(vec![yes(&requests[1]), yes(&requests[0])]);
    let last = talk.run(answers).await;
    assert_eq!(last.response().text(), "complete");
    assert_eq!(order.names(), ["first_write", "second_write"]);
}

#[tokio::test]
async fn test_sequential_approval_replay_waits_for_the_complete_batch() {
    for is_approved in [true, false] {
        let order = Order::default();
        let (talk, requests) = two_writes(&order, "second_read").await;
        for _ in 0..2 {
            let partial = talk.run(yes(&requests[1])).await;
            assert_eq!(order.names(), Vec::<String>::new());
            assert_eq!(names(&approvals(&partial)), ["first_write"]);
        }
        talk.says("complete");
        let answer = requests[0].to_approval_response(is_approved).unwrap();
        let last = talk.run(answer).await;
        assert_eq!(last.response().text(), "complete");
        let expected: &[&str] = if is_approved {
            &["first_write", "second_read"]
        } else {
            &["second_read"]
        };
        assert_eq!(order.names(), expected);
    }
}

#[tokio::test]
async fn test_approval_batch_uses_the_first_decision_for_duplicate_responses() {
    let order = Order::default();
    let (talk, requests) = two_writes(&order, "second_write").await;
    talk.says("complete");
    let answers = vec![no(&requests[0]), yes(&requests[0]), yes(&requests[1])];
    let last = talk.run(user(answers)).await;
    assert_eq!(last.response().text(), "complete");
    assert_eq!(order.names(), ["second_write"]);
}

#[tokio::test]
async fn test_approval_batch_preserves_first_decision_across_partial_retries() {
    let order = Order::default();
    let (talk, requests) = two_writes(&order, "second_write").await;
    let partial = talk.run(no(&requests[1])).await;
    assert_eq!(order.names(), Vec::<String>::new());
    assert_eq!(names(&approvals(&partial)), ["first_write"]);
    talk.says("complete");
    let answers = user(vec![yes(&requests[0]), yes(&requests[1])]);
    let last = talk.run(answers).await;
    assert_eq!(last.response().text(), "complete");
    assert_eq!(order.names(), ["first_write"]);
}

/// A call that runs at once beside one that a person must approve.
fn safe_and_risky() -> (Tool, Tool) {
    (free("safe_read", "safe"), guarded("risky_write", "risky"))
}

fn both() -> [Content; 2] {
    [
        empty_call("call_safe", "safe_read"),
        empty_call("call_risky", "risky_write"),
    ]
}

#[tokio::test]
async fn test_mixed_batch_accepts_restored_tool_approval_state() {
    let (safe, risky) = safe_and_risky();
    let talk = Talk::plain([safe.clone(), risky.clone()]);
    // The empty state of a middleware, as the Python version writes it.
    let state = json!({
        "type": "tool_approval_state",
        "rules": [], "queued_approval_requests": [], "collected_approval_responses": [],
    });
    talk.session.set("tool_approval", state);
    talk.calls(both());
    let first = talk.run("read and write").await;
    let requests = approvals(&first);
    assert_eq!(names(&requests), ["risky_write"]);
    assert_eq!((safe.call_count(), risky.call_count()), (0, 0));
    talk.says("done");
    let last = talk.run(yes(&requests[0])).await;
    assert_eq!(last.response().text(), "done");
    assert_eq!((safe.call_count(), risky.call_count()), (1, 1));
}

#[tokio::test]
async fn test_hidden_mixed_batch_requests_do_not_replay_on_unrelated_turn() {
    let (safe, risky) = safe_and_risky();
    let talk = Talk::plain([safe.clone(), risky.clone()]);
    talk.calls(both());
    let first = talk.run("lookup and update").await;
    talk.says("unrelated");
    let other = talk.run("never mind, answer something else").await;
    assert_eq!(other.response().text(), "unrelated");
    assert_eq!((safe.call_count(), risky.call_count()), (0, 0));
    talk.says("done");
    let last = talk.run(yes(&approvals(&first)[0])).await;
    assert_eq!(last.response().text(), "done");
    assert_eq!((safe.call_count(), risky.call_count()), (1, 1));
}

#[tokio::test]
async fn test_hidden_mixed_batch_requests_replay_only_for_matching_visible_approval() {
    let tools = [
        free("safe_a", "safe-a"),
        free("safe_b", "safe-b"),
        guarded("risky_a", "risky-a"),
        guarded("risky_b", "risky-b"),
    ];
    let talk = Talk::plain(tools.clone());
    talk.calls([
        empty_call("call_safe_a", "safe_a"),
        empty_call("call_risky_a", "risky_a"),
    ]);
    let first = talk.run("batch a").await;
    assert_eq!(names(&approvals(&first)), ["risky_a"]);
    talk.calls([
        empty_call("call_safe_b", "safe_b"),
        empty_call("call_risky_b", "risky_b"),
    ]);
    let second = talk.run("batch b").await;
    talk.says("done");
    let last = talk.run(yes(&approvals(&second)[0])).await;
    assert_eq!(last.response().text(), "done");
    assert_eq!(tools.map(|tool| tool.call_count()), [0, 1, 0, 1]);
}
