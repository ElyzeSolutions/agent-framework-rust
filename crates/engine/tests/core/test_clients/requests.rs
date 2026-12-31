//! Simple requests to a client.

use agent_framework_core::types::{ChatResponseUpdate, Content, Message, Role};
use agent_framework_core::{ChatClient as _, ChatOptions, ChatRequest, Values};
use agent_framework_testkit::{FakeClient, Play, options, say, update};
use futures_util::StreamExt as _;

fn hello() -> ChatRequest {
    ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default())
}

fn two_updates() -> FakeClient {
    let part = |text| update(vec![Content::text(text)]);
    FakeClient::new([vec![part("update - Hello"), part("another update")]])
}

#[tokio::test]
async fn test_chat_client_get_response() {
    let client = FakeClient::new([say("test response")]);
    let response = client.respond(hello()).finish().await.unwrap();
    assert_eq!(response.text(), "test response");
    assert_eq!(response.messages[0].role, Role::ASSISTANT);
}

#[tokio::test]
async fn test_chat_client_get_response_streaming() {
    let mut stream = two_updates().respond(hello());
    let mut texts = Vec::new();
    while let Some(update) = stream.next().await {
        let update = update.unwrap();
        assert_eq!(update.role, Some(Role::ASSISTANT));
        texts.push(update.text());
    }
    assert_eq!(texts, ["update - Hello", "another update"]);
}

#[tokio::test]
async fn test_base_client_get_response() {
    let play = Play::new(&FakeClient::default(), options(&[]));
    let played = play.messages(vec![Message::user("Hello")]).run(false).await;
    let message = &played.response().messages[0];
    assert_eq!(message.role, Role::ASSISTANT);
    assert_eq!(message.text(), "test response - Hello");
}

#[tokio::test]
async fn test_base_client_get_response_streaming() {
    let play = Play::new(&two_updates(), options(&[]));
    let played = play.messages(vec![Message::user("Hello")]).stream().await;
    assert_eq!(played.response().text(), "update - Helloanother update");
    let texts: Vec<_> = played
        .updates
        .iter()
        .map(ChatResponseUpdate::text)
        .collect();
    assert_eq!(texts, ["update - Hello", "another update"]);
}

/// Python has two groups of values: for the tools, and for the client. Here there is one, and only a program that asks for a value
/// reads it.
#[tokio::test]
async fn test_base_client_get_response_uses_explicit_client_kwargs() {
    let client = FakeClient::new([say("ok")]);
    let play = Play::new(&client, options(&[]))
        .request(|request| request.values = Values::new().with_json("trace_id", "trace-123"));
    play.whole().await.unwrap();
    let [request] = client.requests().try_into().unwrap();
    let values = request.call.values.all_json();
    assert_eq!(values["trace_id"], "trace-123");
    assert_eq!(values.len(), 1);
}

/// Instructions stay an option of the request. The client of a service decides which form they get, so they are not a message here.
#[tokio::test]
async fn test_chat_client_instructions_handling() {
    let client = FakeClient::new([say("ok")]);
    let instructions = "You are a helpful assistant.";
    let given = ChatOptions {
        instructions: Some(instructions.into()),
        ..ChatOptions::default()
    };
    Play::new(&client, given).whole().await.unwrap();
    let [request] = client.requests().try_into().unwrap();
    let messages: Vec<_> = request.messages.visible().cloned().collect();
    assert_eq!(messages, [Message::user("hello")]);
    assert_eq!(request.options.instructions, Some(instructions.into()));
}
