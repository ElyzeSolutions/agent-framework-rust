//! A definition of a tool or a prompt is what the server sent, member by member. A program can compare it with one that somebody reviewed.

use std::num::NonZeroUsize;

use agent_framework_core::Values;
use agent_framework_mcp::{McpError, McpServer};
use serde_json::{Value, json};

use crate::support::http::{HttpServer, Request, Response, legacy_start};

/// A definition with members that the protocol does not know, and with values that a typed reader changes.
fn odd_tool(name: &str) -> Value {
    json!({
        "name": name,
        "title": null,
        "description": "Reads a thing.",
        "inputSchema": {
            "type": "object",
            "properties": {"factor": {"type": "number", "default": 1.0, "maximum": 2e3}},
            "additionalProperties": false,
            "$schema": "https://json-schema.org/draft/2020-12/schema",
        },
        "annotations": {"readOnlyHint": true, "audience": ["model"], "weight": 1.0},
        "execution": {"taskSupport": "forbidden", "speed": "slow"},
        "never_agent": false,
        "_meta": {"vendor/score": 3.0, "agent-framework-rust/definition": {"name": "other"}},
    })
}

fn plain_tool(name: &str) -> Value {
    json!({"name": name, "inputSchema": {"type": "object"}, "_meta": null, "extra": [1, 1.0]})
}

fn odd_prompt() -> Value {
    json!({
        "name": "ask",
        "arguments": [{"name": "who", "required": true, "kind": "person"}],
        "category": {"id": 7.0},
    })
}

/// Two pages of tools and one of prompts.
fn page(request: &Request) -> Option<Value> {
    let is_first = request.body["params"]["cursor"].is_null();
    let mut page = match (request.rpc(), is_first) {
        ("tools/list", true) => {
            json!({"tools": [odd_tool("a"), plain_tool("b")], "nextCursor": "2"})
        }
        ("tools/list", false) => json!({"tools": [odd_tool("c")]}),
        ("prompts/list", _) => json!({"prompts": [odd_prompt()]}),
        _ => return None,
    };
    page["resultType"] = "complete".into();
    // The second question for the first page gets it from the memory.
    page["ttlMs"] = 60_000.into();
    page["cacheScope"] = "private".into();
    Some(page)
}

fn as_event(response: Response) -> Response {
    let mut events = Response::status(200).with("content-type", "text/event-stream; charset=utf-8");
    events.body = format!(
        ": a comment\r\n\r\nevent: message\r\ndata: {}\r\n\r\n",
        response.body
    );
    events
}

async fn serve(is_legacy: bool, as_events: bool) -> HttpServer {
    let capabilities = json!({"tools": {}, "prompts": {}});
    HttpServer::start(move |request| {
        if let Some(page) = page(request) {
            let answer = request.result(page);
            return if as_events { as_event(answer) } else { answer };
        }
        match request.rpc() {
            "server/discover" if !is_legacy => request.result(json!({
                "resultType": "complete",
                "supportedVersions": ["2026-07-28"],
                "capabilities": capabilities,
                "ttlMs": 0,
                "cacheScope": "private",
            })),
            "initialize" => request.result(json!({
                "protocolVersion": "2025-06-18",
                "capabilities": capabilities,
                "serverInfo": {"name": "test", "version": "1"},
            })),
            _ => legacy_start(request).unwrap_or_else(|| Response::status(404)),
        }
    })
    .await
}

/// The texts, so that `1.0` is not the same as `1`.
fn texts<'a>(definitions: impl IntoIterator<Item = &'a Value>) -> Vec<String> {
    definitions.into_iter().map(Value::to_string).collect()
}

#[tokio::test]
async fn a_definition_is_what_the_server_sent() {
    let sent = [odd_tool("a"), plain_tool("b"), odd_tool("c"), odd_prompt()];
    for (is_legacy, as_events) in [(false, false), (false, true), (true, false), (true, true)] {
        let remote = serve(is_legacy, as_events).await;
        let server = McpServer::http("server", remote.url()).build().unwrap();
        let values = Values::new();
        server.connect(&values).await.unwrap();
        for _ in 0..2 {
            let tools = server.remote_tools(&values).await.unwrap();
            let kept = tools
                .iter()
                .map(|tool| Value::Object(tool.definition().clone()))
                .collect::<Vec<_>>();
            assert_eq!(texts(&kept), texts(&sent), "{is_legacy} {as_events}");
            server.reload(&values).await.unwrap();
        }
        let listed = server.list_tools(&values).await.unwrap();
        let listed = listed.into_iter().map(Value::Object).collect::<Vec<_>>();
        assert_eq!(texts(&listed), texts(&sent[..3]));
    }
}

/// The reviewed definitions can come from one version of the protocol.
#[tokio::test]
async fn the_program_can_name_the_version_of_the_protocol() {
    let remote = serve(false, false).await;
    let server = McpServer::http("server", remote.url());
    let server = server.protocol_version("2025-11-25").build().unwrap();
    let facts = server.facts(&Values::new()).await.unwrap();
    // The server chose an older one.
    assert_eq!(facts.protocol_version.as_deref(), Some("2025-06-18"));
    assert!(remote.calls("server/discover").is_empty());
    let start = &remote.calls("initialize")[0];
    assert_eq!(start.body["params"]["protocolVersion"], "2025-11-25");
    server.connect(&Values::new()).await.unwrap();
    let list = &remote.calls("tools/list")[0];
    assert_eq!(list.header("mcp-protocol-version"), Some("2025-06-18"));

    let server = McpServer::http("server", remote.url());
    let server = server.protocol_version("2026-07-28").build().unwrap();
    let facts = server.facts(&Values::new()).await.unwrap();
    assert_eq!(facts.protocol_version.as_deref(), Some("2026-07-28"));
    assert_eq!(remote.calls("initialize").len(), 1);

    let server = McpServer::http("server", remote.url());
    let error = server.protocol_version("1.0").build().unwrap_err();
    assert!(error.message().contains("2026-07-28"), "{error}");
}

/// The list goes out over a way of its own. It has the limits and the errors of the other requests.
#[tokio::test]
async fn a_list_has_the_limits_and_the_errors_of_each_request() {
    for (status, as_events) in [(200, false), (200, true), (503, false), (401, false)] {
        let remote = HttpServer::start(move |request| {
            if request.rpc() != "tools/list" {
                return legacy_start(request).unwrap_or_else(|| Response::status(404));
            }
            match status {
                503 => Response::status(503).with("retry-after", "7"),
                401 => Response::status(401).with("www-authenticate", "Bearer realm=\"x\""),
                _ => {
                    let mut tool = plain_tool("a");
                    tool["description"] = "x".repeat(5000).into();
                    let answer = request.result(json!({"tools": [tool]}));
                    if as_events { as_event(answer) } else { answer }
                }
            }
        })
        .await;
        let server = McpServer::http("server", remote.url())
            .max_response_bytes(NonZeroUsize::new(4096).unwrap())
            .build()
            .unwrap();
        let error = server.connect(&Values::new()).await.unwrap_err();
        let cause = error.downcast_ref::<McpError>().expect("our error");
        let is_right = match (status, as_events) {
            (503, _) => {
                *cause
                    == McpError::Http {
                        status: 503,
                        retry_after: Some("7".into()),
                    }
            }
            (401, _) => matches!(cause, McpError::SignInNeeded { challenge: Some(_) }),
            (_, false) => *cause == McpError::TooLarge { limit: 4096 },
            // The SDK says only that the stream ended.
            (_, true) => true,
        };
        assert!(is_right, "{status} {as_events}: {cause:?}");
    }
}
