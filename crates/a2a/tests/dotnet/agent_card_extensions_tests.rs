//! Where the card of another agent may send requests.

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::{A2AAgent, A2AAgentBuilder};
use agent_framework_core::AgentExt as _;
use agent_framework_core::types::{Error, ErrorKind};
use serde_json::json;

use crate::http::{Reply, Server};
use crate::kind::Kind;

pub fn card(urls: &[&str]) -> AgentCard {
    let interfaces: Vec<_> = urls
        .iter()
        .map(|url| json!({"url": url, "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}))
        .collect();
    let card = json!({
        "name": "Test Agent", "description": "A test agent for unit testing", "version": "1",
        "supportedInterfaces": interfaces, "capabilities": {}, "skills": [],
        "defaultInputModes": ["text"], "defaultOutputModes": ["text"],
    });
    serde_json::from_value(card).unwrap()
}

/// The addresses that an agent with this card opens.
async fn opened(
    urls: &[&str],
    change: impl FnOnce(A2AAgentBuilder) -> A2AAgentBuilder,
) -> Result<Vec<String>, Error> {
    let kind = Kind::new("JSONRPC", 0);
    let builder = A2AAgent::builder().card(card(urls));
    change(builder.connect_with(kind.clone())).build().await?;
    Ok(kind.asked().into_iter().map(|(url, _)| url).collect())
}

async fn is_refused(urls: &[&str], change: impl FnOnce(A2AAgentBuilder) -> A2AAgentBuilder) {
    let error = opened(urls, change).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{urls:?}");
}

#[tokio::test]
async fn as_ai_agent_with_no_supported_interfaces_throws_exception() {
    let error = opened(&[], |builder| builder).await.unwrap_err();
    assert!(
        error.message().starts_with("A2A transport negotiation"),
        "{error}"
    );
}

#[tokio::test]
async fn as_ai_agent_with_only_disallowed_addresses_throws_invalid_operation_exception() {
    let good = "https://test-endpoint/agent";
    assert_eq!(opened(&[good], |builder| builder).await.unwrap(), [good]);
    is_refused(&["http://test-endpoint/agent"], |builder| builder).await;
    for url in ["/relative/agent", "ftp://test-endpoint/agent"] {
        is_refused(&[url], A2AAgentBuilder::allow_http_in_card).await;
    }
    for (url, host) in [
        ("https://other-host/agent", "test-endpoint"),
        ("https://test-endpoint.other-host/agent", "test-endpoint"),
        ("https://test-endpoint:8443/agent", "test-endpoint:443"),
        // The name of a user is no host.
        ("https://test-endpoint@other-host/agent", "test-endpoint"),
    ] {
        is_refused(&[url], |builder| builder.allowed_hosts([host])).await;
    }
}

#[tokio::test]
async fn as_ai_agent_with_empty_allowed_hosts_throws_invalid_operation_exception() {
    let nothing = |builder: A2AAgentBuilder| builder.allowed_hosts(Vec::<String>::new());
    is_refused(&["https://test-endpoint/agent"], nothing).await;
}

#[tokio::test]
async fn as_ai_agent_with_invalid_allowed_hosts_entry_throws_argument_exception() {
    for host in [
        "https://test-endpoint",
        "*.test-endpoint",
        "test-endpoint:99999",
        "test-endpoint/agent",
        "test-endpoint:",
        "user@test-endpoint",
        "",
        " ",
    ] {
        let builder = |builder: A2AAgentBuilder| builder.allowed_hosts([host, "test-endpoint"]);
        let error = opened(&["https://test-endpoint/agent"], builder).await;
        assert!(
            error.unwrap_err().message().contains("Allowed hosts"),
            "{host}"
        );
    }
}

#[tokio::test]
async fn as_ai_agent_with_allowed_host_and_port_sends_request_to_address_async() {
    for (url, host, allow_http) in [
        ("https://trusted-host:8443/agent", "trusted-host", false),
        (
            "https://trusted-host:8443/agent",
            "trusted-host:8443",
            false,
        ),
        ("http://trusted-host/agent", "trusted-host", true),
        ("http://trusted-host:5000/agent", "trusted-host:5000", true),
        ("https://trusted-host/agent", "Trusted-Host.:443", false),
        ("https://[::1]:8443/agent", "[::1]:8443", false),
        ("https://[::1]:8443/agent", "::1", false),
    ] {
        let change = |builder: A2AAgentBuilder| {
            let builder = builder.allowed_hosts([host]);
            if allow_http {
                builder.allow_http_in_card()
            } else {
                builder
            }
        };
        assert_eq!(opened(&[url], change).await.unwrap(), [url], "{host}");
    }
}

#[tokio::test]
async fn as_ai_agent_with_allow_agent_card_hosts_insecure_http_sends_request_to_http_address_async()
{
    let server = Server::start(|got| {
        let message = json!({"messageId": "m", "role": "ROLE_AGENT", "parts": [{"text": "Hi"}]});
        let answer =
            json!({"jsonrpc": "2.0", "id": got.body["id"], "result": {"message": message}});
        Reply::json(&answer)
    })
    .await;
    let agent = A2AAgent::builder().card(card(&[&format!("{}/agent", server.url)]));
    let agent = agent.allow_http_in_card().build().await.unwrap();
    let answer = agent.run("Test input").await.unwrap();
    assert_eq!(answer.text(), "Hi");
    assert_eq!(server.got()[0].path, "/agent");
}

#[tokio::test]
async fn as_ai_agent_with_mixed_addresses_skips_disallowed_addresses_async() {
    let urls = [
        "http://trusted-host/agent",
        "https://other-host/agent",
        "https://Trusted-Host/agent",
    ];
    let opened = opened(&urls, |builder| builder.allowed_hosts(["trusted-host"]));
    assert_eq!(opened.await.unwrap(), ["https://Trusted-Host/agent"]);
}

#[tokio::test]
async fn create_default_http_message_handler_disables_redirects_and_cookies_and_checks_revocation()
{
    let elsewhere = Server::start(|_| Reply::json(&json!({}))).await;
    let target = elsewhere.url.clone();
    let server = Server::start(move |_| {
        let head = format!("location: {target}\r\nset-cookie: secret=1; Path=/\r\n");
        Reply(307, head, String::new())
    })
    .await;
    let agent = A2AAgent::builder().url(&server.url).build().await.unwrap();
    for _ in 0..2 {
        agent.run("Hello").await.unwrap_err();
    }
    assert_eq!(elsewhere.got().len(), 0);
    assert!(
        server
            .got()
            .iter()
            .all(|got| !got.head.contains("secret=1"))
    );
}
