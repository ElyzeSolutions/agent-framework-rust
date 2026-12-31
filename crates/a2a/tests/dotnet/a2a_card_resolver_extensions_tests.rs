//! An agent whose card is on its server.

use std::sync::{Arc, OnceLock};

use agent_framework_a2a::A2AAgent;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Agent as _, AgentExt as _};
use serde_json::json;

use crate::agent_card_extensions_tests::card;
use crate::http::{Reply, Server};

const CARD: &str = "/.well-known/agent-card.json";

/// A server with a card. The agent of the card is at this server too, or at another address.
async fn server(address: Option<&'static str>) -> Server {
    let own = Arc::new(OnceLock::<String>::new());
    let known = Arc::clone(&own);
    let server = Server::start(move |got| {
        if got.path == CARD {
            let url = address.map_or_else(|| known.get().unwrap().clone(), str::to_owned);
            return Reply::json(&serde_json::to_value(card(&[&url])).unwrap());
        }
        let message = json!({"messageId": "m", "role": "ROLE_AGENT", "parts": [{"text": "Hi"}]});
        let answer =
            json!({"jsonrpc": "2.0", "id": got.body["id"], "result": {"message": message}});
        Reply::json(&answer)
    })
    .await;
    own.set(format!("{}/agent", server.url)).unwrap();
    server
}

#[tokio::test]
async fn get_ai_agent_async_with_valid_agent_card_returns_a2a_agent_async() {
    let server = server(Some("https://test-endpoint/agent")).await;
    let agent = A2AAgent::builder().discover(&server.url).build();
    let agent = agent.await.unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("Test Agent"));
    let description = agent.info().description.as_deref();
    assert_eq!(description, Some("A test agent for unit testing"));
    assert_eq!(agent.card().unwrap().name, "Test Agent");
    let paths: Vec<_> = server.got().into_iter().map(|got| got.path).collect();
    assert_eq!(paths, [CARD]);
}

#[tokio::test]
async fn run_i_agent_async_with_url_from_agent_card_sends_request_to_the_url_async() {
    let server = server(None).await;
    let agent = A2AAgent::builder()
        .discover(&server.url)
        .allow_http_in_card();
    let agent = agent.build().await.unwrap();
    let answer = agent.run("Test input").await.unwrap();
    assert_eq!(answer.text(), "Hi");
    let paths: Vec<_> = server.got().into_iter().map(|got| got.path).collect();
    assert_eq!(paths, [CARD, "/agent"]);
}

#[tokio::test]
async fn get_ai_agent_async_with_host_not_in_allowed_hosts_throws_invalid_operation_exception_async()
 {
    let server = server(Some("https://other-host/agent")).await;
    let agent = A2AAgent::builder().discover(&server.url);
    let error = agent.allowed_hosts(["test-host"]).build().await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
}
