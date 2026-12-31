//! A program chooses which messages a history keeps and gives.

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::types::{ChatResponse, Content, Message, Role};
use agent_framework_core::{AgentExt as _, History, MessageFilter, Session};
use agent_framework_testkit::{FakeClient, in_time, say};

use crate::noted::{stored, texts};

fn only(role: Role) -> MessageFilter {
    MessageFilter::keep(move |message| message.role == role)
}

#[tokio::test]
async fn invoked_core_async_uses_custom_store_input_filter_async() {
    let input = vec![Message::user("User msg"), Message::system("System msg")];
    let answer = vec![
        Message::assistant("Response"),
        Message::tool(vec![Content::text("Tool response")]),
    ];
    let client = FakeClient::new([ChatResponse::new(answer)]);
    let agent = ChatAgent::builder(client.clone()).provider(History {
        filter_input: Some(only(Role::SYSTEM)),
        filter_answers: Some(only(Role::ASSISTANT)),
        ..History::new(SessionHistory::new())
    });
    let session = Session::new();
    let run = agent.build().unwrap();
    let response = in_time(run.run(input).session(&session)).await.unwrap();
    assert_eq!(stored(&session).await, ["System msg", "Response"]);
    // The model and the caller still get everything.
    let sent = texts(client.requests()[0].messages.visible());
    assert_eq!(sent, ["User msg", "System msg"]);
    assert_eq!(response.messages.len(), 2);
}

/// The texts that the model gets from an agent with this history, after these messages.
async fn sent(history: History, known: &[Message]) -> Vec<String> {
    let session = Session::new();
    history.store.save(&session, known).await.unwrap();
    let client = FakeClient::new([say("answer")]);
    let agent = ChatAgent::builder(client.clone()).provider(history);
    let agent = agent.build().unwrap();
    in_time(agent.run("Hello").session(&session)).await.unwrap();
    // A filter for the model takes nothing out of the store.
    assert_eq!(stored(&session).await.len(), known.len() + 2);
    texts(client.requests()[0].messages.visible())
}

#[tokio::test]
async fn invoking_core_async_applies_provide_output_filter_when_provided_async() {
    let known = [
        Message::user("User msg"),
        Message::system("System msg"),
        Message::assistant("Assistant msg"),
    ];
    let history = History {
        filter_loaded: Some(only(Role::USER)),
        ..History::new(SessionHistory::new())
    };
    assert_eq!(sent(history, &known).await, ["User msg", "Hello"]);
}

#[tokio::test]
async fn invoking_core_async_returns_empty_history_by_default_async() {
    let history = History::new(SessionHistory::new());
    assert_eq!(sent(history, &[]).await, ["Hello"]);
}
