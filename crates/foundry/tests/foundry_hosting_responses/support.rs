//! Helpers for a toolbox that says who called it.

use agent_framework_core::types::{Content, Error, JsonMap};
use agent_framework_core::{Tool, ToolError, Values};
use agent_framework_foundry::FoundryToolbox;
use serde_json::{Value, json};

use crate::mcp_http::Request;
use crate::toolboxes::{CALL_ID, Remote, invoke, ruled};

/// The tool of most tests.
pub const DOCS: &str = "learn___microsoft_docs_search";

/// The tool [`DOCS`] with this rule for approvals.
pub fn docs(rule: impl Into<Value>) -> Value {
    ruled(DOCS, rule.into())
}

/// The id of the call in the request, or `none`.
pub fn caller(request: &Request) -> &str {
    request.header(CALL_ID).unwrap_or("none")
}

/// The result of a tool or a prompt with this text.
pub fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

/// Tools, prompts and skills say the id of the call from now on.
pub fn echo(remote: &Remote) {
    remote.answer("initialize", |request| {
        let session = format!("session-{}", caller(request));
        let response = request.result(json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {"tools": {}, "prompts": {}, "resources": {}},
            "serverInfo": {"name": "test", "version": "1"},
        }));
        response.with("mcp-session-id", &session)
    });
    remote.answer("tools/call", |request| {
        request.result(json!({"content": [text(caller(request))]}))
    });
    remote.answer("prompts/list", |request| {
        request.result(json!({"prompts": [{"name": "request-prompt"}]}))
    });
    remote.answer("prompts/get", |request| {
        let message = json!({"role": "user", "content": text(caller(request))});
        request.result(json!({"messages": [message]}))
    });
    remote.answer("resources/read", |request| {
        let uri = &request.body["params"]["uri"];
        let text = if uri == "skill://index.json" {
            json!({"skills": [{
                "name": "loopback-skill",
                "description": "Says who called.",
                "type": "skill-md",
                "url": "skill://loopback-skill/SKILL.md",
            }]})
            .to_string()
        } else {
            format!("# Loopback skill\n\nCall ID: {}", caller(request))
        };
        request.result(json!({"contents": [{"uri": uri, "text": text}]}))
    });
}

/// A toolbox that gives its prompts too.
pub fn with_prompts(remote: &Remote) -> FoundryToolbox {
    let builder = remote.builder().server(|server| server.load_prompts(true));
    builder.build().unwrap()
}

/// Calls a tool without a model.
pub async fn call(
    toolbox: &FoundryToolbox,
    name: &str,
    values: &Values,
) -> Result<Vec<Content>, Error> {
    let call = toolbox.server().call_tool(name, JsonMap::new(), values);
    call.await
}

/// The texts of the contents.
pub fn texts(contents: &[Content]) -> Vec<&str> {
    let texts = contents.iter();
    texts.map(|content| content.as_text().unwrap()).collect()
}

/// The text of the failure of this tool.
pub async fn refusal(tool: &Tool, values: &Values) -> String {
    match invoke(tool, values).await {
        Err(ToolError::Failed(error)) => error.message().to_owned(),
        other => panic!("{other:?}"),
    }
}

/// The tool with this name.
pub fn named(tools: &[Tool], name: &str) -> Tool {
    let mut tools = tools.iter();
    tools.find(|tool| tool.name() == name).unwrap().clone()
}
