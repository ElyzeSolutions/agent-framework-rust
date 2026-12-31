//! The session of a conversation behind a server.

use std::sync::Arc;

use agent_framework_a2a::server::{AgentExecutor as _, ExecutorContext};
use agent_framework_agent::SessionKey;
use agent_framework_core::types::{Error, ErrorKind};
use futures_util::StreamExt as _;

use super::*;
use crate::events::{context, events, states};
use crate::fake_agent::Act;
use crate::keeper::Keeper;

fn with(agent: &FakeAgent, keeper: &Keeper) -> A2AExecutorBuilder {
    builder(agent).sessions(Arc::new(keeper.clone()))
}

fn key(context_id: &str) -> SessionKey {
    let key = SessionKey::new(context_id).unwrap();
    key.with("agent", "Test Agent").unwrap()
}

#[tokio::test]
async fn handler_with_custom_session_store_uses_provided_session_store_async() {
    let (agent, keeper) = (FakeAgent::saying("Reply"), Keeper::default());
    for _ in 0..2 {
        message_of(with(&agent, &keeper), hello_in("ctx"), false).await;
    }
    assert_eq!(*keeper.loaded.lock().unwrap(), [key("ctx"), key("ctx")]);
    assert_eq!(*keeper.saved.lock().unwrap(), [key("ctx"), key("ctx")]);
    // The second run got the session of the first one.
    let session = agent.requests()[1].session.clone().unwrap();
    assert_eq!(session.get::<u64>("runs").unwrap(), Some(2));
}

#[tokio::test]
async fn execute_async_streaming_saves_session_after_processing_async() {
    let (agent, keeper) = (FakeAgent::streaming(chunks()), Keeper::default());
    let context = ExecutorContext {
        stored_task: None,
        ..context("Hello")
    };
    let executor = with(&agent, &keeper).stream(true).build().unwrap();
    let mut events = executor.execute(context);
    let mut last = None;
    while let Some(event) = in_time(events.next()).await {
        last = Some((event.unwrap(), keeper.saved.lock().unwrap().len()));
    }
    // The caller hears of the end when the session is safe.
    let Some((StreamResponse::StatusUpdate(end), 1)) = last else {
        panic!("{last:?}");
    };
    assert_eq!(end.status.state, TaskState::Completed);
}

#[tokio::test]
async fn execute_async_streaming_when_no_updates_enqueues_empty_message_and_saves_session_async() {
    let (agent, keeper) = (FakeAgent::streaming(Vec::new()), Keeper::default());
    let message = message_of(with(&agent, &keeper), hello_in("ctx"), true).await;
    assert_eq!(message.parts.len(), 0);
    assert_eq!(*keeper.saved.lock().unwrap(), [key("ctx")]);
}

#[tokio::test]
async fn execute_async_non_streaming_when_run_succeeds_and_save_fails_propagates_save_failure_async()
 {
    let (agent, keeper) = (FakeAgent::saying("Reply"), Keeper::full());
    let server = server(with(&agent, &keeper).tell_errors(), Answers::Messages);
    let error = try_send(&server, hello(), false).await.unwrap_err();
    assert_eq!(error.message, "Session save failed");
}

/// The agent fails, and so does the store. The caller hears of the first error.
async fn agent_wins(is_streamed: bool) {
    let agent = FakeAgent::failing(Error::new(ErrorKind::Agent, "Agent failed"));
    let keeper = Keeper::full();
    let server = server(with(&agent, &keeper).tell_errors(), Answers::Messages);
    let error = try_send(&server, hello_in("ctx"), is_streamed).await;
    assert_eq!(error.unwrap_err().message, "Agent failed");
    assert_eq!(*keeper.saved.lock().unwrap(), [key("ctx")]);
}

#[tokio::test]
async fn execute_async_non_streaming_when_run_streaming_async_throws_saves_session_with_uncancelled_token_async()
 {
    agent_wins(false).await;
}

#[tokio::test]
async fn execute_async_streaming_when_run_streaming_async_throws_saves_session_with_uncancelled_token_async()
 {
    agent_wins(true).await;
}

/// The end of a task that is there already.
async fn end_after(kind: ErrorKind) -> TaskState {
    let agent = FakeAgent::failing(Error::new(kind, "Agent failed"));
    let keeper = Keeper::full();
    let executor = with(&agent, &keeper).build().unwrap();
    let events = events(&executor, context("Go on")).await;
    assert_eq!(*keeper.saved.lock().unwrap(), [key("ctx-123")]);
    states(&events).pop().unwrap()
}

#[tokio::test]
async fn execute_async_on_continuation_when_run_async_throws_saves_session_with_uncancelled_token_async()
 {
    assert_eq!(end_after(ErrorKind::Agent).await, TaskState::Failed);
}

#[tokio::test]
async fn execute_async_on_continuation_when_operation_cancelled_does_not_emit_failed_async() {
    assert_eq!(end_after(ErrorKind::Cancelled).await, TaskState::Canceled);
}

/// The caller goes away. The session is saved all the same.
async fn leaves(context: ExecutorContext, is_streamed: bool) {
    let (agent, keeper) = (FakeAgent::new(Act::Wait), Keeper::default());
    let executor = with(&agent, &keeper).stream(is_streamed).build().unwrap();
    let events = executor.execute(context);
    agent.until_waiting(1).await;
    drop(events);
    agent.until_waiting(0).await;
    assert!(agent.requests()[0].stop.is_stopped());
    assert_eq!(keeper.saves().await, 1);
}

#[tokio::test]
async fn execute_async_streaming_saves_session_with_uncancelled_token_async() {
    let new = ExecutorContext {
        stored_task: None,
        ..context("Hello")
    };
    leaves(new, true).await;
}

#[tokio::test]
async fn execute_async_on_continuation_saves_session_with_uncancelled_token_async() {
    leaves(context("Go on"), false).await;
}

#[tokio::test]
async fn execute_async_non_streaming_saves_session_with_uncancelled_token_async() {
    let (agent, keeper) = (FakeAgent::new(Act::Wait), Keeper::default());
    let server = server(with(&agent, &keeper), Answers::Messages);
    let params = ServiceParams::new();
    let call = server.send_message(&params, hello());
    tokio::select! {
        answer = call => panic!("an answer: {answer:?}"),
        () = agent.until_waiting(1) => {}
    }
    assert_eq!(keeper.saves().await, 1);
}

#[tokio::test]
async fn execute_async_streaming_cancellation_token_is_propagated_to_run_streaming_async() {
    let agent = FakeAgent::new(Act::Wait);
    let executor = builder(&agent).stream(true).build().unwrap();
    let mut stream = executor.execute(context("Hello"));
    agent.until_waiting(1).await;
    let stop = agent.requests()[0].stop.clone();
    assert!(!stop.is_stopped());
    let canceled = executor.cancel(context("Hello")).next().await;
    canceled.unwrap().unwrap();
    assert!(stop.is_stopped());
    let mut end = None;
    while let Some(event) = in_time(stream.next()).await {
        end = Some(event.unwrap());
    }
    let Some(StreamResponse::StatusUpdate(end)) = end else {
        panic!("{end:?}");
    };
    assert_eq!(end.status.state, TaskState::Canceled);
}

#[tokio::test]
async fn execute_async_with_isolation_key_provider_scopes_session_key_to_agent_and_caller_async() {
    let (agent, keeper) = (FakeAgent::saying("Done!"), Keeper::default());
    let executor = with(&agent, &keeper).build().unwrap();
    let server = A2AServer::builder(executor).isolate_by(|_| Ok("alice".to_owned()));
    let server = server.build();
    try_send(&server, hello_in("ctx-iso"), false).await.unwrap();
    let expected = key("ctx-iso").with("caller", "alice").unwrap();
    assert_eq!(
        *keeper.loaded.lock().unwrap(),
        std::slice::from_ref(&expected)
    );
    assert_eq!(*keeper.saved.lock().unwrap(), [expected]);
}
