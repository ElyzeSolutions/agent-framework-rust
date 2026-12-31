use agent_framework::core::Environment;
use agent_framework::openai::client::OpenAiChatClient;
use agent_framework::{AgentExt, Session};
use agent_framework_testkit::{FakeClient, in_time, say};

use super::*;

#[tokio::test]
async fn a_client_of_openai_talks_with_the_agent() {
    let model = FakeClient::new([say("Hello Alice."), say("You are Alice.")]);
    let service = service(Arc::new(model.clone())).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, service).await });

    let client = OpenAiChatClient::builder()
        .environment(Environment::empty())
        .base_url(address)
        .api_key("not-needed")
        .model("guide")
        .build()
        .unwrap();
    let caller = ChatAgent::builder(client).build().unwrap();
    let session = Session::new();
    let first = in_time(caller.run("I am Alice.").session(&session)).await;
    assert_eq!(first.unwrap().text(), "Hello Alice.");
    let second = in_time(caller.run("Who am I?").session(&session)).await;
    assert_eq!(second.unwrap().text(), "You are Alice.");

    // The caller sends only its new message. The server knows the conversation.
    let seen = model.requests()[1].messages.len();
    assert_eq!(seen, 3);
    server.abort();
}
