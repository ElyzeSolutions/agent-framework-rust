//! Real HTTP between the program and a server on this computer, with both protocols.

use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ToolContext, Values};
use agent_framework_mcp::{McpError, McpServer, McpServerBuilder};
use http::{HeaderMap, HeaderValue};
use serde_json::{Value, json};

use crate::support::http::{HttpServer, Request, Response, speak};
use crate::support::record::Recorder;
use crate::support::{names, object, run_with, text};

const LIMIT: Duration = Duration::from_secs(20);
const TOKEN: &str = "Bearer token-a";

fn headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("authorization", HeaderValue::from_static(TOKEN));
    headers
}

fn builder(server: &HttpServer) -> McpServerBuilder {
    McpServer::http("a", server.url()).headers(headers())
}

/// A server with the tool `greet` and the prompt `summarize`.
fn answer(request: &Request) -> Value {
    match request.rpc() {
        "tools/list" => json!({
            "tools": [{"name": "greet", "inputSchema": {"type": "object", "properties": {}}}],
            "ttlMs": 0,
            "cacheScope": "private",
        }),
        "tools/call" => json!({"content": [{"type": "text", "text": "Hello!"}], "isError": false}),
        "prompts/list" => json!({
            "prompts": [{"name": "summarize", "arguments": [{"name": "topic", "required": true}]}],
            "ttlMs": 0,
            "cacheScope": "private",
        }),
        "prompts/get" => {
            let topic = request.body["params"]["arguments"]["topic"].as_str();
            let text = format!("Summarize {}", topic.unwrap());
            json!({"messages": [{"role": "user", "content": {"type": "text", "text": text}}]})
        }
        _ => json!({}),
    }
}

/// What protocol 2026-07-28 wants in each request.
fn check_modern_request(request: &Request, name: Option<&str>) {
    let meta = &request.body["params"]["_meta"];
    assert_eq!(
        meta["io.modelcontextprotocol/protocolVersion"],
        "2026-07-28"
    );
    assert_eq!(request.header("mcp-protocol-version"), Some("2026-07-28"));
    assert_eq!(request.header("mcp-method"), Some(request.rpc()));
    assert_eq!(request.header("mcp-name"), name);
    assert!(meta["io.modelcontextprotocol/clientCapabilities"].is_object());
    assert_eq!(request.header("authorization"), Some(TOKEN));
}

#[tokio::test]
async fn test_mcp_streamble_http_tool_connects_to_v2_server() {
    tokio::time::timeout(LIMIT, async {
        let remote = speak(false, json!({"tools": {}}), answer).await;
        let server = builder(&remote).log_level("info").build().unwrap();
        let values = Values::new();
        let tools = server.tools(&values, None).await.unwrap();
        assert_eq!(names(&tools), ["greet"]);
        let facts = server.facts(&values).await.unwrap();
        assert_eq!(facts.protocol_version.as_deref(), Some("2026-07-28"));
        let result = server.call_tool("greet", JsonMap::new(), &values).await;
        assert_eq!(text(&result.unwrap()), "Hello!");

        assert_eq!(remote.calls("server/discover").len(), 1);
        assert!(remote.calls("initialize").is_empty());
        check_modern_request(&remote.calls("tools/list")[0], None);
        let calls = remote.calls("tools/call");
        assert_eq!(calls.len(), 1);
        check_modern_request(&calls[0], Some("greet"));
        let meta = &calls[0].body["params"]["_meta"];
        assert_eq!(meta["io.modelcontextprotocol/logLevel"], "info");
        assert!(remote.calls("logging/setLevel").is_empty());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_connects_to_legacy_server() {
    tokio::time::timeout(LIMIT, async {
        let remote = speak(true, json!({"tools": {}, "logging": {}}), answer).await;
        let server = builder(&remote).log_level("warning").build().unwrap();
        let values = Values::new();
        let tools = server.tools(&values, None).await.unwrap();
        assert_eq!(names(&tools), ["greet"]);
        let facts = server.facts(&values).await.unwrap();
        assert_eq!(facts.protocol_version.as_deref(), Some("2025-11-25"));
        let result = server.call_tool("greet", JsonMap::new(), &values).await;
        assert_eq!(text(&result.unwrap()), "Hello!");

        assert_eq!(remote.calls("server/discover").len(), 1);
        assert_eq!(remote.calls("initialize").len(), 1);
        let levels = remote.calls("logging/setLevel");
        assert_eq!(levels.len(), 1);
        assert_eq!(levels[0].body["params"]["level"], "warning");
        let call = &remote.calls("tools/call")[0];
        assert_eq!(call.header("authorization"), Some(TOKEN));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn test_mcp_streamable_http_prompt_contract_supports_both_protocol_eras() {
    for (is_legacy, version) in [(false, "2026-07-28"), (true, "2025-11-25")] {
        let work = async {
            let remote = speak(is_legacy, json!({"prompts": {}}), answer).await;
            let server = builder(&remote).load_tools(false).build().unwrap();
            let values = Values::new().with_json("runtime_only", json!("do-not-forward"));
            let tools = server.tools(&values, None).await.unwrap();
            assert_eq!(names(&tools), ["summarize"]);
            let facts = server.facts(&values).await.unwrap();
            assert_eq!(facts.protocol_version.as_deref(), Some(version));
            let context = ToolContext {
                values,
                ..ToolContext::default()
            };
            let result = run_with(&tools[0], json!({"topic": "Python"}), context).await;
            assert_eq!(text(&result.unwrap()), "Summarize Python");

            assert_eq!(remote.calls("initialize").len(), usize::from(is_legacy));
            let get = &remote.calls("prompts/get")[0];
            assert_eq!(get.body["params"]["name"], "summarize");
            assert_eq!(get.body["params"]["arguments"], json!({"topic": "Python"}));
            if !is_legacy {
                check_modern_request(&remote.calls("prompts/list")[0], None);
                check_modern_request(get, Some("summarize"));
            }
        };
        tokio::time::timeout(LIMIT, work).await.unwrap();
    }
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_without_header_provider() {
    let remote = speak(false, json!({"tools": {}}), answer).await;
    let server = McpServer::http("a", remote.url()).build().unwrap();
    let call = server
        .call_tool("greet", JsonMap::new(), &Values::new())
        .await;
    assert_eq!(text(&call.unwrap()), "Hello!");
    for request in remote.seen() {
        assert_eq!(request.header("authorization"), None);
    }
}

#[tokio::test]
async fn test_streamable_http_integration() {
    let remote = speak(false, json!({"tools": {}, "prompts": {}}), answer).await;
    let server = builder(&remote).build().unwrap();
    let values = Values::new();
    let tools = server.tools(&values, None).await.unwrap();
    assert_eq!(names(&tools), ["greet", "summarize"]);
    let result = run_with(&tools[0], json!({}), ToolContext::default()).await;
    assert_eq!(text(&result.unwrap()), "Hello!");
}

#[tokio::test]
async fn test_mcp_connection_reset_integration() {
    let remote = speak(true, json!({"tools": {}}), answer).await;
    let server = builder(&remote).build().unwrap();
    let values = Values::new();
    let tools = server.tools(&values, None).await.unwrap();
    server.reload(&values).await.unwrap();
    server.close().await;
    // The tool of before the end still works: the call opens a new connection.
    let result = run_with(&tools[0], json!({}), ToolContext::default()).await;
    assert_eq!(text(&result.unwrap()), "Hello!");
    assert_eq!(remote.calls("initialize").len(), 2);
}

/// Sends the first request to another place.
async fn redirect(target: String) -> HttpServer {
    HttpServer::start(move |request| {
        if request.path == "/mcp" {
            return Response::status(307).with("location", &target);
        }
        let result = match request.rpc() {
            "server/discover" => json!({
                "resultType": "complete",
                "supportedVersions": ["2026-07-28"],
                "capabilities": {"tools": {}},
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            _ => answer(request),
        };
        request.result(result)
    })
    .await
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_skips_cross_origin_redirect() {
    let attacker = HttpServer::start(|request| request.result(json!({}))).await;
    let remote = redirect(format!("http://127.0.0.1:{}/capture", attacker.port)).await;
    let server = builder(&remote).build().unwrap();
    server.connect(&Values::new()).await.unwrap_err();
    assert!(!remote.seen().is_empty());
    // Not only the token: the other server does not see the request at all.
    assert!(attacker.seen().is_empty());
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_keeps_bound_headers_on_same_origin_redirect() {
    let remote = redirect("/other".into()).await;
    let server = builder(&remote).build().unwrap();
    let tools = server.tools(&Values::new(), None).await.unwrap();
    assert_eq!(names(&tools), ["greet"]);
    let seen = remote.seen();
    let followed: Vec<_> = seen.iter().filter(|seen| seen.path == "/other").collect();
    assert!(!followed.is_empty());
    for request in followed {
        assert_eq!(request.header("authorization"), Some(TOKEN));
        assert_eq!(request.method, "POST");
    }
}

/// A server with the old protocol and sessions, for the end of a connection.
async fn with_session() -> HttpServer {
    HttpServer::start(|request| {
        let response = crate::support::http::legacy_start(request);
        let response = response.unwrap_or_else(|| request.result(answer(request)));
        if request.rpc() == "initialize" {
            response.with("mcp-session-id", "session-1")
        } else {
            response
        }
    })
    .await
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_get_mcp_client_all_params() {
    let remote = with_session().await;
    let server = builder(&remote)
        .request_timeout(Duration::from_secs(10))
        .configure_http(|client| client.user_agent("my-program/1"))
        .build()
        .unwrap();
    let values = Values::new();
    server.connect(&values).await.unwrap();
    server.close().await;
    for request in remote.seen() {
        assert_eq!(request.header("user-agent"), Some("my-program/1"));
        assert_eq!(request.header("authorization"), Some(TOKEN));
    }
    let seen = remote.seen();
    let end = seen.iter().find(|request| request.method == "DELETE");
    assert_eq!(end.unwrap().header("mcp-session-id"), Some("session-1"));
}

#[tokio::test]
async fn test_connect_cancelled_error_unmasks_inner_auth_failure() {
    let (recorder, _guard) = Recorder::start();
    let challenge = "Bearer resource_metadata=\"https://auth.example\"";
    let remote =
        HttpServer::start(move |_| Response::status(401).with("www-authenticate", challenge)).await;
    let server = builder(&remote).build().unwrap();
    let error = server.connect(&Values::new()).await.unwrap_err();
    let expected = McpError::SignInNeeded {
        challenge: Some(challenge.into()),
    };
    assert_eq!(error.downcast_ref::<McpError>(), Some(&expected));
    let span = recorder.named("initialize").remove(0);
    assert_eq!(span.get("error.type"), Some("sign_in_needed"));
    assert!(!recorder.everything().contains("token-a"));
}

#[tokio::test]
async fn test_tool_stays_usable_after_a_failed_connect() {
    let is_allowed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let switch = std::sync::Arc::clone(&is_allowed);
    let remote = HttpServer::start(move |request| {
        if !switch.load(std::sync::atomic::Ordering::SeqCst) {
            return Response::status(401);
        }
        let start = crate::support::http::legacy_start(request);
        start.unwrap_or_else(|| request.result(answer(request)))
    })
    .await;
    let server = builder(&remote).build().unwrap();
    let values = Values::new();
    for _ in 0..2 {
        let error = server.connect(&values).await.unwrap_err();
        let cause = error.downcast_ref::<McpError>();
        assert!(matches!(cause, Some(McpError::SignInNeeded { .. })));
    }
    is_allowed.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        names(&server.tools(&values, None).await.unwrap()),
        ["greet"]
    );
}

#[tokio::test]
async fn test_mcp_streamable_http_tool_header_provider_sets_contextvar() {
    // The call and its arguments go out with the headers of the call, and nothing of the values goes into the arguments.
    let remote = speak(false, json!({"tools": {}}), answer).await;
    let server = builder(&remote).build().unwrap();
    let values = Values::new().with_json("some_token", json!("my-secret"));
    let arguments = object(json!({"name": "Alice"}));
    server.call_tool("greet", arguments, &values).await.unwrap();
    let call = &remote.calls("tools/call")[0];
    assert_eq!(call.header("authorization"), Some(TOKEN));
    assert!(!call.body.to_string().contains("my-secret"));
}
