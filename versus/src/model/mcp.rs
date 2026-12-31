//! A small MCP server below `<url>/mcp/<name>`. It speaks the protocol with the handshake `initialize`, and answers each request with
//! one JSON object.

use serde_json::{Value, json};

use crate::scenario::McpServer;

/// The start of the path of each server.
pub(super) const PATH: &str = "/mcp/";
/// The last protocol with a handshake.
const VERSION: &str = "2025-11-25";
/// No such method. A client that asks for a newer protocol first goes on with `initialize`.
const UNKNOWN_METHOD: i64 = -32601;

/// The status and the body for one message of the client.
pub(super) fn answer(server: &McpServer, message: &Value) -> (u16, Value) {
    let Some(id) = message.get("id") else {
        return (202, json!({}));
    };
    let parameters = message.get("params");
    let parameter = |name: &str| parameters.and_then(|parameters| parameters.get(name));
    let method = message.get("method").and_then(Value::as_str);
    let result = match method.unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": VERSION,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": server.name, "version": "1.0"},
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools(server)}),
        "tools/call" => call(server, parameter("name").and_then(Value::as_str)),
        other => {
            let error =
                json!({"code": UNKNOWN_METHOD, "message": format!("Method not found: {other}")});
            return (200, json!({"jsonrpc": "2.0", "id": id, "error": error}));
        }
    };
    (200, json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn tools(server: &McpServer) -> Vec<Value> {
    let tools = server.tools.iter().map(|tool| {
        json!({"name": tool.name, "description": tool.description, "inputSchema": tool.parameters})
    });
    tools.collect()
}

fn call(server: &McpServer, name: Option<&str>) -> Value {
    let tool = server
        .tools
        .iter()
        .find(|tool| Some(tool.name.as_str()) == name);
    let (text, is_error) = match tool {
        None => ("no such tool", true),
        Some(tool) => match (&tool.result, &tool.error) {
            (_, Some(error)) => (error.as_str(), true),
            (result, None) => (result.as_deref().unwrap_or_default(), false),
        },
    };
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

/// What the record says about a call. The numbers of the trace are random, so only their form stays.
pub(super) fn record(server: &McpServer, message: &Value) -> Option<Value> {
    if message.get("method")? != "tools/call" {
        return None;
    }
    let mut parameters = message.get("params")?.clone();
    if let Some(parent) = parameters.pointer_mut("/_meta/traceparent") {
        let form = |text: &str| text.split('-').map(str::len).collect::<Vec<_>>() == [2, 32, 16, 2];
        *parent = parent.as_str().is_some_and(form).into();
    }
    Some(json!({"server": server.name, "call": parameters}))
}
