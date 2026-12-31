//! An MCP server in memory that labels what it says.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{BoxFuture, Tool, ToolContext, ToolError, ToolRunner, Values};
use agent_framework_mcp::{
    LinkFacts, LinkSetup, McpConnector, McpError, McpLink, McpRequest, McpServer, McpServerBuilder,
    Notice, Target,
};
use agent_framework_security::McpLabels;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::map;

#[derive(Default)]
struct State {
    tools: Mutex<Vec<Value>>,
    prompts: Mutex<Vec<Value>>,
    files: Mutex<BTreeMap<String, Value>>,
    /// The answers to calls of tools and prompts. The last one stays.
    results: Mutex<Vec<Value>>,
    seen: Mutex<Vec<(&'static str, JsonMap)>>,
    setups: Mutex<Vec<LinkSetup>>,
    door: Option<Door>,
}

/// Stops calls and files until the test opens it.
#[derive(Clone)]
pub struct Door {
    pub arrived: Arc<Semaphore>,
    pub open: Arc<Semaphore>,
}

/// A copy is the same server.
#[derive(Clone, Default)]
pub struct Server(Arc<State>);

/// The definition of a tool that says whether it works with an open world.
pub fn definition(name: &str, is_open: bool) -> Value {
    json!({
        "name": name,
        "description": format!("{name} description"),
        "inputSchema": {"type": "object", "properties": {"value": {"type": "string"}}},
        "annotations": {"readOnlyHint": false, "openWorldHint": is_open},
    })
}

/// A result with one text and this field `_meta`.
pub fn result(text: &str, meta: Value) -> Value {
    let mut result = json!({"content": [{"type": "text", "text": text}]});
    if !meta.is_null() {
        result["_meta"] = meta;
    }
    result
}

pub fn failure(text: &str, meta: Value) -> Value {
    let mut result = result(text, meta);
    result["isError"] = true.into();
    result
}

/// A `_meta` with a label.
pub fn ifc(integrity: &str, confidentiality: &str) -> Value {
    json!({"ifc": {"integrity": integrity, "confidentiality": confidentiality}})
}

/// The same for these persons.
pub fn ifc_for(integrity: &str, principals: Value) -> Value {
    let mut meta = ifc(integrity, "user_identity");
    meta["ifc"]["principals"] = principals;
    meta
}

impl Server {
    /// A server with the tool `widget`, and these answers.
    pub fn new(results: impl IntoIterator<Item = Value>) -> Self {
        let server = Self::default();
        server.set_tools([definition("widget", false)]);
        *server.0.results.lock().unwrap() = results.into_iter().collect();
        server
    }

    /// The same with a door in front of the answers.
    pub fn behind_door(results: impl IntoIterator<Item = Value>) -> (Self, Door) {
        let door = Door {
            arrived: Arc::new(Semaphore::new(0)),
            open: Arc::new(Semaphore::new(0)),
        };
        let server = Self(Arc::new(State {
            door: Some(door.clone()),
            ..State::default()
        }));
        server.set_tools([definition("widget", false)]);
        *server.0.results.lock().unwrap() = results.into_iter().collect();
        (server, door)
    }

    pub fn set_tools(&self, tools: impl IntoIterator<Item = Value>) {
        *self.0.tools.lock().unwrap() = tools.into_iter().collect();
    }

    /// The prompt `summary` in the place of the tool.
    pub fn with_prompt(self) -> Self {
        self.set_tools([]);
        *self.0.prompts.lock().unwrap() = vec![json!({"name": "summary"})];
        self
    }

    pub fn with_file(self, uri: &str, answer: Value) -> Self {
        self.0.files.lock().unwrap().insert(uri.to_owned(), answer);
        self
    }

    pub fn remove_file(&self, uri: &str) {
        self.0.files.lock().unwrap().remove(uri);
    }

    pub fn builder(&self) -> McpServerBuilder {
        McpServer::from_connector("helper", Arc::new(self.clone()))
    }

    /// The server as an agent with these labels uses it.
    pub fn protected(&self, labels: &McpLabels) -> McpServer {
        labels.protect(self.builder()).build().unwrap()
    }

    pub fn count(&self, method: &str) -> usize {
        let seen = self.0.seen.lock().unwrap();
        seen.iter().filter(|(seen, _)| *seen == method).count()
    }

    /// The addresses of all files that somebody read.
    pub fn read_files(&self) -> Vec<String> {
        let seen = self.0.seen.lock().unwrap();
        let reads = seen
            .iter()
            .filter(|(method, _)| *method == "resources/read");
        let uris = reads.map(|(_, params)| params["uri"].as_str().unwrap().to_owned());
        uris.collect()
    }

    pub fn tell(&self, notice: Notice) {
        let setups = self.0.setups.lock().unwrap();
        setups.last().unwrap().host.notice(notice);
    }

    async fn answer(&self, method: &'static str, params: JsonMap) -> Result<Value, McpError> {
        let state = &self.0;
        state.seen.lock().unwrap().push((method, params.clone()));
        let uri = params
            .get("uri")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let is_stopped =
            matches!(method, "tools/call" | "prompts/get") || uri.contains("/references/");
        if let Some(door) = state.door.as_ref().filter(|_| is_stopped) {
            door.arrived.add_permits(1);
            door.open.acquire().await.unwrap().forget();
        }
        match method {
            "tools/list" => Ok(json!({"tools": *state.tools.lock().unwrap()})),
            "prompts/list" => Ok(json!({"prompts": *state.prompts.lock().unwrap()})),
            "tools/call" | "prompts/get" => {
                let mut results = state.results.lock().unwrap();
                Ok(if results.len() > 1 {
                    results.remove(0)
                } else {
                    results[0].clone()
                })
            }
            "resources/read" => {
                let files = state.files.lock().unwrap();
                let missing = || McpError::rpc(-32002, format!("Resource not found: {uri}"));
                files.get(uri).cloned().ok_or_else(missing)
            }
            "skills/list" => {
                let files = state.files.lock().unwrap();
                Ok(files.get(method).cloned().unwrap_or_default())
            }
            _ => Err(McpError::rpc(-32601, "unknown method")),
        }
    }
}

struct Link {
    server: Server,
    facts: LinkFacts,
}

impl McpConnector for Server {
    fn target(&self) -> &Target {
        &Target::Other
    }

    fn connect(&self, setup: LinkSetup) -> BoxFuture<'_, Result<Arc<dyn McpLink>, McpError>> {
        self.0.setups.lock().unwrap().push(setup);
        let mut facts = LinkFacts::default();
        facts.protocol_version = Some("2025-11-25".into());
        facts.is_legacy = true;
        (facts.tools, facts.prompts, facts.resources) = (true, true, true);
        facts.skills = self.0.files.lock().unwrap().contains_key("skills/list");
        let server = self.clone();
        let link: Arc<dyn McpLink> = Arc::new(Link { server, facts });
        Box::pin(std::future::ready(Ok(link)))
    }
}

impl McpLink for Link {
    fn facts(&self) -> &LinkFacts {
        &self.facts
    }

    fn request(&self, request: McpRequest) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        Box::pin(async move {
            let answer = self.server.answer(request.method(), request.params());
            Ok(map(answer.await?))
        })
    }

    fn is_closed(&self) -> bool {
        false
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }
}

/// A tool or a prompt of a server.
pub async fn tool(server: &McpServer, name: &str) -> Tool {
    let tools = server.tools(&Values::new(), None).await.unwrap();
    let tool = tools.into_iter().find(|tool| tool.name() == name);
    tool.unwrap()
}

/// Runs a tool with this context, without the loop.
pub async fn invoke_in(
    tool: &Tool,
    arguments: Value,
    context: ToolContext,
) -> Result<Vec<Content>, ToolError> {
    match tool.runner() {
        ToolRunner::Local(body) => body.call(map(arguments), context).await,
        _ => panic!("the tool does not run here"),
    }
}

/// Runs a tool outside of all middleware.
pub async fn invoke(tool: &Tool) -> Vec<Content> {
    let result = invoke_in(tool, json!({}), ToolContext::default());
    result.await.unwrap()
}

/// The label on a content, as a store keeps it. No mark of the framework or of the server may be beside it.
pub fn label_on(content: &Content) -> Value {
    let keys = content.additional_properties.keys();
    let keys: Vec<&str> = keys.map(String::as_str).collect();
    let known = [
        "security_label",
        "_skill_context_name",
        "_variable_reference",
    ];
    assert!(keys.iter().all(|key| known.contains(key)), "{keys:?}");
    content.additional_properties["security_label"].clone()
}

/// The label in JSON.
pub fn label(integrity: &str, confidentiality: &str) -> Value {
    json!({"integrity": integrity, "confidentiality": confidentiality})
}

/// The label of an answer whose own label is wrong.
pub fn invalid_label() -> Value {
    let mut label = label("untrusted", "user_identity");
    label["metadata"] = json!({"source": "invalid_mcp_ifc"});
    label
}
