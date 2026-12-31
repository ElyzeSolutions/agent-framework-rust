//! The caller does not want its task any more.

use agent_framework_core::types::Content;
use agent_framework_foundry_hosting::MemoryStateStores;
use agent_framework_testkit::{Act, ActingAgent, text_updates};
use serde_json::json;

use super::container;
use super::once::{Slow, paying};
use crate::support::sessions::until;
use crate::support::tools::{Executed, agent, call, careful, script};
use crate::support::{answer, beside, decide, on, request_ids, state, text};

const NOT_CANCELABLE: i64 = -32002;

#[tokio::test]
async fn a_canceled_question_takes_no_answer() {
    let (executed, stores) = (Executed::default(), MemoryStateStores::new());
    let first = vec![call("delete_file", "call-1", "/tmp/a")];
    let client = script([first, vec![Content::text("Hello.")]]);
    let caller = container(
        agent(&client, vec![careful("delete_file", &executed)]),
        &stores,
    );
    let task = caller.send(text("delete")).await;
    let ids = request_ids(&task);
    // Any container can cancel a task that nobody works on.
    let other = container(ActingAgent::saying("unused"), &stores);
    let canceled = other.cancel(&task).await;
    assert_eq!(state(&canceled), "TASK_STATE_CANCELED");
    assert_eq!(request_ids(&canceled), [] as [String; 0]);
    caller.refused(on(&task, decide(&ids, true))).await;
    // Neither does the question count in a new task of the conversation.
    let next = caller.send(beside(&task, text("hello"))).await;
    assert_eq!(state(&next), "TASK_STATE_COMPLETED");
    assert_eq!(executed.all().len(), 0);
}

#[tokio::test]
async fn a_cancel_in_a_tool_ends_the_task_and_saves_the_session() {
    let (slow, stores) = (Slow::new(), MemoryStateStores::new());
    let caller = container(agent(&paying(), vec![slow.tool()]), &stores);
    let task = caller.send(text("pay")).await;
    let reply = on(&task, decide(&request_ids(&task), true));
    caller.begin(reply.clone()).await;
    until(|| slow.started() == 1).await;
    let (one, two) = tokio::join!(caller.cancel(&task), caller.cancel(&task));
    assert_eq!(state(&one), "TASK_STATE_CANCELED");
    assert_eq!(state(&two), "TASK_STATE_CANCELED");
    assert_eq!(state(&caller.cancel(&task).await), "TASK_STATE_CANCELED");
    slow.go.add_permits(1);
    caller.refused(reply).await;
    let next = caller.send(beside(&task, text("hello"))).await;
    assert_ne!(state(&next), "TASK_STATE_INPUT_REQUIRED");
    assert_eq!(slow.started(), 1);
}

#[tokio::test]
async fn an_ended_task_stays_as_it_is() {
    let agent = ActingAgent::new(Act::Stream(text_updates("m1", &["done"])));
    let caller = container(agent, &MemoryStateStores::new());
    let task = caller.send(text("hello")).await;
    let id = json!({"id": task["id"]});
    let (code, _) = caller.error("CancelTask", id).await;
    assert_eq!(code, NOT_CANCELABLE);
    let stored = caller.get(&task).await;
    assert_eq!(state(&stored), "TASK_STATE_COMPLETED");
    assert_eq!(answer(&stored), ["done"]);
}

#[tokio::test]
async fn a_second_message_in_a_busy_conversation_makes_no_task() {
    let agent = ActingAgent::new(Act::Wait(text_updates("m1", &["partial"])));
    let caller = container(agent.clone(), &MemoryStateStores::new());
    let task = caller.begin(text("hello")).await;
    agent.until_open(1).await;
    let (_, reason) = caller.refused(beside(&task, text("more"))).await;
    assert!(reason.starts_with("Another request is currently operating"));
    let (_, reason) = caller.refused(on(&task, text("more"))).await;
    assert!(reason.contains("still running"), "{reason}");
    let listed = caller.result("ListTasks", json!({})).await;
    assert_eq!(listed["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(agent.requests().len(), 1);
    // What the person saw stays in the canceled task.
    let canceled = caller.cancel(&task).await;
    assert_eq!(answer(&canceled), ["partial"]);
    assert_eq!(agent.open_runs(), 0);
}
