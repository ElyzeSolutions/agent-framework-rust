//! Conversations that the model service keeps.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, ErrorKind, FinishReason, JsonMap, Message,
};
use agent_framework_core::{AgentExt, Session, Tool, keys};
use agent_framework_testkit::{FakeClient, in_time, say, update};
use futures_util::StreamExt;
use serde_json::json;

fn agent(client: &FakeClient) -> ChatAgent {
    ChatAgent::builder(client.clone()).build().unwrap()
}

/// A session that continues a conversation of the service.
fn session(id: &str) -> Session {
    let session = Session::new();
    session.set_service_id(Some(id.into()));
    session
}

fn with_conversation(id: &str) -> ChatResponse {
    ChatResponse {
        conversation_id: Some(id.to_owned()),
        ..say("test response")
    }
}

fn parts(texts: &[&str], response: &str, conversation: Option<&str>) -> Vec<ChatResponseUpdate> {
    let part = |text: &&str| ChatResponseUpdate {
        response_id: Some(response.to_owned()),
        conversation_id: conversation.map(str::to_owned),
        ..update(vec![Content::text(*text)])
    };
    let mut parts: Vec<_> = texts.iter().map(part).collect();
    parts.last_mut().unwrap().finish_reason = Some(FinishReason::STOP);
    parts
}

#[tokio::test]
async fn test_chat_client_agent_run_with_session() {
    let client = FakeClient::new([with_conversation("123")]);
    let tool: JsonMap = serde_json::from_value(json!({"type": "code_interpreter"})).unwrap();
    let agent = ChatAgent::builder(client.clone()).tools(Tool::service(tool));
    let session = session("123");
    let answer = in_time(agent.build().unwrap().run("Hello").session(&session)).await;
    assert_eq!(answer.unwrap().text(), "test response");
    assert_eq!(session.service_id(), Some("123".into()));
    let options = &client.requests()[0].options;
    assert_eq!(options.conversation_id.as_deref(), Some("123"));
}

#[tokio::test]
async fn test_chat_client_agent_updates_existing_session_id_non_streaming() {
    let client = FakeClient::new([with_conversation("resp_new_123")]);
    let session = session("resp_old_123");
    in_time(agent(&client).run("Hello").session(&session))
        .await
        .unwrap();
    assert_eq!(session.service_id(), Some("resp_new_123".into()));
}

#[tokio::test]
async fn test_chat_client_agent_update_session_id_streaming_uses_conversation_id() {
    let texts = ["stream part 1", " stream part 2"];
    let client = FakeClient::new([parts(&texts, "resp_stream_123", Some("conv_stream_456"))]);
    let session = Session::new();
    let answer = agent(&client).run("Hello").session(&session).stream();
    let answer = in_time(answer.finish()).await.unwrap();
    assert_eq!(answer.text(), "stream part 1 stream part 2");
    assert_eq!(session.service_id(), Some("conv_stream_456".into()));
}

#[tokio::test]
async fn test_chat_client_agent_updates_existing_session_id_streaming() {
    let texts = ["stream part 1", " stream part 2"];
    let client = FakeClient::new([parts(&texts, "resp_stream_123", Some("resp_new_456"))]);
    let session = session("resp_old_456");
    let answer = agent(&client).run("Hello").session(&session).stream();
    in_time(answer.finish()).await.unwrap();
    assert_eq!(session.service_id(), Some("resp_new_456".into()));
}

#[tokio::test]
async fn test_chat_client_agent_update_session_id_streaming_does_not_use_response_id() {
    let text = "stream response without conversation id";
    let client = FakeClient::new([parts(&[text], "resp_only_123", None)]);
    let session = Session::new();
    let answer = agent(&client).run("Hello").session(&session).stream();
    assert_eq!(in_time(answer.finish()).await.unwrap().text(), text);
    assert_eq!(session.service_id(), None);
}

#[tokio::test]
async fn test_chat_client_agent_streaming_session_id_set_without_get_final_response() {
    let client = FakeClient::new([parts(&["part 1", " part 2"], "resp_123", Some("resp_123"))]);
    let session = Session::new();
    let mut stream = agent(&client).run("Hello").session(&session).stream();
    while let Some(update) = in_time(stream.next()).await {
        update.unwrap();
    }
    assert_eq!(session.service_id(), Some("resp_123".into()));
}

#[tokio::test]
async fn test_chat_client_agent_streaming_session_history_saved_without_get_final_response() {
    let client = FakeClient::new([parts(&["Hello Alice!"], "resp_1", None)]);
    let session = Session::new();
    let mut stream = agent(&client)
        .run("My name is Alice")
        .session(&session)
        .stream();
    while let Some(update) = in_time(stream.next()).await {
        update.unwrap();
    }
    assert_eq!(stored(&session), ["My name is Alice", "Hello Alice!"]);
}

#[tokio::test]
async fn test_chat_client_agent_update_session_messages() {
    let client = FakeClient::new([say("test response")]);
    let session = Session::new();
    let answer = in_time(agent(&client).run("Hello").session(&session)).await;
    assert_eq!(answer.unwrap().text(), "test response");
    assert_eq!(session.service_id(), None);
    assert_eq!(stored(&session), ["Hello", "test response"]);
}

/// The texts of the history that the session keeps.
fn stored(session: &Session) -> Vec<String> {
    let state = session.state().unwrap();
    let messages = state[keys::HISTORY]["messages"].clone();
    let messages: Vec<Message> = serde_json::from_value(messages).unwrap();
    messages.iter().map(Message::text).collect()
}

#[test]
fn test_chat_client_agent_update_session_conversation_id_missing() {
    assert_eq!(session("123").service_id(), Some("123".into()));
}

#[test]
fn test_agent_create_session() {
    assert_eq!(Session::new().state().unwrap(), JsonMap::new());
}

#[test]
fn test_agent_get_session_with_service_session_id() {
    let session = session("test-thread-123");
    assert_eq!(session.service_id(), Some("test-thread-123".into()));
}

#[test]
fn test_agent_get_session_with_structured_service_session_id() {
    let id = json!({"context_id": "ctx-123", "task_id": "task-456", "task_state": "working"});
    let session = Session::new();
    session.set_service_id(Some(id.clone()));
    assert_eq!(session.service_id(), Some(id));
}

#[tokio::test]
async fn test_agent_run_rejects_structured_service_session_id_for_generic_chat_clients() {
    let client = FakeClient::default();
    let session = Session::new();
    session.set_service_id(Some(json!({"context_id": "ctx-123"})));
    let answer = in_time(agent(&client).run("Hello").session(&session)).await;
    let error = answer.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert!(
        error
            .message()
            .contains("expects a string service_session_id")
    );
    assert_eq!(client.calls(), 0);
}

#[test]
fn test_agent_session_from_dict() {
    let saved = json!({"type": "session", "session_id": "test-session", "service_session_id": null, "state": {}});
    let session: Session = serde_json::from_value(saved).unwrap();
    assert_eq!(session.id(), "test-session");
}
