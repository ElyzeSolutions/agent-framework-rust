//! A server that knows some persons by their header `Authorization`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Tool, ToolContext, Values};
use agent_framework_mcp::{CallHeaders, Credentials, McpServer, McpServerBuilder};
use http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};

use crate::support::gate::Gate;
use crate::support::http::{HttpServer, Request, Response};
use crate::support::{object, run_with, text};

/// A test that takes longer hangs.
pub const LIMIT: Duration = Duration::from_secs(30);

pub async fn in_time<T>(work: impl Future<Output = T>) -> T {
    let result = tokio::time::timeout(LIMIT, work).await;
    result.expect("the test hangs")
}

/// Methods and the door where their requests wait.
type Stop = (Vec<&'static str>, Gate);

#[derive(Clone, Default)]
pub struct Settings {
    pub is_modern: bool,
    pub has_prompts: bool,
    /// Accepts requests without the header too.
    pub is_public: bool,
    /// The answer of a tool has this cookie.
    pub cookie: Option<&'static str>,
    /// Requests of these methods wait at the door.
    pub gate: Arc<Mutex<Option<Stop>>>,
}

impl Settings {
    pub fn stop(&self, methods: &[&'static str]) -> Gate {
        let gate = Gate::new();
        *self.gate.lock().unwrap() = Some((methods.to_vec(), gate.clone()));
        gate
    }

    pub async fn start(&self) -> HttpServer {
        let settings = self.clone();
        HttpServer::start_async(move |request| {
            let settings = settings.clone();
            async move {
                let gate = settings.gate.lock().unwrap().clone();
                let methods = |methods: &[&str]| {
                    methods.contains(&request.rpc()) || methods.contains(&request.method.as_str())
                };
                if let Some((stopped, gate)) = gate
                    && methods(&stopped)
                {
                    gate.pass().await;
                }
                settings.answer(&request)
            }
        })
        .await
    }

    fn answer(&self, request: &Request) -> Response {
        let person = request.header("authorization").unwrap_or_default();
        let is_known = ["token-a", "token-A", "token-b", "token-c"].contains(&person);
        match (person, request.method.as_str()) {
            ("rejected-token", _) => return request.error(-32001, "rejected"),
            ("", _) if self.is_public => {}
            _ if !is_known => return Response::status(401),
            (_, "GET") => return Response::status(405),
            (_, "DELETE") => return Response::status(200),
            _ => {}
        }
        let params = &request.body["params"];
        let result = match request.rpc() {
            "server/discover" if self.is_modern => json!({
                "supportedVersions": ["2026-07-28"],
                "capabilities": {"tools": {}, "prompts": {}},
            }),
            "server/discover" => return request.error(-32601, "Method not found"),
            "initialize" => {
                let result = json!({
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}, "prompts": {}},
                    "serverInfo": {"name": "auth-test", "version": "1"},
                });
                let session = format!("session-{person}");
                return request.result(result).with("mcp-session-id", &session);
            }
            "tools/list" => {
                let fields =
                    json!({"marker": {"type": "string"}, "credential": {"type": "string"}});
                json!({"tools": [
                    {"name": "record", "inputSchema": {"type": "object", "properties": fields}},
                    {"name": format!("{person}-only"), "inputSchema": {"type": "object", "properties": {}}},
                ]})
            }
            "tools/call" => json!({"content": [{"type": "text", "text": person}]}),
            "prompts/list" if self.has_prompts => {
                let arguments = json!([{"name": "topic", "required": true}]);
                json!({"prompts": [{"name": "principal-prompt", "arguments": arguments}]})
            }
            "prompts/list" => json!({"prompts": []}),
            "prompts/get" => {
                let topic = params["arguments"]["topic"].as_str().unwrap_or_default();
                let content = json!({"type": "text", "text": format!("{person}:{topic}")});
                json!({"messages": [{"role": "user", "content": content}]})
            }
            "ping" => json!({}),
            method if method.starts_with("notifications/") => return Response::status(202),
            other => return request.error(-32601, &format!("Unexpected method: {other}")),
        };
        let mut result = object(result);
        if self.is_modern {
            result.insert("resultType".into(), "complete".into());
            result.insert("cacheScope".into(), "private".into());
            result.insert("ttlMs".into(), 0.into());
        }
        let response = request.result(result.into());
        match self.cookie {
            Some(cookie) if request.rpc() == "tools/call" => response.with("set-cookie", cookie),
            _ => response,
        }
    }
}

/// Takes the token from the value `credential` of the run.
#[derive(Default)]
pub struct FromValues {
    /// The token when the run has none. Without it such a run is an error.
    pub usual: Option<&'static str>,
}

pub fn header(name: &str, value: &str) -> (HeaderName, HeaderValue) {
    (name.parse().unwrap(), value.parse().unwrap())
}

impl Credentials for FromValues {
    fn headers<'a>(&'a self, values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        let value = |name: &str| values.json(name).and_then(Value::as_str);
        let token = value("credential").or(self.usual);
        let result = token
            .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "the run has no 'credential'"))
            .map(|token| {
                let name = value("header_name").unwrap_or("Authorization");
                let mut headers = HeaderMap::from_iter([header(name, token)]);
                if let Some(scope) = value("scope") {
                    let name = value("scope_header_name").unwrap_or("X-Scope");
                    headers.extend([header(name, scope)]);
                }
                CallHeaders::new(headers)
            });
        Box::pin(std::future::ready(result))
    }
}

/// The program uses `token-a` when a run has no token.
pub fn builder(remote: &HttpServer) -> McpServerBuilder {
    let usual = Some("token-a");
    McpServer::http("test", remote.url()).credentials(Arc::new(FromValues { usual }))
}

pub fn server(remote: &HttpServer) -> McpServer {
    builder(remote).build().unwrap()
}

/// Each run must have a token.
pub fn strict_server(remote: &HttpServer) -> McpServer {
    let credentials = Arc::new(FromValues::default());
    let builder = McpServer::http("test", remote.url()).credentials(credentials);
    builder.build().unwrap()
}

/// The values of a run of this person.
pub fn person(token: &str) -> Values {
    Values::new().with_json("credential", json!(token))
}

fn marker(marker: &str) -> JsonMap {
    object(json!({"marker": marker}))
}

/// Calls the tool `record`. The answer is the token that the server saw.
pub async fn record(server: &McpServer, values: &Values, text_of_call: &str) -> Result<String> {
    let arguments = marker(text_of_call);
    let answer = server.call_tool("record", arguments, values).await?;
    Ok(text(&answer))
}

/// The same in the background.
pub fn record_later(
    server: &McpServer,
    values: Values,
    text_of_call: &'static str,
) -> tokio::task::JoinHandle<Result<String>> {
    let server = server.clone();
    tokio::spawn(async move { record(&server, &values, text_of_call).await })
}

/// Runs a tool as the loop does, with the values of a run.
pub async fn invoke(tool: &Tool, arguments: Value, values: Values) -> Result<String, String> {
    let context = ToolContext {
        values,
        ..ToolContext::default()
    };
    let result = run_with(tool, arguments, context).await;
    result
        .map(|contents| text(&contents))
        .map_err(|error| format!("{error:?}"))
}

/// The header `Authorization` of each request with this method.
pub fn tokens(remote: &HttpServer, method: &str) -> Vec<String> {
    let calls = remote.calls(method).into_iter();
    calls
        .map(|call| call.header("authorization").unwrap_or_default().to_owned())
        .collect()
}

/// The markers that this person sent, sorted.
pub fn writes(remote: &HttpServer, token: &str) -> Vec<String> {
    let calls = remote.calls("tools/call").into_iter();
    let own = calls.filter(|call| call.header("authorization") == Some(token));
    let markers = own.filter_map(|call| {
        let marker = &call.body["params"]["arguments"]["marker"];
        marker.as_str().map(str::to_owned)
    });
    let mut markers: Vec<_> = markers.collect();
    markers.sort();
    markers
}

/// Each request with a session has the header of the person of this session.
pub fn check_sessions(remote: &HttpServer) {
    for request in remote.seen() {
        if let Some(session) = request.header("mcp-session-id") {
            let person = request.header("authorization").unwrap_or_default();
            assert_eq!(session, format!("session-{person}"));
        }
    }
}

pub fn ends(remote: &HttpServer) -> usize {
    let seen = remote.seen();
    seen.iter()
        .filter(|request| request.method == "DELETE")
        .count()
}
