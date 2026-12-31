//! Tools of the client and tools of the server.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Tool, join_tools};
use serde_json::{Value, json};

use crate::json::text_of;

/// The tools of the client. The server tells the model about them, and the client runs them.
#[must_use]
pub fn tools_from_json(tools: &[JsonMap]) -> Vec<Tool> {
    let text = |tool: &JsonMap, name: &str| tool.get(name).map_or_else(String::new, text_of);
    let declare = |tool: &JsonMap| {
        let schema = tool.get("parameters").cloned();
        Tool::declaration(
            text(tool, "name"),
            text(tool, "description"),
            schema.unwrap_or_else(|| json!({})),
        )
    };
    tools.iter().map(declare).collect()
}

/// Tells a server about these tools: name, description and schema. The code stays here.
///
/// A tool of a model service is sent as it is.
#[must_use]
pub fn tools_to_json(tools: &[Tool]) -> Vec<Value> {
    tools
        .iter()
        .map(|tool| match tool.runner() {
            agent_framework_core::ToolRunner::Service(json) => Value::Object((**json).clone()),
            _ => json!({
                "name": tool.name(),
                "description": tool.spec().description,
                "parameters": *tool.spec().parameters,
            }),
        })
        .collect()
}

/// The tools to give to a run: those of the server and those of the client.
///
/// Without tools of the client the agent uses its own, and there is nothing to give. The exception is a tool that needs
/// an approval: the run must know it to ask.
///
/// # Errors
///
/// Two tools have the same name. A client cannot replace a tool of the server.
pub fn run_tools(server: &[Tool], client: &[Tool]) -> Result<Option<Vec<Tool>>> {
    if client.is_empty() && !server.iter().any(|tool| tool.spec().needs_approval) {
        return Ok(None);
    }
    let mut tools = server.to_vec();
    join_tools(&mut tools, client)?;
    Ok(Some(tools))
}
