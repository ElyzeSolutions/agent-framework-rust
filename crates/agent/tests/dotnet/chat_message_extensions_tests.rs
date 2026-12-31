//! `ChatMessageExtensionsTests`: where a message comes from.
//!
//! .NET reads it from a mark on the message. In Rust each message of a run has its [`Origin`], and nobody can set it from outside: the mark
//! in the saved JSON (`_attribution`) is only a note.

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::transcript::Origin;
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt as _, History, HistoryStore as _, Session};
use agent_framework_testkit::{FakeClient, in_time, say};
use serde_json::{Value, json};

use crate::noted::{Fact, stored};

const MARK: &str = "_attribution";

/// The origins of all messages of a request with a history, a provider and this input.
async fn origins(input: Message) -> Vec<Origin> {
    let session = Session::new();
    let old = [Message::user("old")];
    SessionHistory::new().save(&session, &old).await.unwrap();
    let client = FakeClient::new([say("answer")]);
    let agent = ChatAgent::builder(client.clone())
        .provider(History::new(SessionHistory::new()))
        .provider(Fact("a fact"));
    let agent = agent.build().unwrap();
    in_time(agent.run(input).session(&session)).await.unwrap();
    // It is a new message for the history too, so it is saved.
    assert_eq!(stored(&session).await[1], "Hello");
    let requests = client.requests();
    let entries = requests[0].messages.entries().iter();
    entries.map(|entry| entry.origin.clone()).collect()
}

/// A message of the caller is input, whatever its properties say.
async fn assert_input(input: Message) {
    assert_eq!(origins(input).await.pop(), Some(Origin::Input));
}

fn hello() -> Message {
    Message::user("Hello")
}

#[tokio::test]
async fn get_agent_request_message_source_type_with_no_additional_properties_returns_external() {
    assert_input(hello()).await;
}

#[tokio::test]
async fn get_agent_request_message_source_type_with_null_additional_properties_returns_external() {
    let json = json!({"role": "user", "contents": [{"type": "text", "text": "Hello"}]});
    assert_input(serde_json::from_value(json).unwrap()).await;
}

#[tokio::test]
async fn get_agent_request_message_source_type_with_empty_additional_properties_returns_external() {
    let json = json!({
        "role": "user",
        "contents": [{"type": "text", "text": "Hello"}],
        "additional_properties": {},
    });
    assert_input(serde_json::from_value(json).unwrap()).await;
}

/// The caller names itself as the source.
#[tokio::test]
async fn get_agent_request_message_source_type_with_external_source_type_returns_external() {
    assert_input(hello().with_property(MARK, json!({"source_id": "TestSourceId"}))).await;
}

#[tokio::test]
async fn get_agent_request_message_source_type_with_ai_context_provider_source_type_returns_ai_context_provider()
 {
    assert_eq!(origins(hello()).await[1], Origin::Context("fact".into()));
}

#[tokio::test]
async fn get_agent_request_message_source_type_with_chat_history_source_type_returns_chat_history()
{
    let history = Origin::History("in_memory".into());
    assert_eq!(origins(hello()).await[0], history);
}

/// The id of a provider is the source that a program can name itself. The message has it in its mark too.
#[tokio::test]
async fn get_agent_request_message_source_type_with_custom_source_type_returns_custom_source_type()
{
    let client = FakeClient::new([say("answer")]);
    let agent = ChatAgent::builder(client.clone()).provider(Fact("a fact"));
    in_time(agent.build().unwrap().run("Hello")).await.unwrap();
    let requests = client.requests();
    let entry = &requests[0].messages.entries()[0];
    assert_eq!(entry.origin, Origin::Context("fact".into()));
    let mark = &entry.message.additional_properties[MARK];
    assert_eq!(mark, &json!({"source_id": "fact"}));
}

/// The caller cannot give a message the origin of a history, or take it away.
#[tokio::test]
async fn get_agent_request_message_source_type_with_multiple_properties_returns_correct_source_type()
 {
    let input = hello()
        .with_property("OtherProperty", "SomeValue")
        .with_property(MARK, json!({"source_id": "in_memory"}))
        .with_property("AnotherProperty", 123);
    let history = Origin::History("in_memory".into());
    let expected = [history, Origin::Context("fact".into()), Origin::Input];
    assert_eq!(origins(input).await, expected);
}

#[tokio::test]
async fn get_agent_request_message_source_type_with_wrong_attribution_type_returns_external() {
    assert_input(hello().with_property(MARK, "NotAnAgentRequestMessageSourceAttribution")).await;
}

#[tokio::test]
async fn get_agent_request_message_source_type_with_null_attribution_value_returns_external() {
    assert_input(hello().with_property(MARK, Value::Null)).await;
}

/// A message with a damaged mark is saved, loads again and goes to the model. The mark stays as it is, so nobody finds a source in it.
async fn assert_no_source(mark: Value) {
    let session = Session::new();
    let client = FakeClient::new([say("one"), say("two")]);
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let input = hello().with_property(MARK, mark.clone());
    in_time(agent.run(input).session(&session)).await.unwrap();
    in_time(agent.run("Next").session(&session)).await.unwrap();
    let requests = client.requests();
    let entry = &requests[1].messages.entries()[0];
    assert_eq!(entry.origin, Origin::History("in_memory".into()));
    assert_eq!(entry.message.additional_properties[MARK], mark);
}

#[tokio::test]
async fn get_agent_request_message_source_id_with_wrong_attribution_type_returns_null() {
    assert_no_source(json!("NotAnAgentRequestMessageSourceAttribution")).await;
}

#[tokio::test]
async fn get_agent_request_message_source_id_with_null_attribution_value_returns_null() {
    assert_no_source(Value::Null).await;
}
