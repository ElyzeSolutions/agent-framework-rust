//! The tools of a definition as tools of an agent.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{
    ArgumentError, BoxFuture, StateId, Tool, ToolBody, ToolContext, ToolError, ToolRunner, ToolSpec,
};
use serde_json::{Value as Json, json};

use super::AgentFactory;
use crate::definition::{
    ApprovalMode, ConnectionKind, FileSearch, McpServer, PropertySchema, ToolDefinition, ToolKind,
};

impl AgentFactory {
    /// The tools of a definition, in its order.
    pub(super) fn tools_of(&self, tools: &[ToolDefinition]) -> Result<Vec<Tool>> {
        tools.iter().map(|tool| self.tool_of(tool)).collect()
    }

    /// Makes one tool of a definition.
    ///
    /// # Errors
    ///
    /// The kind of the tool or of its connection is not supported, or a function has no name.
    pub fn tool_of(&self, tool: &ToolDefinition) -> Result<Tool> {
        let mut json = JsonMap::new();
        match &tool.kind {
            ToolKind::Function { parameters, .. } => {
                return self.function(tool, parameters.as_ref());
            }
            ToolKind::WebSearch { options, .. } => {
                json = options.to_json();
                json.insert("type".to_owned(), "web_search_preview".into());
                if let Some(description) = filled(tool.description.as_deref()) {
                    json.entry("description").or_insert(description.into());
                }
            }
            ToolKind::FileSearch(search) => add_file_search(&mut json, tool, search),
            ToolKind::CodeInterpreter { file_ids } => {
                json.insert("type".to_owned(), "code_interpreter".into());
                if !file_ids.is_empty() {
                    json.insert("file_ids".to_owned(), json!(file_ids));
                }
                if let Some(description) = filled(tool.description.as_deref()) {
                    json.insert("description".to_owned(), description.into());
                }
            }
            ToolKind::Mcp(server) => add_mcp(&mut json, tool, server)?,
            kind @ (ToolKind::OpenApi { .. } | ToolKind::Custom { .. } | ToolKind::Other(_)) => {
                let text = format!("Unsupported tool kind: {}", kind.name());
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
        }
        Ok(Tool::service(json))
    }

    /// A function. Without code of the program it is only a declaration: the model can call it, and the caller of the agent answers.
    fn function(&self, tool: &ToolDefinition, schema: Option<&PropertySchema>) -> Result<Tool> {
        let Some(name) = filled(tool.name.as_deref()) else {
            let text = "A function tool of a definition needs a name";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        };
        let known = if tool.bindings.is_empty() {
            self.tools.get(name)
        } else {
            let mut names = tool.bindings.iter().filter_map(|one| one.name.as_deref());
            names.find_map(|name| self.tools.get(name))
        };
        let schema = schema.map(|schema| Json::Object(schema.to_json_schema()));
        let Some(known) = known else {
            let empty = || json!({"type": "object", "properties": {}});
            let description = tool.description.clone().unwrap_or_default();
            let schema = schema.unwrap_or_else(empty);
            return Ok(Tool::declaration(name, description, schema));
        };
        let mut spec = known.spec().clone();
        name.clone_into(&mut spec.name);
        if let Some(description) = &tool.description {
            spec.description.clone_from(description);
        }
        if let Some(schema) = schema {
            spec.parameters = Arc::new(schema);
        }
        // The limits stay with the tool of the program, so that two agents with it share them.
        spec.max_calls = None;
        spec.max_failures = None;
        let runner = match known.runner() {
            ToolRunner::Local(_) => ToolRunner::Local(Arc::new(Bound(known.clone()))),
            other => other.clone(),
        };
        Ok(Tool::from_parts(spec, runner))
    }
}

/// The code of a tool of the program under the name and the schema of a definition.
struct Bound(Tool);

impl ToolBody for Bound {
    fn check(&self, spec: &ToolSpec, arguments: JsonMap) -> Result<JsonMap, ArgumentError> {
        let arguments = spec.check(arguments)?;
        match self.0.runner() {
            ToolRunner::Local(body) => body.check(self.0.spec(), arguments),
            ToolRunner::Host | ToolRunner::Service(_) => Ok(arguments),
        }
    }

    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin(self.0.run(arguments, context))
    }

    fn call_raw(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Json, ToolError>> {
        Box::pin(self.0.invoke_raw(arguments, context))
    }

    fn agent(&self) -> Option<&Arc<dyn agent_framework_core::Agent>> {
        self.0.agent()
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.0.state_ids()
    }
}

fn filled(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.is_empty())
}

fn add_file_search(json: &mut JsonMap, tool: &ToolDefinition, search: &FileSearch) {
    let mut add = |name: &str, value: Json| json.insert(name.to_owned(), value);
    add("type", "file_search".into());
    add("vector_store_ids", json!(search.vector_store_ids));
    if let Some(count) = search.maximum_result_count {
        add("max_num_results", count.into());
    }
    if let Some(description) = filled(tool.description.as_deref()) {
        add("description", description.into());
    }
    if let Some(ranker) = &search.ranker {
        add("ranker", ranker.as_str().into());
    }
    if let Some(threshold) = search.score_threshold {
        add("score_threshold", threshold.into());
    }
    if !search.filters.is_empty() {
        add("filters", Json::Object(search.filters.to_json()));
    }
}

fn add_mcp(json: &mut JsonMap, tool: &ToolDefinition, server: &McpServer) -> Result<()> {
    let mut add = |name: &str, value: Json| json.insert(name.to_owned(), value);
    let label = filled(tool.name.as_deref()).or(filled(server.server_name.as_deref()));
    let connection = server
        .connection
        .as_ref()
        .map(|connection| &connection.kind);
    let url = match connection {
        // The address of a remote connection is the one of its sign-in.
        Some(ConnectionKind::Anonymous { endpoint }) => endpoint.as_deref(),
        _ => None,
    };
    let url = filled(server.url.as_deref()).or(url).unwrap_or_default();
    if url.is_empty() && matches!(connection, Some(ConnectionKind::Anonymous { .. })) {
        let text = "The anonymous connection of an MCP server needs an endpoint";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    add("type", "mcp".into());
    let label = label.unwrap_or_default().replace(' ', "_");
    add("server_label", label.into());
    add("server_url", url.into());
    let description = filled(tool.description.as_deref());
    if let Some(text) = description.or(filled(server.server_description.as_deref())) {
        add("server_description", text.into());
    }
    if !server.allowed_tools.is_empty() {
        add("allowed_tools", json!(server.allowed_tools));
    }
    match &server.approval_mode {
        Some(mode @ (ApprovalMode::Always | ApprovalMode::Never)) => {
            add("require_approval", mode.name().into());
        }
        Some(ApprovalMode::Specify { always, never }) => {
            let mut lists = JsonMap::new();
            for (name, tools) in [("always", always), ("never", never)] {
                if !tools.is_empty() {
                    lists.insert(name.to_owned(), json!({ "tool_names": tools }));
                }
            }
            if !lists.is_empty() {
                add("require_approval", Json::Object(lists));
            }
        }
        Some(ApprovalMode::Other(_)) | None => {}
    }
    match connection {
        Some(ConnectionKind::ApiKey { key: Some(key), .. }) if !key.is_empty() => {
            let value = format!("Bearer {}", key.expose());
            add("headers", json!({ "Authorization": value }));
        }
        Some(ConnectionKind::Remote { name, .. } | ConnectionKind::Reference { name, .. }) => {
            add("project_connection_id", json!(name));
        }
        Some(ConnectionKind::Other(kind)) => {
            let text = format!("Unsupported connection kind: {kind}");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        _ => {}
    }
    Ok(())
}
