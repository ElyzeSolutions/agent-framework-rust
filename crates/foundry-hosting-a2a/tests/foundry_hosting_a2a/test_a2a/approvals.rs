//! A task that waits for a person.

use std::sync::Arc;

use crate::support::sessions::Sessions;
use crate::support::stores::Recording;
use crate::support::tools::{Executed, agent, call, careful, script};
use crate::support::{Caller, beside, decide, host, on, request_ids, state, status_text, text};
use agent_framework_core::types::Content;
use agent_framework_foundry_hosting_a2a::A2AHost;

fn approval_script() -> Vec<Vec<Content>> {
    vec![
        vec![call("delete_file", "c1", "x")],
        vec![Content::text("done")],
    ]
}

fn approval_host(script: Vec<Vec<Content>>, executed: &Executed) -> A2AHost {
    let tools = vec![careful("delete_file", executed)];
    host(agent(&self::script(script), tools)).sessions(Arc::new(Sessions::default()))
}

#[tokio::test]
async fn test_approval_pauses_the_task_and_only_a_complete_decision_resumes_it() {
    let executed = Executed::default();
    let caller = Caller::local(approval_host(approval_script(), &executed));
    let task = caller.send(text("delete x")).await;
    assert_eq!(state(&task), "TASK_STATE_INPUT_REQUIRED");
    let ids = request_ids(&task);
    assert_eq!(ids.len(), 1);
    let rejected = caller.send(on(&task, text("yes"))).await;
    assert_eq!(state(&rejected), "TASK_STATE_INPUT_REQUIRED");
    assert_eq!(request_ids(&rejected), ids);
    let notice = status_text(&rejected);
    assert!(
        notice.contains("waiting for approval decisions"),
        "{notice}"
    );
    assert_eq!(executed.all().len(), 0);
    let resumed = caller.send(on(&task, decide(&ids, true))).await;
    assert_eq!(state(&resumed), "TASK_STATE_COMPLETED");
    assert_eq!(executed.all(), ["delete_file:x"]);
}

/// The process keeps nothing about a task that waits. So the store knows the conversation when the caller does not say it.
#[tokio::test]
async fn test_task_id_only_approval_resumes_after_sdk_eviction() {
    let executed = Executed::default();
    let caller = Caller::local(approval_host(approval_script(), &executed));
    let task = caller.send(text("delete x")).await;
    let mut reply = decide(&request_ids(&task), true);
    reply["taskId"] = task["id"].clone();
    let resumed = caller.send(reply).await;
    assert_eq!(state(&resumed), "TASK_STATE_COMPLETED");
    assert_eq!(resumed["id"], task["id"]);
    assert_eq!(resumed["contextId"], task["contextId"]);
    assert_eq!(executed.all(), ["delete_file:x"]);
}

#[tokio::test]
async fn test_foundry_task_store_uses_the_current_call_id_for_retained_tasks() {
    let (executed, store) = (Executed::default(), Recording::default());
    let host = approval_host(approval_script(), &executed).state(Arc::new(store.clone()));
    let caller = Caller::local(host);
    let task = caller.with_call("call-a").send(text("delete x")).await;
    let reply = on(&task, decide(&request_ids(&task), true));
    let resumed = caller.with_call("call-b").send(reply).await;
    assert_eq!(state(&resumed), "TASK_STATE_COMPLETED");
    assert!(store.has("put", "call-a"));
    assert!(store.has("get", "call-b"));
    assert!(store.has("put", "call-b"));
    // No operation has no call or a made one.
    let calls = store.of_tasks().into_iter().map(|(_, call)| call.unwrap());
    let calls: Vec<String> = calls.collect();
    let first_of_b = calls.iter().position(|call| call == "call-b").unwrap();
    assert!(calls[..first_of_b].iter().all(|call| call == "call-a"));
    assert!(calls[first_of_b..].iter().all(|call| call == "call-b"));
}

#[tokio::test]
async fn test_unknown_approval_id_keeps_the_task_waiting_without_running_the_tool() {
    let executed = Executed::default();
    let caller = Caller::local(approval_host(approval_script(), &executed));
    let task = caller.send(text("delete x")).await;
    let waiting = caller.send(on(&task, decide(&["apr_unknown"], true))).await;
    assert_eq!(state(&waiting), "TASK_STATE_INPUT_REQUIRED");
    assert_eq!(request_ids(&waiting), request_ids(&task));
    assert_eq!(executed.all().len(), 0);
}

#[tokio::test]
async fn test_later_task_supersedes_an_earlier_task_approvals() {
    let asks = vec![call("delete_file", "c2", "y")];
    for (second_turn, second_state) in [
        (asks, "TASK_STATE_INPUT_REQUIRED"),
        (vec![Content::text("never mind")], "TASK_STATE_COMPLETED"),
    ] {
        let executed = Executed::default();
        let first_turn = vec![call("delete_file", "c1", "x")];
        let script = vec![first_turn, second_turn, vec![Content::text("done")]];
        let caller = Caller::local(approval_host(script, &executed));
        let first = caller.send(text("delete x")).await;
        let second = caller.send(beside(&first, text("something else"))).await;
        assert_eq!(state(&second), second_state);
        let stale = on(&first, decide(&request_ids(&first), true));
        let (_, reason) = caller.refused(stale).await;
        assert!(reason.contains("superseded"), "{reason}");
        assert_eq!(executed.all().len(), 0);
        // The refused answer ends the old task, and the new one does not change.
        assert_eq!(caller.get(&second).await["status"], second["status"]);
        assert_ne!(state(&caller.get(&first).await), "TASK_STATE_WORKING");
    }
}
