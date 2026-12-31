use agent_framework_clients::ChatLayers as _;
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{ChatClient as _, ChatOptions, ChatRequest, Delivery};
use agent_framework_testkit::{FakeClient, say, update};

use crate::support::read;

fn options() -> ChatOptions {
    ChatOptions {
        model: Some("model".to_owned()),
        ..ChatOptions::default()
    }
}

#[tokio::test]
async fn chat_async_defaults_to_inner_client_async() {
    let inner = FakeClient::new([say("expected")]);
    let client = inner.clone().layers().build();
    let messages = vec![Message::user("one"), Message::assistant("two")];
    let request = ChatRequest::new(messages, options()).with_delivery(Delivery::Whole);
    let stream = client.respond(request);
    assert_eq!(inner.calls(), 0, "nothing starts before the first read");

    let (updates, response) = read(stream).await;
    assert_eq!(updates, []);
    assert_eq!(response.unwrap(), say("expected"));
    let seen = inner.requests().remove(0);
    let texts: Vec<_> = seen.messages.visible().map(Message::text).collect();
    assert_eq!(texts, ["one", "two"]);
    assert_eq!(seen.options.model.as_deref(), Some("model"));
}

#[tokio::test]
async fn chat_streaming_async_defaults_to_inner_client_async() {
    let mut expected = [
        update(vec![Content::text("Message 1")]),
        update(vec![Content::text("Message 2")]),
    ];
    for update in &mut expected {
        update.role = Some(Role::USER);
    }
    let inner = FakeClient::new([expected.to_vec()]);
    let client = inner.clone().layers().build();
    let request = ChatRequest::new(Vec::new(), options());
    let (updates, response) = read(client.respond(request)).await;
    assert_eq!(updates, expected);
    assert_eq!(response.unwrap().text(), "Message 1Message 2");
}
