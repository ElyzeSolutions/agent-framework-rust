//! Ids that the client did not give.

use agent_framework_agent::AgentClient;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatClient as _, ChatRequest, Delivery, Session};
use agent_framework_engine::LOCAL_HISTORY_CONVERSATION;
use agent_framework_testkit::{FakeClient, in_time, say};

use super::{OWN, agent_of, ask, bound, saying, try_whole};
use crate::support::{in_conversation, session_of};

/// The refusal of a request. Nothing may start.
async fn refused(client: &AgentClient, request: ChatRequest) -> String {
    let error = in_time(client.respond(request).finish()).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    error.to_string()
}

#[test]
fn as_i_chat_client_with_blank_conversation_id_throws_argument_exception() {
    for id in ["", "   "] {
        let client = AgentClient::new(saying("ok")).with_conversation(Session::new(), id);
        assert_eq!(client.err().unwrap().kind(), ErrorKind::InvalidValue);
    }
}

#[test]
fn as_i_chat_client_with_reserved_conversation_id_throws_argument_exception() {
    let client = AgentClient::new(saying("ok"));
    let client = client.with_conversation(Session::new(), LOCAL_HISTORY_CONVERSATION);
    assert_eq!(client.err().unwrap().kind(), ErrorKind::InvalidValue);
}

#[tokio::test]
async fn get_response_async_with_echoed_service_conversation_id_throws_invalid_operation_exception_async()
 {
    let (agent, id) = (saying("ok"), "known-service-conversation");
    let client = AgentClient::new(agent.clone()).with_conversation(session_of(id), OWN);
    refused(&client.unwrap(), ask("Hi", Some(id))).await;
    assert!(agent.requests().is_empty());
}

async fn foreign(delivery: Delivery) {
    let agent = saying("ok");
    let request = ask("Hi", Some("someone-elses-conversation"));
    let text = refused(&bound(&agent), request.with_delivery(delivery)).await;
    assert!(text.contains("someone-elses-conversation"), "{text}");
    assert!(text.contains("Session::set_service_id"), "{text}");
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn get_response_async_with_foreign_conversation_id_throws_invalid_operation_exception_async()
{
    foreign(Delivery::Whole).await;
}

#[tokio::test]
async fn get_streaming_response_async_with_foreign_conversation_id_throws_synchronously() {
    foreign(Delivery::Streamed).await;
}

#[tokio::test]
async fn get_response_async_with_reserved_conversation_id_in_options_throws_invalid_operation_exception_async()
 {
    let agent = saying("ok");
    refused(&bound(&agent), ask("Hi", Some(LOCAL_HISTORY_CONVERSATION))).await;
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn get_response_async_with_foreign_conversation_id_does_not_disclose_accepted_ids_async() {
    let client = AgentClient::new(saying("ok"));
    let session = session_of("secret-service-conversation");
    let client = client.with_conversation(session, "secret-adapter-conversation");
    let text = refused(&client.unwrap(), ask("Hi", Some("probe"))).await;
    assert!(text.contains("probe"), "{text}");
    assert!(!text.contains("secret"), "{text}");
}

async fn without_session(delivery: Delivery) {
    let agent = saying("ok");
    let request = ask("Hi", Some("caller-conversation")).with_delivery(delivery);
    let text = refused(&AgentClient::new(agent.clone()), request).await;
    for part in [
        "not bound to a session",
        "caller-conversation",
        "with_session",
        "Session::set_service_id",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn get_response_async_without_session_and_conversation_id_throws_invalid_operation_exception_async()
 {
    without_session(Delivery::Whole).await;
}

#[tokio::test]
async fn get_streaming_response_async_without_session_and_conversation_id_throws_synchronously() {
    without_session(Delivery::Streamed).await;
}

#[tokio::test]
async fn get_response_async_without_session_over_service_managed_chat_client_agent_and_conversation_id_throws_before_running_async()
 {
    let model = FakeClient::new([in_conversation("svc", "first"), say("second")]);
    let client = agent_of(&model).as_client();
    // The id is a real one: the service gave it in the first turn.
    try_whole(&client, ask("Hi", None)).await.unwrap();
    refused(&client, ask("Hi", Some("svc"))).await;
    assert_eq!(model.calls(), 1);
}
