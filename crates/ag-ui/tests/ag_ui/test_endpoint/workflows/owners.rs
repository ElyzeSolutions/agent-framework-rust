//! A question belongs to the thread and to the scope in which the workflow asked it.

use std::sync::Arc;

use agent_framework_ag_ui::{AgUiWorkflow, Endpoint, MemorySnapshots, SnapshotStore as _};
use agent_framework_core::types::{Content, Message, Role};

use super::{by_tenant, choose, flight_app, has_booked, is_not_found, reported};
use crate::support::workflow::flights;
use crate::support::*;

/// An endpoint on which `victim-thread` waits for an answer.
async fn paused() -> Endpoint {
    let endpoint = flight_app();
    no_error(&ask_endpoint(&endpoint, &user_in("victim-thread", "Book me a flight")).await);
    endpoint
}

/// These answers, from a thread or from a client that names none.
fn resume(thread: Option<&Value>, answer: &Value) -> Value {
    let mut input = json!({"messages": [], "resume": [answer]});
    if let Some(thread) = thread {
        input["threadId"] = thread.clone();
    }
    input
}

fn of(tenant: &str, input: &Value) -> Value {
    joined(&[input.clone(), json!({"forwardedProps": {"tenant": tenant}})])
}

fn attacker(answer: &Value) -> Value {
    resume(Some(&json!("attacker-thread")), answer)
}

fn victim() -> Value {
    resume(Some(&json!("victim-thread")), &choose("United"))
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_rejects_resume_from_different_thread() {
    let endpoint = paused().await;
    is_not_found(&ask_endpoint(&endpoint, &attacker(&choose("KLM"))).await);
    has_booked(&ask_endpoint(&endpoint, &victim()).await, "United");
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_rejects_replay_from_different_thread() {
    let endpoint = paused().await;
    let look = json!({"threadId": "attacker-thread", "messages": []});
    is_not_found(&ask_endpoint(&endpoint, &look).await);
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_rejects_resume_from_different_scope() {
    let endpoint = by_tenant(AgUiWorkflow::new(flights()));
    let first = of("tenant-a", &user_in("shared-thread", "Book me a flight"));
    no_error(&ask_endpoint(&endpoint, &first).await);
    let other = resume(Some(&json!("shared-thread")), &choose("KLM"));
    is_not_found(&ask_endpoint(&endpoint, &of("tenant-b", &other)).await);
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_stale_snapshot_does_not_replace_live_owner() {
    let store = Arc::new(MemorySnapshots::new());
    let source =
        AgUiWorkflow::new(flights()).shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
    let endpoint = by_tenant(source);
    let thread = json!("shared-thread");
    let first = user_in("shared-thread", "Book me a flight");
    no_error(&ask_endpoint(&endpoint, &of("tenant-a", &first)).await);
    let key = thread_key("tenant-a", "shared-thread");
    let stale = store.load(&key).await.unwrap().expect("a snapshot");
    let cancelled = resume(Some(&thread), &cancel("flight-choice"));
    no_error(&ask_endpoint(&endpoint, &of("tenant-a", &cancelled)).await);
    let second = user_in("shared-thread", "Book another flight");
    no_error(&ask_endpoint(&endpoint, &of("tenant-b", &second)).await);

    store.save(&key, stale).await.unwrap();
    let late = resume(Some(&thread), &choose("KLM"));
    is_not_found(&ask_endpoint(&endpoint, &of("tenant-a", &late)).await);
    let live = resume(Some(&thread), &choose("United"));
    let events = ask_endpoint(&endpoint, &of("tenant-b", &live)).await;
    has_booked(&events, "United");
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_rejects_cancellation_from_different_thread() {
    let endpoint = paused().await;
    is_not_found(&ask_endpoint(&endpoint, &attacker(&cancel("flight-choice"))).await);
    has_booked(&ask_endpoint(&endpoint, &victim()).await, "United");
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_omitted_thread_binds_interrupt_to_reported_thread() {
    let endpoint = flight_app();
    let thread = reported(&ask_endpoint(&endpoint, &user("Book me a flight")).await);
    for rejected in [
        resume(None, &choose("KLM")),
        resume(Some(&json!("other-thread")), &choose("KLM")),
        json!({"runId": "run-observe", "messages": []}),
    ] {
        is_not_found(&ask_endpoint(&endpoint, &rejected).await);
    }
    let events = ask_endpoint(&endpoint, &resume(Some(&thread), &choose("United"))).await;
    assert_eq!(reported(&events), thread);
    has_booked(&events, "United");
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_omitted_thread_rejects_cancellation_from_other_omitted_thread()
 {
    let endpoint = flight_app();
    let thread = reported(&ask_endpoint(&endpoint, &user("Book me a flight")).await);
    let cancelled = resume(None, &cancel("flight-choice"));
    is_not_found(&ask_endpoint(&endpoint, &cancelled).await);
    let events = ask_endpoint(&endpoint, &resume(Some(&thread), &choose("United"))).await;
    has_booked(&events, "United");
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_omitted_thread_rejects_resume_from_different_scope() {
    let endpoint = by_tenant(AgUiWorkflow::new(flights()));
    let first = of("tenant-a", &user("Book me a flight"));
    let thread = reported(&ask_endpoint(&endpoint, &first).await);
    for thread in [None, Some(&thread)] {
        let other = of("tenant-b", &resume(thread, &choose("KLM")));
        is_not_found(&ask_endpoint(&endpoint, &other).await);
    }
    let own = of("tenant-a", &resume(Some(&thread), &choose("United")));
    has_booked(&ask_endpoint(&endpoint, &own).await, "United");
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_remains_owned_after_client_disconnect() {
    let endpoint = flight_app();
    let first = user_in("victim-thread", "Book me a flight");
    send_until(&endpoint, &first, "TOOL_CALL_END").await;
    is_not_found(&ask_endpoint(&endpoint, &attacker(&choose("KLM"))).await);
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_rejects_unowned_pending_interrupt() {
    let workflow = flights();
    let words = vec![Content::text("Book me a flight")];
    let message = vec![Message::new(Role::USER, words)];
    workflow.run(message).await.unwrap();
    let endpoint = endpoint(AgUiWorkflow::new(workflow));
    is_not_found(&ask_endpoint(&endpoint, &attacker(&choose("KLM"))).await);
}
