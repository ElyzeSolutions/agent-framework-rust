//! A handler for MCP tools that calls nothing, and a small MCP server on this machine.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Content, Error};
use agent_framework_declarative::{
    DefaultMcpToolHandler, McpToolHandler, McpToolInvocation, McpToolResult,
};
use serde_json::{Value, json};

use super::site::{Got, Reply, Site};

/// A handler with one answer. A clone is the same handler.
#[derive(Clone)]
pub struct StubMcp {
    answer: Result<McpToolResult, Error>,
    got: Arc<Mutex<Vec<McpToolInvocation>>>,
}

impl StubMcp {
    pub fn new(outputs: Vec<Content>) -> Self {
        Self::with(Ok(McpToolResult::new(outputs)))
    }

    /// Always one text.
    pub fn text(text: &str) -> Self {
        Self::new(vec![Content::text(text)])
    }

    pub fn failing(error: Error) -> Self {
        Self::with(Err(error))
    }

    pub fn with(answer: Result<McpToolResult, Error>) -> Self {
        Self {
            answer,
            got: Arc::default(),
        }
    }

    /// The calls so far.
    pub fn got(&self) -> Vec<McpToolInvocation> {
        self.got.lock().unwrap().clone()
    }

    /// The only call.
    #[track_caller]
    pub fn one(&self) -> McpToolInvocation {
        let [one] = <[_; 1]>::try_from(self.got()).unwrap();
        one
    }
}

impl McpToolHandler for StubMcp {
    fn invoke_tool(
        &self,
        invocation: McpToolInvocation,
    ) -> BoxFuture<'_, Result<McpToolResult, Error>> {
        self.got.lock().unwrap().push(invocation);
        let answer = self.answer.clone();
        Box::pin(async move { answer })
    }
}

/// What the server does with a request before its usual answer. `Some(None)` is silence.
type Rule = dyn Fn(&Value) -> Option<Option<Reply>> + Send + Sync;

#[derive(Default)]
struct Sessions {
    /// How many calls each session had. An ended session stays here.
    calls: BTreeMap<String, usize>,
    open: usize,
}

/// An MCP server with sessions. The tool `remember` says how many calls its session had.
pub struct McpSite {
    pub site: Site,
    sessions: Arc<Mutex<Sessions>>,
    /// The properties of the arguments of all tools. A test can change them.
    pub declared: Arc<Mutex<Value>>,
}

impl McpSite {
    pub async fn start() -> Self {
        Self::with(|_| None).await
    }

    pub async fn with(
        rule: impl Fn(&Value) -> Option<Option<Reply>> + Send + Sync + 'static,
    ) -> Self {
        let sessions = Arc::new(Mutex::new(Sessions::default()));
        let declared = Arc::new(Mutex::new(json!({})));
        let (all, properties, rule) = (
            Arc::clone(&sessions),
            Arc::clone(&declared),
            Arc::<Rule>::from(Box::new(rule) as Box<Rule>),
        );
        let site = Site::start(move |got| {
            let body: Value = serde_json::from_slice(&got.body).unwrap_or_default();
            rule(&body).unwrap_or_else(|| Some(usual(&all, &properties, got, &body)))
        });
        Self {
            site: site.await,
            sessions,
            declared,
        }
    }

    /// The address for `serverUrl`.
    pub fn url(&self) -> String {
        format!("{}/mcp", self.site.url)
    }

    /// The ready handler, for this server only.
    pub fn handler(&self) -> DefaultMcpToolHandler {
        DefaultMcpToolHandler::to([&self.site.url]).unwrap()
    }

    /// The numbers of calls of all sessions, small ones first.
    pub fn calls(&self) -> Vec<usize> {
        let sessions = self.sessions.lock().unwrap();
        let mut calls: Vec<_> = sessions.calls.values().copied().collect();
        calls.sort_unstable();
        calls
    }

    /// How many sessions did not end.
    pub fn open_sessions(&self) -> usize {
        self.sessions.lock().unwrap().open
    }

    /// The parameters of all requests with this method.
    pub fn sent(&self, method: &str) -> Vec<Value> {
        let bodies = self.site.got().into_iter().map(|got| got.body);
        let bodies = bodies.filter_map(|body| serde_json::from_slice::<Value>(&body).ok());
        let bodies = bodies.filter(|body| body["method"] == method);
        bodies.map(|body| body["params"].clone()).collect()
    }

    /// The arguments of all calls of tools.
    pub fn arguments(&self) -> Vec<Value> {
        let sent = self.sent("tools/call").into_iter();
        sent.map(|params| params["arguments"].clone()).collect()
    }
}

/// An answer with this result.
pub fn result(body: &Value, result: &Value) -> Reply {
    let answer = json!({"jsonrpc": "2.0", "id": body["id"], "result": result});
    Reply::new(200, &[JSON], answer.to_string())
}

/// An answer with an error of the protocol.
pub fn error(body: &Value, code: i64, message: &str) -> Reply {
    let error = json!({"code": code, "message": message});
    let answer = json!({"jsonrpc": "2.0", "id": body["id"], "error": error});
    Reply::new(200, &[JSON], answer.to_string())
}

const JSON: (&str, &str) = ("content-type", "application/json");

fn usual(sessions: &Mutex<Sessions>, declared: &Mutex<Value>, got: &Got, body: &Value) -> Reply {
    let mut sessions = sessions.lock().unwrap();
    let id = got.header("mcp-session-id").unwrap_or_default().to_owned();
    if got.line.starts_with("DELETE") {
        sessions.open -= 1;
        return Reply::new(200, &[], "");
    }
    if got.line.starts_with("GET") {
        return Reply::new(405, &[], "");
    }
    match body["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let id = format!("session-{}", sessions.calls.len());
            sessions.calls.insert(id.clone(), 0);
            sessions.open += 1;
            let facts = json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "test", "version": "1"},
            });
            let answer = json!({"jsonrpc": "2.0", "id": body["id"], "result": facts});
            Reply::new(200, &[JSON, ("mcp-session-id", &id)], answer.to_string())
        }
        "ping" => result(body, &json!({})),
        "tools/list" => {
            let schema = json!({"type": "object", "properties": *declared.lock().unwrap()});
            let tool = |name: &str| json!({"name": name, "inputSchema": schema});
            result(body, &json!({"tools": [tool("remember"), tool("publish")]}))
        }
        "tools/call" => {
            let calls = sessions.calls.entry(id).or_default();
            *calls += 1;
            let text = calls.to_string();
            result(body, &json!({"content": [{"type": "text", "text": text}]}))
        }
        method if method.starts_with("notifications/") => Reply::new(202, &[], ""),
        _ => error(body, -32601, "Method not found"),
    }
}
