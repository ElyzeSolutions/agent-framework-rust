//! A tool or a prompt as the server describes it.

use std::collections::BTreeSet;

use agent_framework_core::canonical_schema;
use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use crate::McpError;
use crate::names::Names;
use crate::schema_check::{Mismatch, SchemaCheck};

/// Whether something of a server is a tool or a prompt. For the model both are tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RemoteKind {
    /// A tool.
    Tool,
    /// A prompt.
    Prompt,
}

/// A tool or a prompt as the server describes it. All of it is text of the server: do not trust it.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteTool {
    pub(crate) kind: RemoteKind,
    pub(crate) names: Names,
    pub(crate) description: String,
    pub(crate) schema: Value,
    pub(crate) definition: JsonMap,
    /// For the schema of its results.
    pub(crate) output: SchemaCheck,
}

impl RemoteTool {
    /// Reads an entry of `tools/list`. `None`: it has no name.
    pub(crate) fn tool(definition: JsonMap, prefix: Option<&str>) -> Option<Self> {
        let mut schema = match definition.get("inputSchema") {
            Some(Value::Object(schema)) => schema.clone(),
            _ => JsonMap::new(),
        };
        // A model service refuses an object without properties.
        if schema.get("type").and_then(Value::as_str) == Some("object") {
            schema.entry("properties").or_insert_with(|| json!({}));
        }
        Self::new(RemoteKind::Tool, definition, Value::Object(schema), prefix)
    }

    /// Reads an entry of `prompts/list`. `None`: it has no name.
    pub(crate) fn prompt(definition: JsonMap, prefix: Option<&str>) -> Option<Self> {
        let schema = prompt_schema(&definition);
        Self::new(RemoteKind::Prompt, definition, schema, prefix)
    }

    fn new(
        kind: RemoteKind,
        definition: JsonMap,
        schema: Value,
        prefix: Option<&str>,
    ) -> Option<Self> {
        let names = Names::new(definition.get("name")?.as_str()?, prefix);
        let description = definition.get("description").and_then(Value::as_str);
        Some(Self {
            kind,
            names,
            description: description.unwrap_or_default().to_owned(),
            schema: canonical_schema(schema),
            definition,
            output: SchemaCheck::default(),
        })
    }

    /// Tool or prompt.
    #[must_use]
    pub const fn kind(&self) -> RemoteKind {
        self.kind
    }

    /// The name that the server uses.
    #[must_use]
    pub fn remote_name(&self) -> &str {
        &self.names.remote
    }

    /// The name for the model.
    #[must_use]
    pub fn local_name(&self) -> &str {
        &self.names.local
    }

    /// The description.
    #[must_use]
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The JSON schema of the arguments.
    #[must_use]
    pub const fn schema(&self) -> &Value {
        &self.schema
    }

    /// The hints of the server, for example `readOnlyHint`. A server can lie here.
    #[must_use]
    pub fn annotations(&self) -> Option<&JsonMap> {
        self.definition.get("annotations")?.as_object()
    }

    /// The field `_meta`.
    #[must_use]
    pub fn meta(&self) -> Option<&JsonMap> {
        self.definition.get("_meta")?.as_object()
    }

    /// Everything that the server said, over HTTP also the members that the protocol does not know. A server that runs as a child process
    /// gives only the known ones.
    #[must_use]
    pub const fn definition(&self) -> &JsonMap {
        &self.definition
    }

    /// True when the server runs this tool only as a task.
    pub(crate) fn needs_task(&self) -> bool {
        let support = self
            .definition
            .get("execution")
            .and_then(|execution| execution.get("taskSupport"));
        support.and_then(Value::as_str) == Some("required")
    }

    /// Checks the structured result of a call that worked against the schema that the server gave for it.
    pub(crate) async fn check_result(&self, result: &JsonMap) -> Result<(), McpError> {
        let schema = self.definition.get("outputSchema");
        let Some(schema) = schema.filter(|schema| !schema.is_null()) else {
            return Ok(());
        };
        let tool = self.remote_name();
        // `null` is a result, and nothing is none.
        let Some(structured) = result.get("structuredContent") else {
            return Err(McpError::Other(format!(
                "Tool {tool} has an output schema but did not return structured content"
            )));
        };
        let checked = self.output.check(schema, structured.clone()).await;
        checked.map_err(|problem| {
            McpError::Other(match problem {
                Mismatch::Schema(error) => format!("Invalid schema for tool {tool}: {error}"),
                problem => {
                    format!("Invalid structured content returned by tool {tool} {problem}")
                }
            })
        })
    }

    /// True when an argument with this name is in the schema.
    pub(crate) fn declares(&self, argument: &str) -> bool {
        self.schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|properties| properties.contains_key(argument))
    }

    /// The names of all arguments in the schema.
    #[must_use]
    pub fn argument_names(&self) -> BTreeSet<&str> {
        let properties = self.schema.get("properties").and_then(Value::as_object);
        properties
            .into_iter()
            .flat_map(|properties| properties.keys().map(String::as_str))
            .collect()
    }
}

/// The arguments of a prompt are texts.
fn prompt_schema(prompt: &JsonMap) -> Value {
    let mut properties = JsonMap::new();
    let mut required = Vec::new();
    let arguments = prompt.get("arguments").and_then(Value::as_array);
    for argument in arguments.into_iter().flatten() {
        let Some(name) = argument.get("name").and_then(Value::as_str) else {
            continue;
        };
        let mut property = JsonMap::new();
        property.insert("type".into(), "string".into());
        let description = argument.get("description").and_then(Value::as_str);
        if let Some(description) = description.filter(|text| !text.is_empty()) {
            property.insert("description".into(), description.into());
        }
        properties.insert(name.to_owned(), Value::Object(property));
        if argument.get("required") == Some(&Value::Bool(true)) {
            required.push(Value::from(name));
        }
    }
    let mut schema = JsonMap::new();
    schema.insert("type".into(), "object".into());
    schema.insert("properties".into(), Value::Object(properties));
    if !required.is_empty() {
        schema.insert("required".into(), Value::Array(required));
    }
    Value::Object(schema)
}
