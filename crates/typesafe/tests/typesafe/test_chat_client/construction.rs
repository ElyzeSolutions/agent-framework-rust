//! How a client begins and ends, and to where it sends.

use std::io::Write as _;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_core::{ChatClient, ChatOptions, Environment};
use agent_framework_testkit::FakeTransport;
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use agent_framework_typesafe::{SystemOneResponse, TypeSafeChatClient, TypeSafeChatClientBuilder};
use http::header::AUTHORIZATION;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::service::{asking, body, client_of, hello, noul, request, run, send, usual_reply};

fn environment(variables: &[(&str, &str)]) -> Environment {
    let add = |all: Environment, (name, value): &(&str, &str)| all.with(*name, *value);
    variables.iter().fold(Environment::empty(), add)
}

/// Builds a client on a server, and notes the address that it connects to.
fn connected(
    builder: TypeSafeChatClientBuilder,
    server: &FakeTransport,
) -> (Result<TypeSafeChatClient>, String) {
    let address = Arc::new(Mutex::new(String::new()));
    let (seen, server) = (Arc::clone(&address), server.clone());
    let client = builder.connect_with(move |url| {
        url.clone_into(&mut seen.lock().unwrap());
        Ok(server)
    });
    let client = client.build();
    let address = address.lock().unwrap().clone();
    (client, address)
}

/// There is one client. The loop, the middleware and the traces are layers around it.
#[test]
fn test_public_client_layers_raw_client() {
    fn is_client(_: &impl ChatClient) {}
    let client = client_of(&FakeTransport::new());
    is_client(&client);
    assert_eq!(client.info().provider, "typesafe.ai");
}

#[test]
fn test_construction_requires_api_key() {
    let client = TypeSafeChatClient::builder().environment(Environment::empty());
    let error = client.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("TYPESAFE_API_KEY"));
}

#[test]
fn test_injected_client_takes_precedence_over_api_key() {
    let server = FakeTransport::new().reply(usual_reply());
    let client = TypeSafeChatClient::builder()
        .api_key("test-key")
        .transport(server.clone());
    send(&client.build().unwrap(), hello(), asking()).unwrap();
    assert!(!server.sent()[0].headers.contains_key(AUTHORIZATION));
}

#[test]
fn test_construction_resolves_environment_settings() {
    let variables = environment(&[
        ("TYPESAFE_API_KEY", "environment-key"),
        ("TYPESAFE_DEFAULT_MODEL", "jev-preview"),
        ("TYPESAFE_BASE_URL", "https://typesafe.example/"),
    ]);
    let server = FakeTransport::new().reply(usual_reply());
    let client = TypeSafeChatClient::builder().environment(variables);
    let (client, address) = connected(client, &server);
    let client = client.unwrap();
    assert_eq!(client.model(), Some("jev-preview"));
    assert_eq!(address, "https://typesafe.example");
    let url = client.service_url().unwrap();
    assert_eq!(url, "https://typesafe.example/v1/systemone");
    send(&client, hello(), asking()).unwrap();
    let headers = &server.sent()[0].headers;
    assert_eq!(headers[AUTHORIZATION], "Bearer environment-key");
    assert_eq!(server.bodies()[0]["model"], "jev-preview");
}

#[test]
fn test_construction_resolves_selected_env_file() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    let lines = "TYPESAFE_API_KEY=file-key\nTYPESAFE_DEFAULT_MODEL=file-model\nTYPESAFE_BASE_URL=https://file.example/\n";
    file.write_all(lines.as_bytes()).unwrap();
    let server = FakeTransport::new().reply(usual_reply());
    let client = TypeSafeChatClient::builder().environment(Environment::empty());
    let (client, address) = connected(client.env_file(file.path()), &server);
    let client = client.unwrap();
    assert_eq!(client.model(), Some("file-model"));
    assert_eq!(address, "https://file.example");
    let url = client.service_url().unwrap();
    assert_eq!(url, "https://file.example/v1/systemone");
    send(&client, hello(), asking()).unwrap();
    assert_eq!(server.sent()[0].headers[AUTHORIZATION], "Bearer file-key");
}

fn ambient() -> TypeSafeChatClientBuilder {
    let variables = environment(&[
        ("TYPESAFE_DEFAULT_MODEL", "ambient-model"),
        ("TYPESAFE_BASE_URL", "https://ambient.example"),
    ]);
    let client = TypeSafeChatClient::builder().environment(variables);
    client.transport(FakeTransport::new())
}

#[test]
fn test_injected_client_ignores_ambient_model_and_endpoint() {
    let client = ambient().build().unwrap();
    assert_eq!(client.model(), None);
    assert_eq!(client.service_url(), None);
}

#[test]
fn test_injected_client_accepts_explicit_model_override() {
    let client = ambient().model("explicit-model").build().unwrap();
    assert_eq!(client.model(), Some("explicit-model"));
}

/// A transport whose life the test sees.
struct Alive(#[expect(dead_code, reason = "only its life counts")] Arc<()>);

impl Transport for Alive {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, std::result::Result<TransportResponse, TransportError>> {
        Box::pin(std::future::pending())
    }
}

#[test]
fn test_close_leaves_injected_client_open() {
    let alive = Arc::new(());
    let shared = Arc::new(Alive(Arc::clone(&alive)));
    let client = TypeSafeChatClient::builder().transport(Arc::clone(&shared));
    let client = client.build().unwrap();
    run(client.close()).unwrap();
    drop(client);
    assert_eq!(Arc::strong_count(&alive), 2);
}

#[test]
fn test_context_manager_closes_owned_client() {
    let alive = Arc::new(());
    let own = Alive(Arc::clone(&alive));
    let client = TypeSafeChatClient::builder().api_key("test-key");
    drop(client.connect_with(move |_| Ok(own)).build().unwrap());
    assert_eq!(Arc::strong_count(&alive), 1);
}

#[test]
fn test_owned_client_sends_configured_api_key_on_wire() {
    let server = FakeTransport::new().reply(usual_reply());
    let client = TypeSafeChatClient::builder()
        .environment(Environment::empty())
        .api_key("configured-api-key")
        .base_url("https://typesafe.example");
    let client = connected(client, &server).0.unwrap();
    send(&client, hello(), asking()).unwrap();
    let sent = server.sent();
    assert_eq!(sent[0].headers[AUTHORIZATION], "Bearer configured-api-key");
    assert!(sent[0].headers[AUTHORIZATION].is_sensitive());
    assert_eq!(server.paths(), ["POST v1/systemone"]);
}

/// The variable that tells the second process to be the client.
const CHILD: &str = "TYPESAFE_TEST_PROXY_CHILD";

/// Rust cannot change the variables of a process with threads. So the test starts itself again with other ones.
#[tokio::test]
async fn test_owned_client_honors_proxy_environment() {
    if std::env::var_os(CHILD).is_some() {
        let client = TypeSafeChatClient::builder()
            .api_key("configured-api-key")
            .base_url("http://typesafe.invalid");
        let request = request(hello(), ChatOptions { ..asking() });
        let answer = client.build().unwrap().respond(request).finish().await;
        assert!(answer.unwrap().raw.get::<SystemOneResponse>().is_some());
        return;
    }
    let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", proxy.local_addr().unwrap());
    let name = "test_chat_client::construction::test_owned_client_honors_proxy_environment";
    let mut child = tokio::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", name]).env(CHILD, "1");
    for name in [
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
    ] {
        child.env_remove(name);
    }
    let mut child = child
        .env("HTTP_PROXY", address)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let serve = async {
        let (mut connection, _) = proxy.accept().await.unwrap();
        let mut seen = Vec::new();
        let head = loop {
            let mut part = [0; 4096];
            let read = connection.read(&mut part).await.unwrap();
            seen.extend_from_slice(&part[..read]);
            let text = String::from_utf8_lossy(&seen).into_owned();
            if text.contains("\"state\"") && text.ends_with('}') {
                break text;
            }
        };
        let json = body(serde_json::json!({"urgent": noul(0.9)})).to_string();
        let answer = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
            json.len()
        );
        connection.write_all(answer.as_bytes()).await.unwrap();
        connection.shutdown().await.unwrap();
        head
    };
    let limit = std::time::Duration::from_secs(20);
    let head = tokio::time::timeout(limit, serve).await.unwrap();
    assert!(head.starts_with("POST http://typesafe.invalid/v1/systemone HTTP/1.1\r\n"));
    assert!(head.contains("Bearer configured-api-key"));
    let status = tokio::time::timeout(limit, child.wait()).await.unwrap();
    assert!(status.unwrap().success());
}
