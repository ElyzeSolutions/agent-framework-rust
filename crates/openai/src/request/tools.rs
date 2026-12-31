//! Tools and the choice between them.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{
    AllowedTools, Tool, ToolChoice, ToolGroup, ToolMode, ToolRunner, ToolSpec, ToolVisibility,
    canonical_schema,
};
use serde::Serialize;
use serde_json::Value;

use super::Dialect;
use super::item::{Item, fact};
use super::raw_cache::{JsonText, RawCache};

/// The kind of a tool that runs shell commands.
pub(crate) const SHELL: &str = "shell";

/// The JSON text of the schemas and tools that one client has sent.
#[derive(Debug, Default)]
pub(crate) struct ToolCache {
    schemas: RawCache<Value>,
    services: RawCache<JsonMap>,
}

/// A function in the form of the service. `strict` is always false, because a schema can use all of JSON Schema.
#[derive(Serialize)]
struct Function<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    name: &'a str,
    description: &'a str,
    parameters: &'a JsonText,
    strict: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    defer_loading: bool,
}

/// Tools under one name.
#[derive(Serialize)]
struct Namespace<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    description: &'a str,
    tools: Vec<JsonText>,
}

enum Slot<'a> {
    Tool(JsonText),
    Namespace(Namespace<'a>),
}

/// The list `tools`. The order is the order of the program, because each change of it costs the prompt cache.
///
/// `has_search`: the search for tools comes from another place already. The service takes only one.
pub(super) fn write(
    tools: &[Tool],
    mut has_search: bool,
    cache: &ToolCache,
    dialect: &dyn Dialect,
) -> Result<Vec<JsonText>> {
    let mut slots: Vec<Slot<'_>> = Vec::with_capacity(tools.len());
    let mut namespaces: HashMap<&str, usize> = HashMap::new();
    let mut has_hidden = false;
    for tool in tools {
        let spec = tool.spec();
        let kind = service_kind(tool);
        has_search |= kind == Some("tool_search");
        // The service can hide and group functions and MCP servers. It refuses these marks on every other tool.
        let is_plain = kind.is_some_and(|kind| kind != "mcp");
        let is_hidden = !is_plain && spec.visibility == ToolVisibility::Deferred;
        has_hidden |= is_hidden;
        let json = match tool.runner() {
            ToolRunner::Service(json) if is_hidden => hidden(json, dialect)?,
            ToolRunner::Service(json) => service_tool(json, cache, dialect)?,
            _ if kind == Some(SHELL) => {
                let item = Item::new(SHELL).maybe("environment", environment(spec).cloned());
                JsonText::new(&item.into_map())?
            }
            _ => function(spec, is_hidden, cache)?,
        };
        let group = spec.group.as_ref();
        match group.filter(|group| !is_plain && !group.name.is_empty()) {
            None => slots.push(Slot::Tool(json)),
            Some(group) => add_to_group(group, json, &mut slots, &mut namespaces),
        }
    }
    let mut out = Vec::with_capacity(slots.len() + 1);
    for slot in slots {
        out.push(match slot {
            Slot::Tool(tool) => tool,
            Slot::Namespace(namespace) => JsonText::new(&namespace)?,
        });
    }
    // The model finds a hidden tool only with this one.
    if has_hidden && !has_search {
        out.push(JsonText::new(&search())?);
    }
    Ok(out)
}

/// True when a list in the form of the service has the search for tools.
pub(super) fn has_search(tools: Option<&Value>) -> bool {
    let mut tools = tools.and_then(Value::as_array).into_iter().flatten();
    tools.any(|tool| tool.get("type").and_then(Value::as_str) == Some("tool_search"))
}

/// The tool with which the model finds hidden tools.
pub(super) fn search() -> JsonMap {
    let search = Item::new("tool_search").with("execution", "server");
    search.into_map()
}

/// The type of a tool that is no function for the service.
fn service_kind(tool: &Tool) -> Option<&str> {
    match tool.runner() {
        ToolRunner::Service(json) => json.get("type").and_then(Value::as_str).or(Some("")),
        _ => tool.spec().kind.as_deref().filter(|kind| *kind == SHELL),
    }
}

/// A namespace is at the place of its first tool.
fn add_to_group<'a>(
    group: &'a ToolGroup,
    tool: JsonText,
    slots: &mut Vec<Slot<'a>>,
    namespaces: &mut HashMap<&'a str, usize>,
) {
    let place = *namespaces.entry(&group.name).or_insert(slots.len());
    let Some(Slot::Namespace(known)) = slots.get_mut(place) else {
        slots.push(Slot::Namespace(Namespace {
            kind: "namespace",
            name: &group.name,
            description: &group.description,
            tools: vec![tool],
        }));
        return;
    };
    known.tools.push(tool);
    if known.description.is_empty() {
        known.description = &group.description;
    } else if !group.description.is_empty() && known.description != group.description {
        let name = known.name;
        tracing::warn!(
            name,
            "a group of tools has two descriptions, the first one counts"
        );
    }
}

fn function(spec: &ToolSpec, defer_loading: bool, cache: &ToolCache) -> Result<JsonText> {
    let parameters = cache.schemas.get(&spec.parameters, schema)?;
    JsonText::new(&Function {
        kind: "function",
        name: &spec.name,
        description: &spec.description,
        parameters: &parameters,
        strict: false,
        defer_loading,
    })
}

/// Writes a schema with sorted keys. The service wants `additionalProperties: false`; the schema of the tool stays as it is.
fn schema(schema: &Value) -> Result<JsonText> {
    let mut root = sorted(schema);
    root.insert("additionalProperties".to_owned(), false.into());
    JsonText::new(&root)
}

/// A schema with sorted keys. Something that is no schema becomes the one for a function without arguments.
pub(crate) fn sorted(schema: &Value) -> BTreeMap<String, Value> {
    match canonical_schema(schema.clone()) {
        Value::Object(map) => map.into_iter().collect(),
        _ => BTreeMap::from([
            ("properties".to_owned(), JsonMap::new().into()),
            ("type".to_owned(), "object".into()),
        ]),
    }
}

fn service_tool(json: &Arc<JsonMap>, cache: &ToolCache, dialect: &dyn Dialect) -> Result<JsonText> {
    let write = |json: &JsonMap| JsonText::new(&dialect.service_tool(json.clone())?);
    cache.services.get(json, write)
}

/// A tool of the service that the model must search for.
fn hidden(json: &JsonMap, dialect: &dyn Dialect) -> Result<JsonText> {
    let mut json = dialect.service_tool(json.clone())?;
    json.insert("defer_loading".to_owned(), true.into());
    JsonText::new(&json)
}

fn environment(spec: &ToolSpec) -> Option<&Value> {
    let old = "openai.responses.shell.environment";
    let value = fact(&spec.additional_properties, "shell_environment", old);
    value.filter(|value| !value.is_null())
}

/// The name of the tool that runs shell commands on this machine.
pub(crate) fn local_shell(tools: &[Tool]) -> Option<&str> {
    let is_local = |tool: &&Tool| {
        let spec = tool.spec();
        let kind = environment(spec).and_then(|environment| environment.get("type"));
        spec.kind.as_deref() == Some(SHELL) && kind.and_then(Value::as_str) == Some("local")
    };
    tools.iter().find(is_local).map(Tool::name)
}

/// The field `tool_choice`. `tools` say which names of the list are no functions.
pub(super) fn choice(choice: &ToolChoice, tools: &[Tool]) -> Result<Value> {
    let Some(names) = choice
        .allowed()
        .filter(|_| choice.function_name().is_none())
    else {
        return Ok(plain_choice(choice));
    };
    AllowedTools::new(Some(choice)).check(names.is_empty())?;
    if names.is_empty() {
        return Ok(mode_name(ToolMode::None).into());
    }
    let own = tools.iter().filter_map(|tool| match tool.runner() {
        ToolRunner::Service(json) => Some((AllowedTools::name_of(tool)?, json)),
        _ => None,
    });
    let own: HashMap<_, _> = own.collect();
    let names = names.iter().map(|name| match own.get(name.as_str()) {
        Some(json) => service_reference(json, name),
        None => named(name),
    });
    let names: Vec<_> = names.collect();
    let item = Item::new("allowed_tools").with("mode", mode_name(choice.mode()));
    Ok(item.with("tools", names).into())
}

/// The choice without its list of allowed tools.
pub(crate) fn plain_choice(choice: &ToolChoice) -> Value {
    let name = choice.function_name();
    name.map_or_else(|| mode_name(choice.mode()).into(), named)
}

/// How a list names a tool that the service runs.
fn service_reference(json: &JsonMap, name: &str) -> Value {
    let kind = json.get("type").and_then(Value::as_str);
    match kind.unwrap_or("function") {
        kind @ ("function" | "custom") => Item::new(kind).with("name", name).into(),
        "mcp" => Item::new("mcp").with("server_label", name).into(),
        kind => Item::new(kind).into(),
    }
}

fn named(function: &str) -> Value {
    Item::new("function").with("name", function).into()
}

pub(crate) fn mode_name(mode: ToolMode) -> &'static str {
    match mode {
        ToolMode::Auto => "auto",
        ToolMode::Required => "required",
        ToolMode::None => "none",
    }
}
