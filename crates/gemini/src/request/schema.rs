//! A JSON schema in the older form of Gemini, for the option `response_schema`.
//!
//! This form has no references, writes the types in capital letters, and has the field `nullable` in place of the type `null`.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use super::{camel, wrong};

/// Schemas can hold each other this deep. After it the rest is open.
const DEEPEST: usize = 64;

/// The most schemas in the result. A definition is written again at each place that uses it, so a short schema can become a huge one.
const MOST: usize = 10_000;

pub(super) fn own_form(schema: &Value) -> Result<Value> {
    let definitions = ["$defs", "definitions", "defs"];
    let mut writer = Writer {
        definitions: definitions
            .into_iter()
            .find_map(|name| schema.get(name)?.as_object()),
        open: Vec::new(),
        count: 0,
    };
    let schema = writer.write(schema, 0);
    if writer.count > MOST {
        return Err(wrong(
            "The option response_schema becomes too long without its references. Use response_format, which can have references.",
        ));
    }
    Ok(schema)
}

struct Writer<'a> {
    definitions: Option<&'a JsonMap>,
    /// The definitions around the place where the writer is.
    open: Vec<&'a str>,
    /// How many schemas were written.
    count: usize,
}

impl<'a> Writer<'a> {
    fn write(&mut self, schema: &'a Value, depth: usize) -> Value {
        self.count += 1;
        let may_write = depth < DEEPEST && self.count <= MOST;
        let Some(fields) = schema.as_object().filter(|_| may_write) else {
            return json!({});
        };
        if let Some(name) = fields.get("$ref").and_then(Value::as_str) {
            return self.definition(name, depth);
        }
        let mut out = JsonMap::new();
        for (name, value) in fields {
            if value.is_null() {
                continue;
            }
            match (camel(name).as_str(), value) {
                ("$defs" | "definitions" | "defs" | "$schema", _) => {}
                ("type", kind) => add_type(&mut out, kind),
                ("const", value) => {
                    if value.is_string() {
                        out.insert("enum".to_owned(), json!([value]));
                    }
                }
                ("anyOf" | "oneOf", Value::Array(choices)) => {
                    self.add_choices(&mut out, choices, depth);
                }
                ("properties", Value::Object(properties)) => {
                    let properties = properties
                        .iter()
                        .map(|(name, inner)| (name.clone(), self.write(inner, depth + 1)));
                    let properties: JsonMap = properties.collect();
                    out.insert("properties".to_owned(), properties.into());
                }
                (name @ "items", inner) => {
                    out.insert(name.to_owned(), self.write(inner, depth + 1));
                }
                (name, value) => {
                    out.insert(name.to_owned(), value.clone());
                }
            }
        }
        out.into()
    }

    fn definition(&mut self, name: &'a str, depth: usize) -> Value {
        let name = name.rsplit('/').next().unwrap_or(name);
        let found = self.definitions.and_then(|all| all.get(name));
        let Some(schema) = found.filter(|_| !self.open.contains(&name)) else {
            // A schema that holds itself has no end in this form.
            return json!({});
        };
        self.open.push(name);
        let schema = self.write(schema, depth + 1);
        self.open.pop();
        schema
    }

    fn add_choices(&mut self, out: &mut JsonMap, choices: &'a [Value], depth: usize) {
        let is_null = |choice: &&Value| choice.get("type").is_some_and(|kind| kind == "null");
        if choices.iter().any(|choice| is_null(&choice)) {
            out.insert("nullable".to_owned(), true.into());
        }
        let choices = choices.iter().filter(|choice| !is_null(choice));
        let mut choices: Vec<_> = choices.map(|it| self.write(it, depth + 1)).collect();
        match (choices.pop(), choices.is_empty()) {
            (Some(Value::Object(only)), true) => out.extend(only),
            (Some(last), _) => {
                choices.push(last);
                out.insert("anyOf".to_owned(), choices.into());
            }
            (None, _) => {}
        }
    }
}

fn add_type(out: &mut JsonMap, kind: &Value) {
    let name = |kind: &Value| kind.as_str().map(str::to_ascii_uppercase);
    match kind {
        Value::Array(kinds) => {
            let mut names: Vec<_> = kinds.iter().filter_map(name).collect();
            let all = names.len();
            names.retain(|name| name != "NULL");
            if names.len() < all {
                out.insert("nullable".to_owned(), true.into());
            }
            if let [only] = names.as_slice() {
                out.insert("type".to_owned(), only.as_str().into());
            } else {
                let choices: Vec<_> = names.iter().map(|name| json!({"type": name})).collect();
                out.insert("anyOf".to_owned(), choices.into());
            }
        }
        kind if kind == "null" => {
            out.insert("nullable".to_owned(), true.into());
        }
        kind => {
            out.extend(name(kind).map(|name| ("type".to_owned(), name.into())));
        }
    }
}
