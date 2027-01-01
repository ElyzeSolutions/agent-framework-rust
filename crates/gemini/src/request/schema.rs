//! A JSON schema in the older form of Gemini, for the option `response_schema`.
//!
//! This form has no references, writes the types in capital letters, and has the field `nullable` in place of the type `null`.

use agent_framework_core::types::{JsonMap, Result};
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};

use super::{camel, wrong};

/// Schemas can hold each other this deep. After it the rest is open.
const DEEPEST: usize = 64;

/// The most schemas in the result. A definition is written again at each place that uses it, so a short schema can become a huge one.
const MOST: usize = 10_000;

pub(super) fn own_form(schema: &Value) -> Result<Value> {
    let mut writer = Writer {
        root: schema,
        open: Vec::new(),
        count: 0,
    };
    let schema = writer.write(schema, 0)?;
    if writer.count > MOST {
        return Err(wrong(
            "The option response_schema becomes too long without its references. Use response_format, which can have references.",
        ));
    }
    Ok(schema)
}

struct Writer<'a> {
    root: &'a Value,
    /// The references around the place where the writer is.
    open: Vec<&'a str>,
    /// How many schemas were written.
    count: usize,
}

impl<'a> Writer<'a> {
    fn write(&mut self, schema: &'a Value, depth: usize) -> Result<Value> {
        self.count += 1;
        let may_write = depth < DEEPEST && self.count <= MOST;
        let Some(fields) = schema.as_object().filter(|_| may_write) else {
            return Ok(json!({}));
        };
        if let Some(name) = fields.get("$ref").and_then(Value::as_str) {
            return self.target(name, depth);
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
                    self.add_choices(&mut out, choices, depth)?;
                }
                ("properties", Value::Object(properties)) => {
                    let properties = properties
                        .iter()
                        .map(|(name, inner)| Ok((name.clone(), self.write(inner, depth + 1)?)));
                    let properties = properties.collect::<Result<JsonMap>>()?;
                    out.insert("properties".to_owned(), properties.into());
                }
                (name @ "items", inner) => {
                    out.insert(name.to_owned(), self.write(inner, depth + 1)?);
                }
                (name, value) => {
                    out.insert(name.to_owned(), value.clone());
                }
            }
        }
        Ok(out.into())
    }

    /// The schema that a reference names, at its place in the whole schema.
    fn target(&mut self, reference: &'a str, depth: usize) -> Result<Value> {
        let place = reference.strip_prefix('#');
        let place = place.and_then(|place| percent_decode_str(place).decode_utf8().ok());
        let found = place.and_then(|place| self.root.pointer(&place));
        let Some(schema) = found else {
            return Err(wrong(&format!(
                "The option response_schema has the reference '{reference}', and there is no such place in it."
            )));
        };
        if self.open.contains(&reference) {
            return Err(wrong(&format!(
                "The option response_schema repeats itself at '{reference}'. Use response_format, which can have references."
            )));
        }
        self.open.push(reference);
        let schema = self.write(schema, depth + 1);
        self.open.pop();
        schema
    }

    fn add_choices(&mut self, out: &mut JsonMap, choices: &'a [Value], depth: usize) -> Result<()> {
        let is_null = |choice: &&Value| choice.get("type").is_some_and(|kind| kind == "null");
        if choices.iter().any(|choice| is_null(&choice)) {
            out.insert("nullable".to_owned(), true.into());
        }
        let choices = choices.iter().filter(|choice| !is_null(choice));
        let choices = choices.map(|it| self.write(it, depth + 1));
        let mut choices = choices.collect::<Result<Vec<_>>>()?;
        match (choices.pop(), choices.is_empty()) {
            (Some(Value::Object(only)), true) => out.extend(only),
            (Some(last), _) => {
                choices.push(last);
                out.insert("anyOf".to_owned(), choices.into());
            }
            (None, _) => {}
        }
        Ok(())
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
