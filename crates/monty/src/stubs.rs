//! Python declarations of the tools. With them, the interpreter finds a wrong call before the code runs.

use std::cell::Cell;

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use serde_json::Value;

const HEAD: &str = "\
from typing import Any

# DSL primitives
async def call_tool(name: str, **kwargs: Any) -> Any:
    raise NotImplementedError()

# Registered tools - call directly with typed arguments
";

const KEYWORDS: [&str; 35] = [
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

/// How deep a type is shown. A schema can name itself.
const MOST_DEPTH: usize = 8;
/// How many types one tool can show. A small schema can name itself many times.
const MOST_TYPES: usize = 1000;

/// The declarations of these tools, in the order of their names. All arguments need their name.
///
/// A tool whose name is no name in Python is left out: such a text would become code. The code can still use `call_tool` for it.
#[must_use]
pub fn type_stubs(tools: &[Tool]) -> String {
    let mut tools: Vec<_> = tools.iter().filter(|tool| is_name(tool.name())).collect();
    tools.sort_by_key(|tool| tool.name());
    let mut stubs = HEAD.to_owned();
    for tool in tools {
        let arguments = arguments(&tool.spec().parameters);
        stubs.push_str("async def ");
        stubs.push_str(tool.name());
        stubs.push('(');
        stubs.push_str(&arguments);
        stubs.push_str(") -> Any:\n    raise NotImplementedError()\n\n");
    }
    stubs
}

fn arguments(schema: &Value) -> String {
    let empty = JsonMap::new();
    let properties = schema.get("properties").and_then(Value::as_object);
    let properties = properties.unwrap_or(&empty);
    let required = schema.get("required").and_then(Value::as_array);
    let is_required = |name: &str| {
        required.is_some_and(|names| names.iter().any(|known| known.as_str() == Some(name)))
    };
    let mut arguments = Vec::new();
    let left = Cell::new(MOST_TYPES);
    // Python can still give an argument with another name: `**{"content-type": "a"}`.
    let mut is_open = match schema.get("additionalProperties") {
        Some(Value::Bool(is_open)) => *is_open,
        Some(_) => true,
        None => false,
    };
    for (name, property) in properties {
        if !is_name(name) {
            is_open = true;
            continue;
        }
        let kind = kind(property, schema, 0, &left);
        let default = if is_required(name) { "" } else { " = ..." };
        arguments.push(format!("{name}: {kind}{default}"));
    }
    if !arguments.is_empty() {
        arguments.insert(0, "*".to_owned());
    }
    if is_open {
        arguments.push("**kwargs: Any".to_owned());
    }
    arguments.join(", ")
}

/// The Python type of a schema. What Python cannot say is `Any`: a wrong type here would refuse good code.
fn kind(schema: &Value, root: &Value, depth: usize, left: &Cell<usize>) -> String {
    if depth > MOST_DEPTH || left.get() == 0 {
        return "Any".to_owned();
    }
    left.set(left.get() - 1);
    let next = |schema: &Value| kind(schema, root, depth + 1, left);
    if let Some(place) = schema.get("$ref").and_then(Value::as_str) {
        let known = place
            .strip_prefix('#')
            .and_then(|place| root.pointer(place));
        return known.map_or_else(|| "Any".to_owned(), next);
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(kinds) = schema.get(key).and_then(Value::as_array) {
            return union(kinds.iter().map(next));
        }
    }
    match schema.get("type") {
        Some(Value::String(name)) => named(name, schema, next),
        Some(Value::Array(names)) => union(names.iter().map(|name| {
            let name = name.as_str().unwrap_or_default();
            named(name, schema, next)
        })),
        _ => "Any".to_owned(),
    }
}

fn named(name: &str, schema: &Value, next: impl Fn(&Value) -> String) -> String {
    match name {
        "string" => "str".to_owned(),
        "integer" => "int".to_owned(),
        "number" => "float".to_owned(),
        "boolean" => "bool".to_owned(),
        "null" => "None".to_owned(),
        "array" => match schema.get("items") {
            Some(items @ Value::Object(_)) => format!("list[{}]", next(items)),
            _ => "list[Any]".to_owned(),
        },
        "object" => "dict[str, Any]".to_owned(),
        _ => "Any".to_owned(),
    }
}

fn union(kinds: impl Iterator<Item = String>) -> String {
    let mut all: Vec<String> = Vec::new();
    for kind in kinds {
        if kind == "Any" {
            return kind;
        }
        if !all.contains(&kind) {
            all.push(kind);
        }
    }
    if all.is_empty() {
        return "Any".to_owned();
    }
    all.join(" | ")
}

/// A name that Python takes everywhere. Other letters than ASCII are possible in Python, but not each of them.
fn is_name(name: &str) -> bool {
    let is_letter = |letter: char| letter.is_ascii_alphabetic() || letter == '_';
    name.starts_with(is_letter)
        && name
            .chars()
            .all(|letter| is_letter(letter) || letter.is_ascii_digit())
        && !KEYWORDS.contains(&name)
}
