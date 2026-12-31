//! What Foundry wants to be different in a request.

use agent_framework_core::ChatRequest;
use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_openai::request::{Dialect, RequestBody};
use serde_json::{Value, json};

use super::reasoning::replay;
use crate::project::wrong;

const ENCRYPTED: &str = "reasoning.encrypted_content";

/// The rules for a model of a project.
pub(super) struct Models;

impl Dialect for Models {
    fn takes_rich_output(&self) -> bool {
        false
    }

    fn reasoning_item(&self, id: &str, parts: &[&Content]) -> Option<JsonMap> {
        replay(id, parts)
    }

    fn service_tool(&self, tool: JsonMap) -> Result<JsonMap> {
        service_tool(tool)
    }

    fn finish(&self, body: &mut RequestBody, request: &ChatRequest) -> Result<()> {
        clean_include(body, request);
        Ok(())
    }
}

/// Foundry gives reasoning back without encryption, and some of its models refuse the question for the encrypted form. So only the
/// program can ask for it.
pub(crate) fn clean_include(body: &mut RequestBody, request: &ChatRequest) {
    let extra = &request.options.extra;
    let own = extra.get("include");
    let own = [
        own,
        extra.get("extra_body").and_then(|it| it.get("include")),
    ];
    let is_asked = |list: &Value| {
        let list = list.as_array().into_iter().flatten();
        list.into_iter().any(|name| name == ENCRYPTED)
    };
    if own.into_iter().flatten().any(is_asked) {
        return;
    }
    if let Some(Value::Array(include)) = body.fields.get_mut("include") {
        include.retain(|name| name != ENCRYPTED);
        if include.is_empty() {
            body.fields.remove("include");
        }
    }
}

/// Cleans a tool that Foundry runs. A tool that comes from an agent of the service has fields that a request must not have.
pub(crate) fn service_tool(mut tool: JsonMap) -> Result<JsonMap> {
    let Some(kind) = tool.get("type") else {
        return Ok(tool);
    };
    let kind = kind.as_str().unwrap_or_default().to_owned();
    if kind == "function" || kind == "custom" {
        return Ok(tool);
    }
    tool.remove("name");
    tool.remove("description");
    let is_filled = |key: &str| match tool.get(key) {
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(list)) => !list.is_empty(),
        _ => false,
    };
    match kind.as_str() {
        "file_search" if !is_filled("vector_store_ids") => Err(wrong(
            "'file_search' tool is missing required 'vector_store_ids'. Update the tool definition to include at least one vector \
             store ID.",
        )),
        "mcp" if !is_filled("server_url") && !is_filled("project_connection_id") => Err(wrong(
            "'mcp' tool is missing both 'server_url' and 'project_connection_id'. Update the tool definition to include one of these.",
        )),
        "code_interpreter" => {
            let container = tool.entry("container");
            container.or_insert_with(|| json!({ "type": "auto" }));
            Ok(tool)
        }
        _ => Ok(tool),
    }
}
