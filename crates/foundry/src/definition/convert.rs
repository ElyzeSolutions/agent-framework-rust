//! Makes a definition from an agent of this program.

use std::collections::HashMap;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{JsonMap, Message, Result};
use agent_framework_core::{ChatOptions, ChatRequest, ClientInfo, Instructions, Tool, ToolRunner};
use agent_framework_openai::request::{Dialect, exact_arguments, write};
use serde_json::Value;

use super::{FoundryAgentDefinition, KIND, PROMPT};
use crate::agent::HOSTED_SESSION_KEY;
use crate::chat::PROVIDER;
use crate::project::wrong;

/// The options that a definition has too, under these names in a request.
const FIELDS: [&str; 5] = ["temperature", "top_p", "reasoning", "tool_choice", "text"];

/// The open options that change one of these fields.
const OPEN: [&str; 8] = [
    "temperature",
    "top_p",
    "reasoning",
    "tool_choice",
    "text",
    "verbosity",
    "response_format",
    "tools",
];

/// Makes the definition of an agent, so that a project can run the same agent.
///
/// The client of the agent must be a [`FoundryChatClient`](crate::FoundryChatClient). The model, the instructions, the tools and the
/// options for the answer come from the agent, in the form of its own requests. Options that a definition does not have, for example
/// `max_tokens`, are left out. So are context providers and middleware.
///
/// A function is only declared: the project cannot run it. The program that calls the agent gives the function to its
/// [`FoundryAgent`](crate::FoundryAgent). A function gets `strict: true` when the service can follow its schema exactly.
///
/// The project keeps everything that is in a tool. So give a hosted MCP server a connection of the project, and no headers with a secret.
///
/// # Errors
///
/// The client is another one, no model is set, the agent has a tool that a project cannot have, or two options contradict each other.
pub fn to_prompt_agent(agent: &ChatAgent) -> Result<FoundryAgentDefinition> {
    let info = agent.client().info();
    check_client(info)?;
    if !agent.tool_sources().is_empty() {
        return Err(wrong(
            "The agent has a tool source, for example a local MCP server. Its tools cannot be published. Use a hosted MCP server \
             instead: `tools::HostedMcpServer` (get_mcp_tool in Python).",
        ));
    }
    let options = agent.options();
    let model = [options.model.as_deref(), info.model.as_deref()];
    let mut models = model.into_iter().flatten().map(str::trim);
    let model = models.find(|model| !model.is_empty()).ok_or_else(|| {
        wrong(
            "Agent has no model. Set 'model' on the FoundryChatClient (via the FOUNDRY_MODEL environment variable or its builder), \
             or set the option 'model' of the agent.",
        )
    })?;
    let mut json = JsonMap::new();
    json.insert(KIND.to_owned(), PROMPT.into());
    json.insert("model".to_owned(), model.into());
    if let Some(instructions) = &options.instructions
        && !instructions.is_empty()
    {
        json.insert("instructions".to_owned(), text_of(instructions)?.into());
    }
    add_options(&mut json, options, model)?;
    FoundryAgentDefinition::from_json(json)
}

fn check_client(info: &ClientInfo) -> Result<()> {
    const NEEDED: &str =
        "Creating a Foundry Prompt Agent requires an Agent whose client is a FoundryChatClient";
    if info.provider != PROVIDER {
        let found = &info.provider;
        return Err(wrong(format!("{NEEDED}; got a client of '{found}'.")));
    }
    if info.session_keys.contains(&HOSTED_SESSION_KEY) {
        return Err(wrong(format!(
            "{NEEDED}; got a FoundryAgentClient. Its agent is in the project already: `FoundryAgentClient::definition` reads its \
             definition."
        )));
    }
    Ok(())
}

/// A definition has only one text.
fn text_of(instructions: &Instructions) -> Result<String> {
    let parts = match instructions {
        Instructions::Text(text) => return Ok(text.clone()),
        Instructions::Parts(parts) => parts,
    };
    let text = |part: &Value| {
        let text = part.as_str().or_else(|| part.get("text")?.as_str());
        text.map(str::to_owned)
    };
    let texts: Option<Vec<_>> = parts.iter().map(text).collect();
    let texts = texts.ok_or_else(|| {
        wrong("The instructions have a part without a text. A published agent can have only text.")
    })?;
    Ok(texts.join("\n"))
}

/// Takes the fields from a request of the same agent, so that the published agent does the same as the local one.
fn add_options(json: &mut JsonMap, options: &ChatOptions, model: &str) -> Result<()> {
    let open = options.extra.iter();
    let open = open.filter(|(key, _)| OPEN.contains(&key.as_str()));
    let known = ChatOptions {
        tools: options.tools.clone(),
        tool_choice: options.tool_choice.clone(),
        response_format: options.response_format.clone(),
        temperature: options.temperature,
        top_p: options.top_p,
        extra: open
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        ..ChatOptions::default()
    };
    // A request needs a message. Nobody sends this one.
    let request = ChatRequest::new(vec![Message::user("-")], known);
    let mut body = write(&request, Some(model), &Published)?;
    for name in FIELDS {
        if let Some(value) = body.fields.remove(name) {
            json.insert(name.to_owned(), value);
        }
    }
    if body.tools.is_empty() {
        return Ok(());
    }
    let mut tools = serde_json::to_value(&body.tools)?;
    let exact = exact_schemas(&options.tools);
    let list = tools.as_array_mut().into_iter().flatten();
    for tool in list {
        finish(tool, &exact)?;
    }
    json.insert("tools".to_owned(), tools);
    Ok(())
}

/// The functions of the program whose schema the service can follow exactly.
fn exact_schemas(tools: &[Tool]) -> HashMap<&str, Value> {
    let own = tools
        .iter()
        .filter(|tool| !matches!(tool.runner(), ToolRunner::Service(_)));
    own.filter_map(|tool| Some((tool.name(), exact_arguments(&tool.spec().parameters)?)))
        .collect()
}

/// Checks a tool and turns on `strict` where it is possible. A namespace has more tools in it.
fn finish(tool: &mut Value, exact: &HashMap<&str, Value>) -> Result<()> {
    let Value::Object(tool) = tool else {
        return Err(wrong("A tool must be a mapping with a 'type'."));
    };
    let is_strict = tool.get("strict").and_then(Value::as_bool);
    let name = tool.get("name").and_then(Value::as_str);
    let schema = name.and_then(|name| exact.get(name));
    if tool.get("type").is_some_and(|kind| kind == "function")
        && is_strict == Some(false)
        && let Some(schema) = schema
    {
        tool.insert("parameters".to_owned(), schema.clone());
        tool.insert("strict".to_owned(), true.into());
    }
    let inner = tool.get_mut("tools").and_then(Value::as_array_mut);
    for tool in inner.into_iter().flatten() {
        finish(tool, exact)?;
    }
    Ok(())
}

/// The rules for the tools of a definition. Unlike in a request, a tool of the service can keep its name and its description.
struct Published;

impl Dialect for Published {
    fn service_tool(&self, tool: JsonMap) -> Result<JsonMap> {
        let kind = tool.get("type").and_then(Value::as_str);
        if kind.is_none_or(str::is_empty) {
            return Err(wrong(
                "A tool in the form of the service must include a 'type' field with the name of a Foundry tool.",
            ));
        }
        Ok(tool)
    }
}
