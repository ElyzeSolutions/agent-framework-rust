use agent_framework_a2a::A2AAgent;
use agent_framework_core::AgentExt;
use agent_framework_testkit::{FakeClient, in_time, say};

use super::*;

#[tokio::test]
async fn another_program_asks_the_agent_over_http() {
    let model = FakeClient::new([say("Hello from the server.")]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let service = service(Arc::new(model), &address).await.unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, service).await });

    // The card says where the agent is and how to talk with it.
    let guide = A2AAgent::builder().discover(&address).allow_http_in_card();
    let guide = in_time(guide.build()).await.unwrap();
    assert_eq!(guide.card().unwrap().name, "Guide");
    let answer = in_time(guide.run("Hello")).await.unwrap();
    assert_eq!(answer.text(), "Hello from the server.");
    server.abort();
}
