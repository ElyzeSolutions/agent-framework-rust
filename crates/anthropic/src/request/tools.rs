//! Tools and the choice between them.

use agent_framework_core::types::{JsonMap, Result, get_property};
use agent_framework_core::{
    AllowedTools, ChatOptions, Tool, ToolMode, ToolRunner, ToolSpec, ToolVisibility,
};
use serde_json::Value;

use super::item::{Item, not_empty, wrong};
use super::marks;
use crate::NAMESPACE;

/// The kind of a tool that runs shell commands on this machine.
pub(super) const SHELL: &str = "shell";
/// The name that the model knows for such a tool. The service has no other one.
const BASH: &str = "bash";
const BASH_TYPE: &str = "bash_20250124";
const TOOL_SEARCH: &str = "tool_search_tool_";

/// The tools in the form of the service.
#[derive(Default)]
pub(super) struct Written {
    pub(super) tools: Vec<Value>,
    pub(super) mcp_servers: Vec<Value>,
    /// The name of the tool that runs shell commands on this machine.
    pub(super) shell: Option<String>,
    /// How many tools have a mark for the prompt cache.
    pub(super) marks: usize,
    /// The program allows none of the tools.
    is_closed: bool,
}

/// The service cannot choose between some of the tools. So it gets only the allowed ones.
pub(super) fn write(options: &ChatOptions) -> Result<Written> {
    let allowed = options.allowed_tools();
    let written = allowed_ones(options, &allowed)?;
    let is_empty = written.tools.is_empty() && written.mcp_servers.is_empty();
    allowed.check(is_empty)?;
    if !(is_empty && allowed.is_limited()) {
        return Ok(written);
    }
    // The service refuses calls in the history of a request without tools. So all go out, and the choice "none" closes them.
    Ok(Written {
        is_closed: true,
        ..allowed_ones(options, &AllowedTools::default())?
    })
}

fn allowed_ones(options: &ChatOptions, allowed: &AllowedTools<'_>) -> Result<Written> {
    let mut out = Written::default();
    let mut has_hidden = false;
    for tool in options.tools.iter().filter(|tool| allowed.has(tool)) {
        let spec = tool.spec();
        match tool.runner() {
            ToolRunner::Service(json) => out.add_service_tool(json),
            _ if spec.kind.as_deref() == Some(SHELL) => {
                out.tools.push(shell(spec));
                out.shell = Some(spec.name.clone());
            }
            _ => {
                has_hidden |= spec.visibility == ToolVisibility::Deferred;
                out.tools.push(function(spec));
            }
        }
    }
    match options.extra.get("tools") {
        None | Some(Value::Null) => {}
        Some(Value::Array(tools)) => {
            for tool in tools {
                let tool = tool.as_object();
                let tool = tool.ok_or_else(|| wrong("A tool must be a mapping."))?;
                if allowed.has_json(tool) {
                    out.add_service_tool(tool);
                }
            }
        }
        Some(_) => return Err(wrong("tools must be a list.")),
    }
    // The model finds a hidden tool only with a search.
    if has_hidden && !out.tools.iter().any(is_search) {
        let name = "tool_search_tool_bm25";
        let search = Item::new("tool_search_tool_bm25_20251119").with("name", name);
        out.tools.push(search.into());
    }
    out.marks = out.tools.iter().map(marks::count).sum();
    Ok(out)
}

impl Written {
    /// A tool of the service goes out as it is. A server of the MCP connector has a list of its own in the request.
    fn add_service_tool(&mut self, json: &JsonMap) {
        if json.get("type").and_then(Value::as_str) == Some("mcp") {
            self.mcp_servers.push(mcp_server(json));
        } else {
            self.tools.push(json.clone().into());
        }
    }
}

fn is_search(tool: &Value) -> bool {
    super::item::kind(tool).starts_with(TOOL_SEARCH)
}

fn function(spec: &ToolSpec) -> Value {
    let hidden = (spec.visibility == ToolVisibility::Deferred).then_some(true);
    let item = Item::new("custom")
        .with("name", spec.name.as_str())
        .with("description", spec.description.as_str())
        .with("input_schema", schema(&spec.parameters))
        .maybe("defer_loading", hidden);
    with_own_fields(item, spec)
}

/// The service refuses a tool without a schema of an object.
fn schema(parameters: &Value) -> Value {
    let mut schema = parameters.as_object().cloned().unwrap_or_default();
    schema
        .entry("type")
        .or_insert_with(|| Value::from("object"));
    schema.into()
}

fn shell(spec: &ToolSpec) -> Value {
    let kind = spec.additional_properties.get("type");
    let kind = not_empty(kind.and_then(Value::as_str)).unwrap_or(BASH_TYPE);
    with_own_fields(Item::new(kind).with("name", BASH), spec)
}

/// Fields of the service that the program put on its tool, for example `cache_control` or `strict`.
fn with_own_fields(item: Item, spec: &ToolSpec) -> Value {
    let own = spec.additional_properties.get(NAMESPACE);
    let own = own.and_then(Value::as_object).into_iter().flatten();
    let fields = own.filter(|(_, value)| !value.is_null());
    let item = fields.fold(item, |item, (key, value)| item.with(key, value.clone()));
    item.into()
}

fn mcp_server(json: &JsonMap) -> Value {
    let text = |key: &str| json.get(key).and_then(Value::as_str).unwrap_or_default();
    let allowed = json.get("allowed_tools").and_then(Value::as_array);
    let allowed = allowed.map(|names| {
        let name = |name: &Value| {
            name.as_str()
                .map_or_else(|| name.to_string(), str::to_owned)
        };
        let names: Vec<_> = names.iter().map(name).collect();
        JsonMap::from_iter([("allowed_tools".to_owned(), names.into())])
    });
    Item::new("url")
        .with("name", text("server_label"))
        .with("url", text("server_url"))
        .maybe("tool_configuration", allowed)
        .maybe(
            "authorization_token",
            get_property(json, "headers", "authorization").and_then(Value::as_str),
        )
        .into()
}

/// The choice between the tools. The service has the switch for parallel calls only here.
pub(super) fn choice(options: &ChatOptions, written: &Written) -> Option<Value> {
    let serial = options.allow_multiple_tool_calls.map(|allowed| !allowed);
    if written.is_closed {
        let has_tools = !(written.tools.is_empty() && written.mcp_servers.is_empty());
        return has_tools.then(|| Item::new("none").into());
    }
    let item = match &options.tool_choice {
        None if serial.is_none() || written.tools.is_empty() => return None,
        None => Item::new("auto"),
        Some(choice) => match (choice.mode(), choice.function_name()) {
            (ToolMode::None, _) => return Some(Item::new("none").into()),
            (ToolMode::Auto, _) => Item::new("auto"),
            (ToolMode::Required, None) => Item::new("any"),
            (ToolMode::Required, Some(name)) => {
                let is_shell = written.shell.as_deref() == Some(name);
                Item::new("tool").with("name", if is_shell { BASH } else { name })
            }
        },
    };
    Some(item.maybe("disable_parallel_tool_use", serial).into())
}

/// True when the program itself runs a tool with this name.
pub(crate) fn has_tool(tools: &[Tool], name: &str) -> bool {
    let is_here = |tool: &Tool| !matches!(tool.runner(), ToolRunner::Service(_));
    tools
        .iter()
        .any(|tool| tool.name() == name && is_here(tool))
}

/// The name of the tool of this program that runs shell commands.
pub(crate) fn shell_name(tools: &[Tool]) -> Option<&str> {
    let is_shell = |tool: &&Tool| {
        let is_here = !matches!(tool.runner(), ToolRunner::Service(_));
        is_here && tool.spec().kind.as_deref() == Some(SHELL)
    };
    tools.iter().rfind(is_shell).map(Tool::name)
}
