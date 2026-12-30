//! Tools and the choice between them.

use std::collections::BTreeMap;
use std::collections::hash_map::{Entry, HashMap};
use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Tool, ToolChoice, ToolMode, ToolRunner, ToolSpec, canonical_schema};
use serde::Serialize;
use serde_json::Value;

use super::Dialect;
use super::item::{Item, fact, not_empty};
use super::raw_cache::{RawCache, RawJson};
use super::search::wrong;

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
    parameters: &'a RawJson,
    strict: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    defer_loading: bool,
}

/// Functions under one name.
#[derive(Serialize)]
struct Namespace<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    name: &'a str,
    description: &'a str,
    tools: Vec<RawJson>,
}

enum Slot<'a> {
    Tool(RawJson),
    Namespace(Namespace<'a>),
}

/// The list `tools`. The order is the order of the program, because each change of it costs the prompt cache.
pub(super) fn write(
    tools: &[Tool],
    cache: &ToolCache,
    dialect: &dyn Dialect,
) -> Result<Vec<RawJson>> {
    let mut slots: Vec<Slot<'_>> = Vec::with_capacity(tools.len());
    let mut namespaces: HashMap<&str, usize> = HashMap::new();
    let (mut has_hidden, mut has_search) = (false, false);
    for tool in tools {
        let spec = tool.spec();
        if let ToolRunner::Service(json) = tool.runner() {
            has_search |= json.get("type").and_then(Value::as_str) == Some("tool_search");
            slots.push(Slot::Tool(service_tool(json, cache, dialect)?));
            continue;
        }
        if spec.kind.as_deref() == Some(SHELL) {
            let item = Item::new(SHELL).maybe("environment", environment(spec).cloned());
            slots.push(Slot::Tool(RawJson::new(&item.into_map())?));
            continue;
        }
        let is_hidden = property(spec, "defer_loading") == Some(&Value::Bool(true));
        has_hidden |= is_hidden;
        let function = function(spec, is_hidden, cache)?;
        let Some((name, description)) = namespace(spec) else {
            slots.push(Slot::Tool(function));
            continue;
        };
        match namespaces.entry(name) {
            Entry::Vacant(place) => {
                place.insert(slots.len());
                slots.push(Slot::Namespace(Namespace {
                    kind: "namespace",
                    name,
                    description,
                    tools: vec![function],
                }));
            }
            Entry::Occupied(place) => {
                if let Some(Slot::Namespace(known)) = slots.get_mut(*place.get()) {
                    if known.description != description {
                        let text = format!("The namespace '{name}' has two descriptions.");
                        return Err(wrong(text));
                    }
                    known.tools.push(function);
                }
            }
        }
    }
    let mut out = Vec::with_capacity(slots.len() + 1);
    for slot in slots {
        out.push(match slot {
            Slot::Tool(tool) => tool,
            Slot::Namespace(namespace) => RawJson::new(&namespace)?,
        });
    }
    // The model finds a hidden tool only with this one.
    if has_hidden && !has_search {
        let search = Item::new("tool_search").with("execution", "server");
        out.push(RawJson::new(&search.into_map())?);
    }
    Ok(out)
}

fn function(spec: &ToolSpec, defer_loading: bool, cache: &ToolCache) -> Result<RawJson> {
    let parameters = cache.schemas.get(&spec.parameters, schema)?;
    RawJson::new(&Function {
        kind: "function",
        name: &spec.name,
        description: &spec.description,
        parameters: &parameters,
        strict: false,
        defer_loading,
    })
}

/// Writes a schema with sorted keys. The service wants `additionalProperties: false`; the schema of the tool stays as it is.
fn schema(schema: &Value) -> Result<RawJson> {
    let mut root: BTreeMap<String, Value> = match canonical_schema(schema.clone()) {
        Value::Object(map) => map.into_iter().collect(),
        _ => BTreeMap::from([
            ("properties".to_owned(), JsonMap::new().into()),
            ("type".to_owned(), "object".into()),
        ]),
    };
    root.insert("additionalProperties".to_owned(), false.into());
    RawJson::new(&root)
}

fn service_tool(json: &Arc<JsonMap>, cache: &ToolCache, dialect: &dyn Dialect) -> Result<RawJson> {
    let write = |json: &JsonMap| RawJson::new(&dialect.service_tool(json.clone())?);
    cache.services.get(json, write)
}

fn property<'a>(spec: &'a ToolSpec, key: &str) -> Option<&'a Value> {
    fact(&spec.additional_properties, key, key)
}

/// The name and the description of the namespace of a tool.
fn namespace(spec: &ToolSpec) -> Option<(&str, &str)> {
    let namespace = property(spec, "namespace")?;
    let text = |key: &str| namespace.get(key).and_then(Value::as_str);
    let name = not_empty(text("name").or_else(|| namespace.as_str()))?;
    Some((name, text("description").unwrap_or_default()))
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

/// The field `tool_choice`.
pub(super) fn choice(choice: &ToolChoice) -> Result<Value> {
    choice.validate()?;
    let function = |name: &String| Value::from(Item::new("function").with("name", name.as_str()));
    let mode = match choice.mode {
        ToolMode::Auto => "auto",
        ToolMode::Required => "required",
        ToolMode::None => "none",
    };
    Ok(match (&choice.function, &choice.allowed) {
        (Some(name), _) => function(name),
        (None, Some(names)) => {
            let names: Vec<_> = names.iter().map(function).collect();
            let item = Item::new("allowed_tools").with("mode", mode);
            item.with("tools", names).into()
        }
        (None, None) => mode.into(),
    })
}
