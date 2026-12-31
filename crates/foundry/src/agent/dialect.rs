//! What a request to an agent of the service can have.

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ChatOptions, ChatRequest, ToolMode};
use agent_framework_openai::request::{Dialect, RequestBody};
use serde_json::{Value, json};

use super::HOSTED_SESSION;
use crate::chat::clean_include;

/// The rules for a request to one agent.
pub(super) struct Bound {
    name: String,
    /// `None`: the address names the agent already.
    reference: Option<Value>,
}

impl Bound {
    pub(super) fn new(name: &str, version: Option<&str>, is_preview: bool) -> Self {
        let mut reference = json!({"name": name, "type": "agent_reference"});
        if let (Some(version), Some(fields)) = (version, reference.as_object_mut()) {
            fields.insert("version".to_owned(), version.into());
        }
        Self {
            name: name.to_owned(),
            reference: (!is_preview).then_some(reference),
        }
    }

    /// Only the definition of the agent says which tools the model has.
    fn remove_tools(&self, body: &mut RequestBody, options: &ChatOptions) {
        let had_tools = !body.tools.is_empty();
        body.tools.clear();
        for key in ["tools", "tool_choice", "parallel_tool_calls"] {
            body.fields.remove(key);
        }
        let choice = options.tool_choice.as_ref();
        // The framework itself sets `auto`, so it is no wish of the program.
        let is_choice =
            choice.is_some_and(|it| it.mode() != ToolMode::Auto || it.allowed().is_some());
        let ignored: Vec<_> = [
            (is_choice, "tool_choice"),
            (
                options.allow_multiple_tool_calls.is_some(),
                "allow_multiple_tool_calls",
            ),
        ]
        .into_iter()
        .filter_map(|(is_set, name)| is_set.then_some(name))
        .collect();
        if !ignored.is_empty() {
            // Safe in a log: `ignored` has the names of options.
            tracing::warn!(
                "Foundry agent '{}' owns tool selection server-side; caller-supplied options {ignored:?} are ignored. Configure tool \
                 behavior on the remote Foundry agent, or use FoundryChatClient for per-request control.",
                self.name
            );
        }
        if had_tools {
            tracing::warn!(
                "Foundry agent '{}' was provided tools, but tool declarations cannot be sent when an agent is specified; they are \
                 omitted from the request and used only for client-side function dispatch. Define tool schemas on the Foundry agent \
                 definition in the service.",
                self.name
            );
        }
    }
}

impl Dialect for Bound {
    fn needs_model(&self) -> bool {
        false
    }

    fn service_tool(&self, tool: JsonMap) -> Result<JsonMap> {
        let kind = tool.get("type").and_then(Value::as_str);
        let text = format!(
            "Only FunctionTool objects are accepted for Foundry agents, got a tool of the type '{}'. Other tool types (MCPTool, dict \
             schemas, hosted tools) must be defined on the Foundry agent definition in the service.",
            kind.unwrap_or_default()
        );
        Err(Error::new(ErrorKind::InvalidType, text))
    }

    fn finish(&self, body: &mut RequestBody, request: &ChatRequest) -> Result<()> {
        let options = &request.options;
        clean_include(body, request);
        body.input.iter_mut().for_each(add_annotations);
        let fields = &mut body.fields;
        if let Some(reference) = &self.reference {
            let own = fields.entry("agent_reference");
            own.or_insert_with(|| reference.clone());
            let is_set = |text: &Option<String>| text.as_deref().is_some_and(|it| !it.is_empty());
            let is_hosted = fields.get(HOSTED_SESSION).is_some_and(|id| !id.is_null());
            if is_hosted || !is_set(&options.conversation_id) && !is_set(&options.model) {
                fields.remove("model");
            }
        }
        // The service takes no model better than an empty one.
        if fields.get("model").and_then(Value::as_str) == Some("") {
            fields.remove("model");
        }
        self.remove_tools(body, options);
        Ok(())
    }
}

/// Foundry wants the list of annotations for each text of the assistant, also an empty one.
fn add_annotations(item: &mut Value) {
    let content = item.get_mut("content").and_then(Value::as_array_mut);
    for part in content.into_iter().flatten() {
        if let Value::Object(part) = part
            && part.get("type").and_then(Value::as_str) == Some("output_text")
        {
            part.entry("annotations").or_insert_with(|| json!([]));
        }
    }
}
