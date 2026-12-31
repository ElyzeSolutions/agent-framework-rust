//! The smallest agents: who they are, and one answer.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{Agent, AgentExt, ChatOptions, ClientInfo, Session};
use agent_framework_testkit::{FakeClient, in_time, say, update};
use futures_util::StreamExt;

fn agent(client: &FakeClient) -> ChatAgent {
    ChatAgent::builder(client.clone()).build().unwrap()
}

#[test]
fn test_agent_session_type() {
    fn is_send<T: Send + Sync + Clone>(_: &T) {}
    is_send(&Session::new());
}

#[test]
fn test_agent_type() {
    let agent: Box<dyn Agent> = Box::new(agent(&FakeClient::default()));
    assert!(!agent.info().id.is_empty());
}

#[test]
fn test_chat_client_agent_type() {
    fn is_agent<T: Agent + Clone + 'static>(_: &T) {}
    is_agent(&agent(&FakeClient::default()));
}

#[tokio::test]
async fn test_agent_run() {
    let client = FakeClient::new([say("Response")]);
    let answer = in_time(agent(&client).run("test")).await.unwrap();
    assert_eq!(answer.messages[0].role, Role::ASSISTANT);
    assert_eq!(answer.messages[0].text(), "Response");
}

#[tokio::test]
async fn test_agent_run_with_content() {
    let client = FakeClient::new([say("Response")]);
    let input = Message::new(Role::USER, vec![Content::text("test")]);
    let answer = in_time(agent(&client).run(input)).await.unwrap();
    assert_eq!(answer.messages[0].role, Role::ASSISTANT);
    assert_eq!(answer.messages[0].text(), "Response");
}

#[tokio::test]
async fn test_agent_run_streaming() {
    let client = FakeClient::new([vec![update(vec![Content::text("Response")])]]);
    let updates = agent(&client).run("test").stream().collect::<Vec<_>>();
    let updates = in_time(updates).await;
    let texts: Vec<_> = updates.into_iter().map(|one| one.unwrap().text()).collect();
    assert_eq!(texts, ["Response"]);
}

#[test]
fn test_chat_client_agent_uses_client_model_attribute() {
    let info = ClientInfo {
        model: Some("small-model".to_owned()),
        ..ClientInfo::default()
    };
    let agent = agent(&FakeClient::default().with_info(info));
    assert_eq!(agent.options().model.as_deref(), Some("small-model"));
}

#[test]
fn test_chat_client_agent_prefers_default_model_over_client_model() {
    let info = ClientInfo {
        model: Some("old-model".to_owned()),
        ..ClientInfo::default()
    };
    let options = ChatOptions {
        model: Some("small-model".to_owned()),
        ..ChatOptions::default()
    };
    let agent = ChatAgent::builder(FakeClient::default().with_info(info));
    let agent = agent.options(&options).build().unwrap();
    assert_eq!(agent.options().model.as_deref(), Some("small-model"));
}

#[test]
fn test_chat_client_agent_init() {
    let agent = ChatAgent::builder(FakeClient::default());
    let agent = agent.id("agent-1").description("Test").build().unwrap();
    assert_eq!(&*agent.info().id, "agent-1");
    assert_eq!(agent.info().name, None);
    assert_eq!(agent.info().description.as_deref(), Some("Test"));
}

#[test]
fn test_chat_client_agent_init_with_name() {
    let agent = ChatAgent::builder(FakeClient::default()).id("agent-1");
    let agent = agent
        .name("Test Agent")
        .description("Test")
        .build()
        .unwrap();
    assert_eq!(&*agent.info().id, "agent-1");
    assert_eq!(agent.info().name.as_deref(), Some("Test Agent"));
    assert_eq!(agent.info().description.as_deref(), Some("Test"));
}

#[tokio::test]
async fn test_chat_client_agent_run() {
    let client = FakeClient::new([say("test response")]);
    let answer = in_time(agent(&client).run("Hello")).await.unwrap();
    assert_eq!(answer.text(), "test response");
}

#[tokio::test]
async fn test_chat_client_agent_run_streaming() {
    let parts = ["test streaming response ", "another update"];
    let client = FakeClient::new([parts.map(|part| update(vec![Content::text(part)])).to_vec()]);
    let answer = in_time(agent(&client).run("Hello").stream().finish()).await;
    let text = "test streaming response another update";
    assert_eq!(answer.unwrap().text(), text);
}

#[test]
fn test_chat_client_agent_create_session() {
    // A session belongs to no agent. Each new one has an id of its own.
    assert_ne!(Session::new().id(), Session::new().id());
}

#[tokio::test]
async fn test_chat_client_agent_default_author_name() {
    let answer = in_time(agent(&FakeClient::default()).run("Hello")).await;
    let author = answer.unwrap().messages[0].author_name.clone();
    assert_eq!(author.as_deref(), Some("UnnamedAgent"));
}

#[tokio::test]
async fn test_chat_client_agent_author_name_as_agent_name() {
    let agent = ChatAgent::builder(FakeClient::default()).name("TestAgent");
    let answer = in_time(agent.build().unwrap().run("Hello")).await.unwrap();
    assert_eq!(answer.messages[0].author_name.as_deref(), Some("TestAgent"));
}

#[tokio::test]
async fn test_chat_client_agent_author_name_is_used_from_response() {
    let mut response = say("test response");
    response.messages[0].author_name = Some("TestAuthor".to_owned());
    let client = FakeClient::new([response]);
    let answer = in_time(agent(&client).run("Hello")).await.unwrap();
    assert_eq!(answer.text(), "test response");
    assert_eq!(
        answer.messages[0].author_name.as_deref(),
        Some("TestAuthor")
    );
}
