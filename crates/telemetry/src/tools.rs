//! What a model can call, as JSON for the span of an agent.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolRunner};
use serde_json::{Map, Value, json};
use tracing::warn;

/// All tools as one JSON text. `None` when nothing can be told about any of them.
pub(crate) fn definitions(tools: &[Tool]) -> Option<String> {
    let all: Vec<Value> = tools.iter().filter_map(definition).collect();
    (!all.is_empty()).then(|| Value::Array(all).to_string())
}

/// The same with only the types and the names: a description or a schema can say something private.
#[cfg(feature = "media")]
pub(crate) fn names(tools: &[Tool]) -> Option<String> {
    let short = |tool| {
        let mut definition = definition(tool)?;
        let fields = definition.as_object_mut()?;
        fields.retain(|key, _| matches!(key.as_str(), "type" | "name"));
        Some(definition)
    };
    let all: Vec<Value> = tools.iter().filter_map(short).collect();
    (!all.is_empty()).then(|| Value::Array(all).to_string())
}

/// One tool: its type, its name, its description and the schema of its arguments. Any other field can hold a secret, for example a
/// header, so it stays out.
fn definition(tool: &Tool) -> Option<Value> {
    if let ToolRunner::Service(service) = tool.runner() {
        return of_service(service);
    }
    let spec = tool.spec();
    let mut definition = named("function", &spec.name);
    if !spec.description.is_empty() {
        definition.insert("description".to_owned(), spec.description.as_str().into());
    }
    if is_there(&spec.parameters) {
        definition.insert("parameters".to_owned(), (*spec.parameters).clone());
    }
    Some(Value::Object(definition))
}

/// A tool in the form of a service.
fn of_service(tool: &JsonMap) -> Option<Value> {
    let kind = text(tool, "type");
    // Chat Completions has the function one level deeper.
    let nested = tool.get("function").and_then(Value::as_object);
    let (kind, name, source) = match (kind, nested) {
        (Some("function"), Some(function)) => {
            let Some(name) = text(function, "name") else {
                warn!("A tool of the service has no name, so the telemetry leaves it out.");
                return None;
            };
            ("function", name, function)
        }
        (Some(kind), _) => (kind, text(tool, "name").unwrap_or(kind), tool),
        (None, _) => {
            let name = text(tool, "name").unwrap_or("without a name");
            warn!("A tool of the service has no type, so the telemetry leaves it out: {name}.");
            return None;
        }
    };
    let mut definition = named(kind, name);
    for key in ["description", "parameters"] {
        if let Some(value) = source.get(key).filter(|value| is_there(value)) {
            definition.insert(key.to_owned(), value.clone());
        }
    }
    Some(Value::Object(definition))
}

fn named(kind: &str, name: &str) -> Map<String, Value> {
    let mut definition = Map::new();
    definition.insert("type".to_owned(), json!(kind));
    definition.insert("name".to_owned(), json!(name));
    definition
}

fn text<'a>(map: &'a JsonMap, key: &str) -> Option<&'a str> {
    map.get(key)?.as_str().filter(|text| !text.is_empty())
}

fn is_there(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        _ => true,
    }
}
