//! Makes an item of an answer, and finds the tools that the model saw.

use std::collections::HashSet;

use agent_framework_core::types::{
    AgentResponse, Error, ErrorKind, JsonMap, Result, TOOL_DEFINITIONS,
};
use agent_framework_core::{Agent, IntoMessages, Tool, ToolRunner};
use serde_json::Value;

use crate::EvalItem;

impl EvalItem {
    /// An item with the question and the answer of an agent. It has no tools: set them with [`with_tools`](Self::with_tools), or find
    /// them with [`with_tools_of`](Self::with_tools_of).
    #[must_use]
    pub fn from_answer(query: impl IntoMessages, answer: &AgentResponse) -> Self {
        let mut conversation = query.into_messages();
        conversation.extend(answer.messages.iter().cloned());
        Self::new(conversation)
    }

    /// Finds what the agent could call. The answer says it when it knows it, see [`TOOL_DEFINITIONS`]. For an answer that does not, the
    /// tools are the ones that the agent always has.
    ///
    /// # Errors
    ///
    /// The definitions in the answer are damaged, or the conversation has a call of a tool that had more than one schema.
    pub fn with_tools_of(self, answer: &AgentResponse, agent: Option<&dyn Agent>) -> Result<Self> {
        let tools = match answer.additional_properties.get(TOOL_DEFINITIONS) {
            Some(definitions) => self.captured_tools(definitions)?,
            None => agent.map_or_default(always_there),
        };
        Ok(self.with_tools(tools))
    }

    fn captured_tools(&self, definitions: &Value) -> Result<Vec<Tool>> {
        let definitions = definitions
            .as_object()
            .ok_or_else(|| damaged("metadata: expected tool definitions keyed by name."))?;
        let called: HashSet<&str> = self.tool_calls().map(|call| call.name.as_str()).collect();
        let tools = definitions
            .iter()
            .map(|(name, definition)| captured_tool(name, definition, called.contains(&**name)));
        tools.collect()
    }
}

fn captured_tool(name: &str, definition: &Value, is_called: bool) -> Result<Tool> {
    let definition = definition
        .as_object()
        .filter(|_| !name.is_empty())
        .ok_or_else(|| damaged("metadata: expected named tool definition objects."))?;
    let description = definition.get("description").and_then(Value::as_str);
    let schema = definition.get("input_schema").filter(|it| it.is_object());
    let (Some(description), Some(schema)) = (description, schema) else {
        return Err(damaged(&format!(
            "definition for '{name}': expected a string description and an input_schema object."
        )));
    };
    if is_changed(name, definition)? && is_called {
        let text = format!(
            "Tool '{name}' changed input schema during the captured conversation; automatic evaluation cannot represent \
             multiple schemas for the same called tool. Use distinct tool names or give the tools yourself."
        );
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(Tool::declaration(name, description, schema.clone()))
}

fn is_changed(name: &str, definition: &JsonMap) -> Result<bool> {
    let Some(mark) = definition.get("schema_changed") else {
        return Ok(false);
    };
    mark.as_bool().ok_or_else(|| {
        damaged(&format!(
            "definition for '{name}': schema_changed must be bool."
        ))
    })
}

fn damaged(what: &str) -> Error {
    Error::new(
        ErrorKind::InvalidValue,
        format!("Invalid {TOOL_DEFINITIONS} {what}"),
    )
}

/// The tools of an agent. For an equal name the first one stays, as in a run.
fn always_there(agent: &dyn Agent) -> Vec<Tool> {
    let mut tools = agent.tools();
    let mut seen = HashSet::new();
    tools.retain(|tool| is_function(tool) && seen.insert(tool.name().to_owned()));
    tools
}

/// A tool of the service has no schema, so an evaluator cannot use it.
pub(crate) fn is_function(tool: &Tool) -> bool {
    !matches!(tool.runner(), ToolRunner::Service(_))
}
