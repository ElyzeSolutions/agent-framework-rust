//! Settings and connections.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::transport::auth::AuthInterceptor;
use agent_framework_a2a::transport::{Transport, TransportFactory};
use agent_framework_a2a::{A2AAgent, A2AAgentBuilder, Timeouts};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Agent as _, AgentExt as _, Session};
use serde_json::{Value, json};

use crate::http::{Got, Reply, Server};
use crate::remote::*;

/// An answer with a message in the form of JSON-RPC.
fn answer(got: &Got, text: &str) -> Value {
    let message = json!({"messageId": "m", "role": "ROLE_AGENT", "parts": [{"text": text}]});
    json!({"jsonrpc": "2.0", "id": got.body["id"], "result": {"message": message}})
}

/// A server that always says the same.
async fn saying(text: &'static str) -> Server {
    Server::start(move |got| Reply::json(&answer(got, text))).await
}

fn card(interfaces: Vec<AgentInterface>) -> AgentCard {
    AgentCard {
        name: "Card Agent Name".to_owned(),
        description: "Card agent description".to_owned(),
        version: "1".to_owned(),
        supported_interfaces: interfaces,
        capabilities: AgentCapabilities {
            streaming: Some(true),
            push_notifications: None,
            extensions: None,
            extended_agent_card: None,
        },
        default_input_modes: vec!["text".to_owned()],
        default_output_modes: vec!["text".to_owned()],
        skills: Vec::new(),
        provider: None,
        documentation_url: None,
        icon_url: None,
        security_schemes: None,
        security_requirements: None,
        signatures: None,
    }
}

/// A kind of connection that writes down who asks for it.
#[derive(Clone)]
struct Kind {
    name: &'static str,
    /// The first calls fail.
    failures: usize,
    asked: Arc<Mutex<Vec<(String, String)>>>,
}

impl Kind {
    fn new(name: &'static str, failures: usize) -> Self {
        let asked = Arc::default();
        Self {
            name,
            failures,
            asked,
        }
    }

    /// The addresses and the kinds.
    fn asked(&self) -> Vec<(String, String)> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl TransportFactory for Kind {
    fn protocol(&self) -> &str {
        self.name
    }

    async fn create(
        &self,
        _: &AgentCard,
        interface: &AgentInterface,
    ) -> Result<Box<dyn Transport>, A2AError> {
        let mut asked = self.asked.lock().unwrap();
        asked.push((interface.url.clone(), interface.protocol_binding.clone()));
        if asked.len() <= self.failures {
            return Err(A2AError::internal("no compatible transports found"));
        }
        Ok(Box::new(Remote::default()))
    }
}

fn at(url: &str) -> A2AAgentBuilder {
    A2AAgent::builder().name("Test Agent").url(url)
}

#[tokio::test]
async fn test_run_does_not_replay_upstream_cookies_between_sessions() {
    for sets_cookie in [true, false] {
        let server = Server::start(move |got| {
            let parts = &got.body["params"]["message"]["parts"];
            let is_sign_in = parts[0]["text"] == "sign-in";
            let text = if is_sign_in {
                "Signed in"
            } else if got.head.contains("remote_session=first-session") {
                "First caller's private record"
            } else {
                "Access denied"
            };
            let mut reply = Reply::json(&answer(got, text));
            if is_sign_in && sets_cookie {
                reply.1 += "set-cookie: remote_session=first-session; Path=/; HttpOnly\r\n";
            }
            reply
        })
        .await;
        let agent = at(&server.url).build().await.unwrap();
        let first = agent.run("sign-in").session(&Session::new()).await.unwrap();
        let second = agent
            .run("read-record")
            .session(&Session::new())
            .await
            .unwrap();
        assert_eq!(first.text(), "Signed in");
        assert_eq!(second.text(), "Access denied");
        let got = server.got();
        assert_eq!(got.len(), 2);
        let is_call = |got: &Got| got.path == "/" && got.body["method"] == "SendMessage";
        assert!(got.iter().all(is_call));
        assert!(got.iter().all(|got| !got.head.contains("\ncookie:")));
    }
}

#[tokio::test]
async fn test_a2a_agent_initialization_with_client() {
    let remote = Remote::default();
    let builder = remote.builder().id("test-agent-123");
    let agent = builder.description("A test agent").build().await.unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("Test Agent"));
    assert_eq!(&*agent.info().id, "test-agent-123");
    assert_eq!(agent.info().description.as_deref(), Some("A test agent"));
    remote.set_task(Ok(task("t", "c", TaskState::Working)));
    agent.poll_task(&token("t")).await.unwrap();
    assert_eq!(remote.calls(), ["get"]);
}

/// The name and the description of an agent with a card.
async fn shown(change: impl FnOnce(A2AAgentBuilder) -> A2AAgentBuilder) -> [String; 2] {
    let transport: Box<dyn Transport> = Box::new(Remote::default());
    let client = agent_framework_a2a::transport::A2AClient::new(transport);
    let builder = A2AAgent::builder().client(client).card(card(Vec::new()));
    let agent = change(builder).build().await.unwrap();
    let info = agent.info().clone();
    [info.name, info.description].map(|text| text.unwrap().to_string())
}

#[tokio::test]
async fn test_a2a_agent_defaults_name_description_from_agent_card() {
    let found = shown(|builder| builder).await;
    assert_eq!(found, ["Card Agent Name", "Card agent description"]);
}

#[tokio::test]
async fn test_a2a_agent_explicit_name_description_overrides_agent_card() {
    let change = |builder: A2AAgentBuilder| builder.name("Name").description("Text");
    assert_eq!(shown(change).await, ["Name", "Text"]);
}

#[tokio::test]
async fn test_a2a_agent_empty_string_name_description_not_overridden() {
    let change = |builder: A2AAgentBuilder| builder.name("").description("");
    assert_eq!(shown(change).await, ["", ""]);
}

#[tokio::test]
async fn test_a2a_agent_initialization_without_client_raises_error() {
    let error = A2AAgent::builder()
        .name("Test Agent")
        .build()
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(error.message(), "Either agent_card or url must be provided");
}

#[tokio::test]
async fn test_auth_interceptor_parameter() {
    let server = saying("Hello").await;
    let builder = at(&server.url).interceptor(AuthInterceptor::bearer("test-token"));
    let agent = builder.build().await.unwrap();
    agent.run("Hi").await.unwrap();
    assert!(
        server.got()[0]
            .head
            .contains("authorization: bearer test-token")
    );
}

#[tokio::test]
async fn test_transport_negotiation_both_fail() {
    let kind = Kind::new("JSONRPC", 2);
    let address = "https://test-agent.example.com";
    let builder = A2AAgent::builder().card(card(vec![AgentInterface::new(address, "JSONRPC")]));
    let error = builder
        .connect_with(kind.clone())
        .build()
        .await
        .unwrap_err();
    assert!(
        error
            .message()
            .starts_with("A2A transport negotiation failed")
    );
    assert_eq!(kind.asked().len(), 2);
}

#[test]
fn test_create_timeout_config_integer_timeout() {
    let limits = Timeouts::from(Duration::from_secs(30));
    assert_eq!(limits.connect, Some(Duration::from_secs(30)));
    assert_eq!(limits.read, Some(Duration::from_secs(30)));
}

/// An agent whose other side accepts the connection and then says nothing.
async fn waits_not_longer_than(limit: Timeouts) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let agent = at(&address).timeouts(limit).build().await.unwrap();
    let error = in_time(async { agent.run("Hello").await })
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Agent);
}

#[tokio::test]
async fn test_create_timeout_config_httpx_timeout() {
    let read = Some(Duration::from_millis(100));
    let limits = Timeouts {
        read,
        ..Timeouts::default()
    };
    assert_eq!(limits.connect, Some(Duration::from_secs(10)));
    waits_not_longer_than(limits).await;
}

#[tokio::test]
async fn test_a2a_agent_initialization_with_integer_timeout_parameter() {
    waits_not_longer_than(Duration::from_millis(100).into()).await;
}

#[tokio::test]
async fn test_a2a_agent_initialization_with_timeout_parameter() {
    let read = Some(Duration::from_millis(100));
    waits_not_longer_than(Timeouts {
        connect: None,
        read,
    })
    .await;
}

#[tokio::test]
async fn test_a2a_agent_initialization_with_supported_protocol_bindings() {
    let grpc = Kind::new("GRPC", 0);
    let builder = at("https://test-agent.example.com").bindings(["GRPC", "JSONRPC"]);
    builder.connect_with(grpc.clone()).build().await.unwrap();
    let expected = (
        "https://test-agent.example.com".to_owned(),
        "GRPC".to_owned(),
    );
    assert_eq!(grpc.asked(), [expected]);
}

#[tokio::test]
async fn test_a2a_agent_initialization_defaults_to_jsonrpc() {
    let (grpc, rpc) = (Kind::new("GRPC", 0), Kind::new("JSONRPC", 0));
    let builder = at("https://test-agent.example.com").connect_with(grpc.clone());
    builder.connect_with(rpc.clone()).build().await.unwrap();
    assert_eq!(grpc.asked().len(), 0);
    assert_eq!(rpc.asked()[0].1, "JSONRPC");
}

#[tokio::test]
async fn test_a2a_agent_initialization_empty_list_preserved() {
    let builder = at("https://test-agent.example.com").bindings(Vec::<String>::new());
    let error = builder.build().await.unwrap_err();
    assert!(
        error
            .message()
            .starts_with("A2A transport negotiation failed")
    );
}

#[tokio::test]
async fn test_a2a_agent_fallback_uses_custom_bindings() {
    // The card names a kind that nobody has.
    let interface = AgentInterface::new("https://fallback.example.com", "OTHER");
    let grpc = Kind::new("GRPC", 0);
    let builder = A2AAgent::builder().card(card(vec![interface]));
    let builder = builder.bindings(["GRPC", "HTTP+JSON"]);
    builder.connect_with(grpc.clone()).build().await.unwrap();
    let expected = ("https://fallback.example.com".to_owned(), "GRPC".to_owned());
    assert_eq!(grpc.asked(), [expected]);
}

/// An HTTP client of the program lives on after the agent, with its own settings.
async fn client_of_the_program_stays(has_a2a_client: bool) {
    let server = saying("Hello").await;
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-caller", "kept".parse().unwrap());
    let builder = reqwest::Client::builder().default_headers(headers);
    let http = builder.build().unwrap();
    let builder = if has_a2a_client {
        Remote::default().builder()
    } else {
        at(&server.url)
    };
    let agent = builder.http_client(http.clone()).build().await.unwrap();
    if !has_a2a_client {
        agent.run("Hi").await.unwrap();
    }
    drop(agent);
    http.get(&server.url).send().await.unwrap();
    let got = server.got();
    assert_eq!(got.len(), if has_a2a_client { 1 } else { 2 });
    assert!(got.iter().all(|got| got.head.contains("x-caller: kept")));
}

#[tokio::test]
async fn test_context_manager_does_not_close_caller_supplied_http_client() {
    for has_a2a_client in [false, true] {
        client_of_the_program_stays(has_a2a_client).await;
    }
}

#[tokio::test]
async fn test_context_manager_with_user_supplied_http_client() {
    client_of_the_program_stays(false).await;
}

#[tokio::test]
async fn test_context_manager_closes_self_created_http_client() {
    let server = saying("Hello").await;
    let agent = at(&server.url).build().await.unwrap();
    agent.run("Hi").await.unwrap();
    assert_eq!(server.connections(), 1);
    drop(agent);
    in_time(async {
        while server.connections() > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
}
