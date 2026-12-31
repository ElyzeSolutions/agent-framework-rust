//! The headers of the person who asks, for calls and for all other requests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ContextProvider as _, Turn, Values};
use agent_framework_mcp::{CallHeaders, Credentials, McpServer, McpToolset};
use http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};

use crate::support::fake::{FakeServer, text_result, tool_with};
use crate::support::gate::Gate;
use crate::support::http::{HttpServer, Request, Response, legacy_start};
use crate::support::record::Recorder;
use crate::support::{names, object, run_with, text};

type Make = dyn Fn(&Values) -> Result<HeaderMap> + Send + Sync;

/// Makes the headers with a function, as the program in Python does.
struct Provider(Box<Make>);

impl Credentials for Provider {
    fn headers<'a>(&'a self, values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        Box::pin(std::future::ready((self.0)(values).map(CallHeaders::new)))
    }
}

fn provider(
    make: impl Fn(&Values) -> Result<HeaderMap> + Send + Sync + 'static,
) -> Arc<dyn Credentials> {
    Arc::new(Provider(Box::new(make)))
}

fn headers<const N: usize>(headers: [(&'static str, &str); N]) -> HeaderMap {
    let header = |(name, value)| {
        let value = HeaderValue::from_str(value).unwrap();
        (HeaderName::from_static(name), value)
    };
    HeaderMap::from_iter(headers.map(header))
}

fn value_of<'a>(values: &'a Values, name: &str) -> Result<&'a str> {
    let value = values.json(name).and_then(Value::as_str);
    value.ok_or_else(|| Error::new(ErrorKind::InvalidValue, format!("no value '{name}'")))
}

/// Takes one header from one value of the run. Without the value it is an error.
fn from_value(header: &'static str, value: &'static str) -> Arc<dyn Credentials> {
    provider(move |values| Ok(headers([(header, value_of(values, value)?)])))
}

fn values(name: &str, value: &str) -> Values {
    Values::new().with_json(name, json!(value))
}

/// A server with the tool `greet` that has a name, and a property that sounds like a secret.
fn greeter() -> FakeServer {
    let schema = json!({
        "type": "object",
        "properties": {"name": {"type": "string"}, "api_key": {"type": "string"}},
        "required": ["name"],
    });
    FakeServer::new()
        .with_tools([tool_with("greet", schema)])
        .on("tools/call", |_| Ok(text_result("Hello!")))
}

/// The same over HTTP. Without a header `needs` the server answers with 401.
async fn http_greeter(needs: Option<&'static str>) -> HttpServer {
    HttpServer::start(move |request| {
        if needs.is_some_and(|name| request.header(name).is_none()) {
            return Response::status(401);
        }
        if let Some(start) = legacy_start(request) {
            return start;
        }
        let schema = json!({"type": "object", "properties": {"name": {"type": "string"}}});
        request.result(match request.rpc() {
            "tools/list" => json!({"tools": [{"name": "greet", "inputSchema": schema}]}),
            _ => json!({"content": [{"type": "text", "text": "Hello!"}]}),
        })
    })
    .await
}

fn sent<'a>(requests: &'a [Request], header: &str) -> Vec<Option<&'a str>> {
    let sent = requests.iter().map(|request| request.header(header));
    sent.collect()
}

async fn greet(server: &McpServer, values: &Values) -> Result<String> {
    let arguments = object(json!({"name": "Alice"}));
    Ok(text(&server.call_tool("greet", arguments, values).await?))
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_injects_headers() {
    let fake = greeter();
    let credentials = from_value("x-some-token", "some_token");
    let server = fake.builder().credentials(credentials).build().unwrap();
    let answer = greet(&server, &values("some_token", "my-secret")).await;
    assert_eq!(answer.unwrap(), "Hello!");
    let calls = fake.seen("tools/call");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].headers["x-some-token"], "my-secret");
    assert_eq!(calls[0].params["arguments"], json!({"name": "Alice"}));
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_via_invoke_with_context() {
    let fake = greeter();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let credentials = provider(move |values| {
        let token = value_of(values, "some_token")?;
        seen.lock().unwrap().push(token.to_owned());
        Ok(headers([("x-some-token", token)]))
    });
    let server = fake.builder().credentials(credentials).build().unwrap();
    let values = values("some_token", "my-secret");
    let tools = server.tools(&values, None).await.unwrap();
    asked.lock().unwrap().clear();
    let context = agent_framework_core::ToolContext {
        values,
        ..Default::default()
    };
    let answer = run_with(&tools[0], json!({"name": "Alice"}), context).await;
    assert_eq!(text(&answer.unwrap()), "Hello!");
    // One question for one call.
    assert_eq!(*asked.lock().unwrap(), ["my-secret"]);
    let call = fake.seen("tools/call").remove(0);
    assert_eq!(call.headers["x-some-token"], "my-secret");
    assert_eq!(call.params["arguments"], json!({"name": "Alice"}));
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_injects_on_ambient_request() {
    let remote = http_greeter(None).await;
    let credentials = provider(|_| Ok(headers([("authorization", "secret")])));
    let server = McpServer::http("test", remote.url()).credentials(credentials);
    let server = server.build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    server.reload(&Values::new()).await.unwrap();
    server.close().await;
    let requests = remote.seen();
    let methods: Vec<_> = requests.iter().map(Request::rpc).collect();
    for method in ["initialize", "tools/list", "ping"] {
        assert!(methods.contains(&method), "{methods:?}");
    }
    let sent = sent(&requests, "authorization");
    assert!(sent.iter().all(|header| *header == Some("secret")));
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_ambient_request_tolerates_kwargs_provider() {
    // Python connects without the header then. Here no request goes out for a person that nobody knows, and the server stays usable.
    let remote = http_greeter(None).await;
    let credentials = from_value("authorization", "mcp_api_key");
    let server = McpServer::http("test", remote.url()).credentials(credentials);
    let server = server.build().unwrap();
    let error = server.connect(&Values::new()).await.unwrap_err();
    assert!(error.message().contains("mcp_api_key"), "{error}");
    assert!(remote.seen().is_empty());
    let answer = greet(&server, &values("mcp_api_key", "token")).await;
    assert_eq!(answer.unwrap(), "Hello!");
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_ambient_kwarg_error_is_benign() {
    let (recorder, _guard) = Recorder::start();
    let credentials = from_value("authorization", "mcp_api_key");
    let server = greeter().builder().credentials(credentials);
    let server = server.build().unwrap();
    for _ in 0..3 {
        server.connect(&Values::new()).await.unwrap_err();
    }
    // The program has the error. The log is quiet.
    assert!(recorder.warnings().is_empty());
    assert!(recorder.lines(tracing::Level::ERROR).is_empty());
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_ambient_non_keyerror_propagates() {
    #[derive(Debug, thiserror::Error)]
    #[error("token endpoint unreachable")]
    struct TokenRefreshError;

    let credentials = provider(|_| {
        let error = Error::new(ErrorKind::Other, "no new token");
        Err(error.with_source(TokenRefreshError))
    });
    let server = greeter().builder().credentials(credentials);
    let server = server.build().unwrap();
    let error = server.connect(&Values::new()).await.unwrap_err();
    assert!(error.downcast_ref::<TokenRefreshError>().is_some());
    let error = greet(&server, &Values::new()).await.unwrap_err();
    assert!(error.downcast_ref::<TokenRefreshError>().is_some());
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_empty_active_call_skips_ambient_fallback() {
    let fake = greeter();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let credentials = provider(move |values| {
        count.fetch_add(1, Ordering::SeqCst);
        match value_of(values, "suppress") {
            Ok(_) => Ok(HeaderMap::new()),
            Err(_) => Ok(headers([("authorization", "secret")])),
        }
    });
    let server = fake.builder().credentials(credentials).build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    asked.store(0, Ordering::SeqCst);
    // No headers is an answer. Nobody asks again without the values of the run.
    greet(&server, &values("suppress", "yes")).await.unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let call = fake.seen("tools/call").remove(0);
    assert!(!call.headers.contains_key("authorization"));
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_with_user_httpx_client() {
    let remote = http_greeter(None).await;
    let credentials = provider(|_| Ok(headers([("x-custom", "dynamic")])));
    let server = McpServer::http("test", remote.url())
        .credentials(credentials)
        .configure_http(|client| client.user_agent("from-the-program"));
    let server = server.build().unwrap();
    greet(&server, &Values::new()).await.unwrap();
    let calls = remote.calls("tools/call");
    assert_eq!(sent(&calls, "x-custom"), [Some("dynamic")]);
    assert_eq!(sent(&calls, "user-agent"), [Some("from-the-program")]);
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_isolated_on_shared_httpx_client() {
    let remote = http_greeter(None).await;
    let server = |name: &'static str, header: Option<(&'static str, &'static str)>| {
        let builder = McpServer::http(name, remote.url());
        let builder = match header {
            Some((name, token)) => builder.credentials(provider(move |_| {
                Ok(headers([("authorization", token), (name, "present")]))
            })),
            None => builder,
        };
        builder.build().unwrap()
    };
    let a = server("a", Some(("x-principal-a", "Bearer A")));
    let b = server("b", Some(("x-principal-b", "Bearer B")));
    let anonymous = server("anonymous", None);
    for server in [&a, &b, &anonymous, &a] {
        greet(server, &Values::new()).await.unwrap();
    }
    let calls = remote.calls("tools/call");
    let (yes, a, b) = (Some("present"), Some("Bearer A"), Some("Bearer B"));
    assert_eq!(sent(&calls, "authorization"), [a, b, None, a]);
    assert_eq!(sent(&calls, "x-principal-a"), [yes, None, None, yes]);
    assert_eq!(sent(&calls, "x-principal-b"), [None, yes, None, None]);
}

/// What an agent does before a run with these values.
async fn prepare_run(servers: McpToolset, values: Values) -> Turn {
    let mut turn = Turn::default();
    turn.values = values;
    servers.before_run(&mut turn).await.unwrap();
    turn
}

#[tokio::test]
async fn test_agent_run_supplies_mcp_connect_headers() {
    let remote = http_greeter(None).await;
    let server = McpServer::http("test", remote.url());
    let server = server.credentials(from_value("x-api-key", "api_key"));
    let servers = McpToolset::new().server(server.build().unwrap());
    let turn = prepare_run(servers, values("api_key", "connect-token")).await;
    assert_eq!(names(&turn.tools), ["greet"]);
    let starts = remote.calls("initialize");
    assert_eq!(sent(&starts, "x-api-key"), [Some("connect-token")]);
}

#[tokio::test]
async fn test_constructor_supplied_mcp_tool_uses_run_credentials_on_lazy_connect() {
    let remote = http_greeter(Some("x-api-key")).await;
    let server = McpServer::http("test", remote.url());
    let server = server.credentials(from_value("x-api-key", "api_key"));
    let servers = McpToolset::new().required_server(server.build().unwrap());
    assert!(remote.seen().is_empty());
    let turn = prepare_run(servers, values("api_key", "run-token")).await;
    assert_eq!(names(&turn.tools), ["greet"]);
    assert_eq!(remote.calls("initialize").len(), 1);
    let requests = remote.seen();
    let sent = sent(&requests, "x-api-key");
    assert!(sent.iter().all(|header| *header == Some("run-token")));
}

#[tokio::test]
async fn test_agent_context_manager_authenticates_connect_with_closure_provider() {
    let remote = http_greeter(Some("x-api-key")).await;
    let credentials = provider(|_| Ok(headers([("x-api-key", "constructor-token")])));
    let server = McpServer::http("test", remote.url()).credentials(credentials);
    let server = server.build().unwrap();
    // The program connects before there is a run.
    server.connect(&Values::new()).await.unwrap();
    assert!(server.is_connected(&Values::new()).await.unwrap());
    assert_eq!(remote.calls("initialize").len(), 1);
    let requests = remote.seen();
    let sent = sent(&requests, "x-api-key");
    assert!(
        sent.iter()
            .all(|header| *header == Some("constructor-token"))
    );
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_applies_across_transport_tasks() {
    let remote = http_greeter(None).await;
    let credentials = provider(|values| {
        let token = value_of(values, "api_key").unwrap_or_default();
        Ok(headers([("authorization", &format!("Bearer {token}"))]))
    });
    let server = McpServer::http("test", remote.url()).credentials(credentials);
    let server = server.build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    let run = values("api_key", "secret-token");
    greet(&server, &run).await.unwrap();
    let calls = remote.calls("tools/call");
    let expected = Some("Bearer secret-token");
    assert_eq!(sent(&calls, "authorization"), [expected]);
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_serializes_concurrent_calls() {
    // Python lets the second person wait for the first one. Here each person has a connection, so both go on at the same time.
    let gate = Gate::new();
    let door = gate.clone();
    let fake = greeter().on_async("tools/call", move |_| {
        let door = door.clone();
        async move {
            door.pass().await;
            Ok(text_result("Hello!"))
        }
    });
    let server = fake
        .builder()
        .credentials(from_value("x-auth", "auth_token"));
    let server = server.build().unwrap();
    let call = |token: &'static str| {
        let server = server.clone();
        tokio::spawn(async move { greet(&server, &values("auth_token", token)).await })
    };
    let first = call("token-a");
    gate.arrival().await;
    let second = call("token-b");
    gate.arrival().await;
    gate.open();
    assert_eq!(first.await.unwrap().unwrap(), "Hello!");
    assert_eq!(second.await.unwrap().unwrap(), "Hello!");
    let calls = fake.seen("tools/call");
    let tokens = calls.iter().map(|call| call.headers["x-auth"].clone());
    assert_eq!(tokens.collect::<Vec<_>>(), ["token-a", "token-b"]);
    assert_ne!(calls[0].link, calls[1].link);
}

#[tokio::test]
async fn test_header_provider_reading_contextvar_keeps_credential_out_of_arguments() {
    let fake = greeter();
    // The token does not come from the values of the run.
    let vault = Arc::new(Mutex::new("secret-1"));
    let store = Arc::clone(&vault);
    let credentials = provider(move |_| {
        let token = format!("Bearer {}", store.lock().unwrap());
        Ok(headers([("authorization", &token)]))
    });
    let server = fake.builder().credentials(credentials).build().unwrap();
    let tools = server.tools(&Values::new(), None).await.unwrap();
    for (token, city) in [("secret-1", "Seattle"), ("secret-2", "Oslo")] {
        *vault.lock().unwrap() = token;
        let context = agent_framework_core::ToolContext::default();
        let arguments = json!({"name": city});
        run_with(&tools[0], arguments.clone(), context)
            .await
            .unwrap();
        let call = fake.seen("tools/call").pop().unwrap();
        assert_eq!(call.headers["authorization"], format!("Bearer {token}"));
        assert_eq!(call.params["arguments"], arguments);
    }
}
