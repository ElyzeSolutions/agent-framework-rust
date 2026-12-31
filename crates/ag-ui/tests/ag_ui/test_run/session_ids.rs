//! The id of the session and the id of the conversation at the model service.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, ConversationKeeper, MemorySnapshots, RequestFacts, RunInput,
};
use agent_framework_agent::ChatAgent;
use agent_framework_core::{ChatOptions, Session};
use agent_framework_testkit::FakeClient;

use crate::support::*;

fn hello(thread: Option<&str>) -> Value {
    let mut input = user("Hello");
    input["run_id"] = "run-1".into();
    if let Some(thread) = thread {
        input["thread_id"] = thread.into();
    }
    input
}

/// The session of the agent in a run of this request.
async fn session_of(
    options: AgUiOptions,
    input: &Value,
    context: RequestFacts,
) -> (Session, Value) {
    let stub = Stub::new(&json!([]));
    let agent = AgUiAgent::with_options(stub.clone(), options);
    let events = play_as(&agent, input, context).await;
    (stub.requests()[0].session.clone().unwrap(), events)
}

fn in_service_thread() -> AgUiOptions {
    AgUiOptions::new().conversation(ConversationKeeper::ServiceThread)
}

fn is_uuid(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

#[tokio::test]
async fn test_session_id_matches_thread_id() {
    let input = hello(Some("my-thread-123"));
    let (session, _) = session_of(AgUiOptions::new(), &input, RequestFacts::new()).await;
    assert_eq!(session.id(), "my-thread-123");
}

#[tokio::test]
async fn test_session_id_matches_camel_case_thread_id() {
    let mut input = hello(None);
    input["threadId"] = "camel-thread-456".into();
    let (session, _) = session_of(AgUiOptions::new(), &input, RequestFacts::new()).await;
    assert_eq!(session.id(), "camel-thread-456");
}

#[tokio::test]
async fn test_session_id_matches_thread_id_with_service_session() {
    let input = hello(Some("service-thread-789"));
    let (session, _) = session_of(in_service_thread(), &input, RequestFacts::new()).await;
    assert_eq!(session.id(), "service-thread-789");
    assert_eq!(session.service_id(), Some(json!("service-thread-789")));
}

#[tokio::test]
async fn test_scoped_session_id_preserves_service_session_id_thread_compatibility() {
    let options = in_service_thread().snapshots(MemorySnapshots::new());
    let input = hello(Some("service-thread-789"));
    let (session, events) = session_of(options, &input, RequestFacts::scoped("tenant-a")).await;

    assert_ne!(session.id(), "service-thread-789");
    assert_eq!(session.service_id(), Some(json!("service-thread-789")));
    assert_eq!(events[0]["threadId"], "service-thread-789");
    assert_eq!(last(&events)["threadId"], "service-thread-789");
}

#[tokio::test]
async fn test_scoped_session_id_supports_deprecated_legacy_mapping() {
    let options = AgUiOptions::new()
        .snapshots(MemorySnapshots::new())
        .thread_id_as_session_id(true);
    let input = hello(Some("legacy-thread"));
    let (session, _) = session_of(options, &input, RequestFacts::scoped("tenant-a")).await;
    assert_eq!(session.id(), "legacy-thread");
}

#[tokio::test]
async fn test_scoped_session_id_is_used_to_create_service_conversation() {
    let made = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&made);
    let options = AgUiOptions::new()
        .conversation(ConversationKeeper::Service)
        .snapshots(MemorySnapshots::new())
        .start_conversation(move |session| {
            log.lock().unwrap().push(session.id().to_owned());
            session.set_service_id(Some("provider-conversation".into()));
            Box::pin(async { Ok(()) })
        });
    let input = hello(Some("service-thread-789"));
    let (session, _) = session_of(options, &input, RequestFacts::scoped("tenant-a")).await;

    let made = made.lock().unwrap().clone();
    assert_eq!(made, [session.id()]);
    assert_ne!(session.id(), "service-thread-789");
    assert_eq!(session.service_id(), Some(json!("provider-conversation")));
}

#[tokio::test]
async fn test_session_id_generated_when_no_thread_id() {
    let (session, _) = session_of(AgUiOptions::new(), &hello(None), RequestFacts::new()).await;
    assert!(is_uuid(session.id()));
}

#[tokio::test]
async fn test_service_session_no_thread_id_generates_uuid() {
    let (session, _) = session_of(in_service_thread(), &hello(None), RequestFacts::new()).await;
    assert!(is_uuid(session.id()));
    assert_eq!(session.service_id(), None);
}

#[tokio::test]
async fn test_provider_owned_service_session_requires_snapshot_persistence() {
    let options = AgUiOptions::new().conversation(ConversationKeeper::Service);
    let agent = AgUiAgent::with_options(Stub::new(&json!([])), options);
    let (_, error) = try_play(&agent, &hello(Some("frontend-thread")), RequestFacts::new()).await;
    raises::<(), _>(Err(error.unwrap()), "requires snapshot persistence");
}

#[tokio::test]
async fn test_service_session_rejects_disabled_provider_storage() {
    let client = FakeClient::new([says("Hello")]);
    let agent = ChatAgent::builder(client.clone()).options(&ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    });
    let options = AgUiOptions::new()
        .conversation(ConversationKeeper::Service)
        .snapshots(MemorySnapshots::new());
    let agent = AgUiAgent::with_options(agent.build().unwrap(), options);
    let input = hello(Some("frontend-thread"));
    let (_, error) = try_play(&agent, &input, RequestFacts::scoped("test")).await;

    raises::<(), _>(Err(error.unwrap()), "requires provider storage");
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_request_state_cannot_assign_service_session_id() {
    for conversation in [ConversationKeeper::Client, ConversationKeeper::Service] {
        let options = AgUiOptions::new()
            .conversation(conversation)
            .snapshots(MemorySnapshots::new());
        let mut input = hello(Some("frontend-thread"));
        input["state"] = json!({"__ag_ui_provider_service_session_id": "victim-conversation"});
        let (session, _) = session_of(options, &input, RequestFacts::scoped("test")).await;
        assert_eq!(session.service_id(), None);
    }
}

#[tokio::test]
async fn test_client_a2ui_flag_without_backend_opt_in_does_not_import_optional_support() {
    let stub = Stub::new(&json!([]));
    let mut input: Value = hello(Some("thread-no-a2ui"));
    input["forwardedProps"] = json!({"injectA2UITool": true});
    let _: RunInput = run_input(&input);
    let events = play(&AgUiAgent::new(stub.clone()), &input).await;

    assert_eq!(last(&events)["type"], "RUN_FINISHED");
    assert_eq!(stub.tools(), Vec::<String>::new());
}
